//! SVG import through `usvg`.
//!
//! `usvg` resolves every shape (`rect` with rounded corners, `circle`, `ellipse`, `line`,
//! `polyline`, `polygon`, `path` with all commands), `transform`s, `<use>`/`<defs>`, nested
//! groups, nested `<svg>` viewports and CSS into plain paths. This module converts them to
//! millimetres at the document's physical size and flattens the curves.
//!
//! Size: the root `width`/`height` with their units (mm, cm, in, pt, px or unitless px at
//! 96 dpi) and the `viewBox` give the scale. A percentage width falls back to the viewBox at
//! 96 dpi, with a diagnostic. The drawing's origin is the bottom-left corner of the page and
//! Y points up, so a shape keeps its position on the page.
//!
//! Layers: a path's layer is the `inkscape:label` (or `id`) of the nearest enclosing Inkscape
//! layer, else of the nearest enclosing `<g>` that has a label or an id, else `""`.
//!
//! Text and embedded images are not imported (a diagnostic says so); nothing is read from
//! the file system or the network.

use std::collections::HashMap;

use beltcam_core::{Diagnostic, Diagnostics, Drawing, DrawingPath, Point, Units};
use kurbo::{Affine, BezPath, PathEl};
use serde::{Deserialize, Serialize};
use usvg::roxmltree;

use crate::error::ImportError;
use crate::util::{Dropped, MAX_POINTS, finish_path, warn_if_empty};

const SVG_NS: &str = "http://www.w3.org/2000/svg";
/// Largest coordinate (mm) a path may have; 10 km, far beyond any table.
const MAX_EXTENT_MM: f64 = 1.0e7;
const INKSCAPE_NS: &str = "http://www.inkscape.org/namespaces/inkscape";
/// Millimetres per CSS pixel (96 px per inch).
const PX_TO_MM: f64 = 25.4 / 96.0;

/// Options for [`import`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SvgOptions {
    /// Largest distance in mm between a curve and the polyline that replaces it.
    /// Default 0.01 mm (GORDIX Studio sampled curves every 0.5 user units instead).
    pub tolerance: f64,
}

impl Default for SvgOptions {
    fn default() -> Self {
        Self { tolerance: 0.01 }
    }
}

/// Reads an SVG document into a drawing in millimetres at its physical size, Y up, with the
/// page's bottom-left corner at the origin.
///
/// Returns [`ImportError::Svg`] for text that is not a complete, well-formed SVG document
/// (including truncated files) and for compressed `.svgz`.
pub fn import(bytes: &[u8], opts: &SvgOptions) -> Result<Drawing, ImportError> {
    if bytes.starts_with(&[0x1f, 0x8b]) {
        return Err(ImportError::Svg("compressed SVG (.svgz) is not supported; save it as plain SVG".into()));
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let text = std::str::from_utf8(bytes).map_err(|_| ImportError::Svg("the file is not UTF-8 text".into()))?;
    let doc = parse_xml(text)?;
    let root = doc.root_element();
    if root.tag_name().name() != "svg" {
        return Err(ImportError::Svg(format!("the document is <{}>, not <svg>", root.tag_name().name())));
    }

    // usvg hangs or tries to allocate terabytes on some absurd values (an arc with a 1e30
    // radius, found by the robustness test). No real drawing has numbers this large, so the
    // file is refused before usvg sees it.
    if let Some(v) = huge_number(&doc) {
        return Err(ImportError::Svg(format!("the file contains a number too large to be a drawing ({v})")));
    }
    let info = scan(&doc, text);
    let mut diags = Diagnostics::new();
    let source_units = declared_units(&root, &mut diags);
    report_ignored(&info, &mut diags);

    // Give labelled groups without an id an id (so usvg keeps it), and add the SVG namespace
    // when the file forgot it; then parse again.
    let patched: String;
    let patched_doc: roxmltree::Document;
    let doc = if info.inserts.is_empty() {
        &doc
    } else {
        patched = apply_inserts(text, &info.inserts);
        patched_doc = parse_xml(&patched)?;
        &patched_doc
    };

    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _, _| None),
            resolve_string: Box::new(|_, _, _| None),
        },
    };
    let tree = usvg::Tree::from_xmltree(doc, &usvg::Options::default(), &resolvers)
        .map_err(|e| ImportError::Svg(e.to_string()))?;

    let tolerance = if opts.tolerance.is_finite() && opts.tolerance > 0.0 {
        opts.tolerance.max(1e-6)
    } else {
        diags.push(
            Diagnostic::warning(
                "import.svg.bad_tolerance",
                "The curve tolerance must be a positive number; used 0.01 mm.",
            )
            .arg("tolerance", opts.tolerance),
        );
        0.01
    };
    let mut w = Walker {
        groups: &info.groups,
        page_height: f64::from(tree.size().height()),
        tol: tolerance,
        out: Vec::new(),
        points: 0,
        not_finite: 0,
        too_large: false,
    };
    w.walk(tree.root(), &LayerCtx::default());
    if w.not_finite > 0 {
        diags.push(
            Diagnostic::warning(
                "import.svg.bad_number",
                format!("Skipped {} paths with out-of-range coordinates.", w.not_finite),
            )
            .arg("count", w.not_finite),
        );
    }
    if w.too_large {
        diags.push(
            Diagnostic::error(
                "import.too_large",
                format!("The drawing has more than {MAX_POINTS} points; the rest was not imported."),
            )
            .arg("max", MAX_POINTS),
        );
    }
    let mut d = Drawing { paths: w.out, source_units, diagnostics: diags };
    warn_if_empty(&mut d);
    Ok(d)
}

/// Largest absolute number accepted in any attribute (user units).
const MAX_NUMBER: f64 = 1.0e12;

/// The first number in any attribute whose magnitude exceeds [`MAX_NUMBER`] (or is inf).
fn huge_number(doc: &roxmltree::Document<'_>) -> Option<String> {
    for node in doc.descendants().filter(|n| n.is_element()) {
        for a in node.attributes() {
            for token in number_tokens(a.value()) {
                if let Ok(v) = token.parse::<f64>()
                    && (v.is_nan() || v.abs() > MAX_NUMBER)
                {
                    return Some(token.to_string());
                }
            }
        }
    }
    None
}

/// Number-like runs in an attribute value (`-1.5e30` in `M0 0 A-1.5e30 1 ...`).
fn number_tokens(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-')))
        .flat_map(|run| {
            // "10-5" is two numbers in path data; split before a sign that does not follow an exponent.
            let mut parts = Vec::new();
            let mut start = 0;
            let b = run.as_bytes();
            for i in 1..b.len() {
                if matches!(b[i], b'-' | b'+') && !matches!(b[i - 1], b'e' | b'E') {
                    parts.push(&run[start..i]);
                    start = i;
                }
            }
            parts.push(&run[start..]);
            parts
        })
        .filter(|t| t.bytes().any(|c| c.is_ascii_digit()))
}

fn parse_xml(text: &str) -> Result<roxmltree::Document<'_>, ImportError> {
    let opt = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    roxmltree::Document::parse_with_options(text, opt).map_err(|e| ImportError::Svg(e.to_string()))
}

// ---------------------------------------------------------------- source scan

#[derive(Debug)]
struct GroupInfo {
    /// `inkscape:label`, or the id when there is no label.
    name: String,
    is_layer: bool,
}

#[derive(Debug, Default)]
struct ScanInfo {
    /// Group id → its layer name. Only `<g>` elements with a label or an id.
    groups: HashMap<String, GroupInfo>,
    /// Text to insert at byte offsets of the source (ascending).
    inserts: Vec<(usize, String)>,
    text_elements: usize,
    image_elements: usize,
}

fn scan(doc: &roxmltree::Document, text: &str) -> ScanInfo {
    let mut info = ScanInfo::default();
    let root = doc.root_element();
    if root.tag_name().namespace().is_none()
        && let Some(at) = tag_name_end(text, &root)
    {
        info.inserts.push((at, format!(" xmlns=\"{SVG_NS}\"")));
    }
    let existing: std::collections::HashSet<&str> = doc.descendants().filter_map(|n| n.attribute("id")).collect();
    let mut prefix = String::from("__beltcam_g");
    while existing.iter().any(|id| id.starts_with(prefix.as_str())) {
        prefix.push('_');
    }
    let mut counter = 0usize;
    for n in doc.descendants().filter(|n| n.is_element()) {
        let in_defs = n.ancestors().any(|a| a.tag_name().name() == "defs");
        match n.tag_name().name() {
            "text" if !in_defs => info.text_elements += 1,
            "image" if !in_defs => info.image_elements += 1,
            // Groups inside <defs> are templates for <use>, not layers.
            "g" if !in_defs => {
                let label = n.attribute((INKSCAPE_NS, "label"));
                let is_layer = n.attribute((INKSCAPE_NS, "groupmode")) == Some("layer");
                let id = match n.attribute("id") {
                    Some(id) => id.to_string(),
                    None if label.is_some() => {
                        let id = format!("{prefix}{counter}");
                        counter += 1;
                        if let Some(at) = tag_name_end(text, &n) {
                            info.inserts.push((at, format!(" id=\"{id}\"")));
                        }
                        id
                    }
                    None => continue,
                };
                let name = label.map(str::to_string).unwrap_or_else(|| id.clone());
                info.groups.entry(id).or_insert(GroupInfo { name, is_layer });
            }
            _ => {}
        }
    }
    info.inserts.sort_by_key(|(at, _)| *at);
    info
}

/// Byte offset just after an element's tag name (`<svg:g|`), where an attribute can go.
fn tag_name_end(text: &str, n: &roxmltree::Node) -> Option<usize> {
    let start = n.range().start;
    let rest = text.as_bytes().get(start..)?;
    if rest.first() != Some(&b'<') {
        return None;
    }
    let len = rest[1..].iter().position(|c| c.is_ascii_whitespace() || *c == b'/' || *c == b'>')?;
    Some(start + 1 + len)
}

fn apply_inserts(text: &str, inserts: &[(usize, String)]) -> String {
    let mut out = String::with_capacity(text.len() + inserts.len() * 24);
    let mut last = 0;
    for (at, s) in inserts {
        out.push_str(&text[last..*at]);
        out.push_str(s);
        last = *at;
    }
    out.push_str(&text[last..]);
    out
}

/// Units of the root `width` (or `height`), with diagnostics for unusual cases.
fn declared_units(root: &roxmltree::Node, diags: &mut Diagnostics) -> Option<Units> {
    let attr = root.attribute("width").or_else(|| root.attribute("height"));
    let has_viewbox = root.attribute("viewBox").is_some();
    let Some(value) = attr else {
        diags.push(Diagnostic::warning(
            "import.svg.no_size",
            "The SVG has no width or height; its user units were read as px at 96 dpi.",
        ));
        return None;
    };
    let value = value.trim();
    let suffix = length_suffix(value);
    if suffix == "%" {
        let msg = if has_viewbox {
            "The SVG size is a percentage; the viewBox was used at 96 dpi."
        } else {
            "The SVG size is a percentage and there is no viewBox; user units were read as px at 96 dpi."
        };
        diags.push(Diagnostic::warning("import.svg.percent_size", msg).arg("width", value));
        return None;
    }
    match Units::from_css_suffix(suffix) {
        Some(Units::Pixel) => {
            diags.push(
                Diagnostic::info("import.svg.px_units", "The SVG size is in px; converted at 96 px per inch.")
                    .arg("width", value),
            );
            Some(Units::Pixel)
        }
        Some(u) => Some(u),
        None => {
            diags.push(
                Diagnostic::info(
                    "import.svg.units_other",
                    format!("The SVG size is in \"{suffix}\"; converted the way browsers do."),
                )
                .arg("units", suffix),
            );
            None
        }
    }
}

/// The unit part of a CSS length (`"10.5e1mm"` → `"mm"`, `"5em"` → `"em"`).
fn length_suffix(v: &str) -> &str {
    let b = v.as_bytes();
    let digits = |mut i: usize| {
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        i
    };
    let mut i = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    i = digits(i);
    if b.get(i) == Some(&b'.') {
        i = digits(i + 1);
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let j = i + 1 + usize::from(matches!(b.get(i + 1), Some(b'+' | b'-')));
        if b.get(j).is_some_and(u8::is_ascii_digit) {
            i = digits(j);
        }
    }
    v[i..].trim()
}

fn report_ignored(info: &ScanInfo, diags: &mut Diagnostics) {
    if info.text_elements > 0 {
        diags.push(
            Diagnostic::warning(
                "import.svg.text_ignored",
                format!("Skipped {} text element(s); convert text to paths before importing.", info.text_elements),
            )
            .arg("count", info.text_elements),
        );
    }
    if info.image_elements > 0 {
        diags.push(
            Diagnostic::warning(
                "import.svg.image_ignored",
                format!("Skipped {} embedded image(s); import the image file itself to trace it.", info.image_elements),
            )
            .arg("count", info.image_elements),
        );
    }
}

// ---------------------------------------------------------------- tree walk

#[derive(Clone, Debug, Default)]
struct LayerCtx {
    inkscape_layer: Option<String>,
    nearest: Option<String>,
}

impl LayerCtx {
    fn enter(&self, id: &str, groups: &HashMap<String, GroupInfo>) -> LayerCtx {
        let mut next = self.clone();
        if !id.is_empty()
            && let Some(g) = groups.get(id)
        {
            next.nearest = Some(g.name.clone());
            if g.is_layer {
                next.inkscape_layer = Some(g.name.clone());
            }
        }
        next
    }
    fn name(&self) -> &str {
        self.inkscape_layer.as_deref().or(self.nearest.as_deref()).unwrap_or("")
    }
}

struct Walker<'a> {
    groups: &'a HashMap<String, GroupInfo>,
    page_height: f64,
    tol: f64,
    out: Vec<DrawingPath>,
    points: usize,
    not_finite: usize,
    too_large: bool,
}

impl Walker<'_> {
    fn walk(&mut self, g: &usvg::Group, layer: &LayerCtx) {
        for node in g.children() {
            if self.too_large {
                return;
            }
            match node {
                usvg::Node::Group(child) => {
                    let l = layer.enter(child.id(), self.groups);
                    self.walk(child, &l);
                }
                usvg::Node::Path(p) => self.path(p, layer.name()),
                _ => {}
            }
        }
    }

    fn path(&mut self, p: &usvg::Path, layer: &str) {
        let t = p.abs_transform();
        let k = PX_TO_MM;
        let to_mm = Affine::new([
            k * f64::from(t.sx),
            -k * f64::from(t.ky),
            k * f64::from(t.kx),
            -k * f64::from(t.sy),
            k * f64::from(t.tx),
            k * (self.page_height - f64::from(t.ty)),
        ]);
        let pt = |q: usvg::tiny_skia_path::Point| kurbo::Point::new(f64::from(q.x), f64::from(q.y));
        let mut bez = BezPath::new();
        let mut open = false;
        for seg in p.data().segments() {
            use usvg::tiny_skia_path::PathSegment as S;
            match seg {
                S::MoveTo(a) => {
                    bez.move_to(pt(a));
                    open = true;
                }
                S::LineTo(a) if open => bez.line_to(pt(a)),
                S::QuadTo(a, b) if open => bez.quad_to(pt(a), pt(b)),
                S::CubicTo(a, b, c) if open => bez.curve_to(pt(a), pt(b), pt(c)),
                S::Close if open => {
                    bez.close_path();
                    open = false;
                }
                _ => {}
            }
        }
        bez.apply_affine(to_mm);
        // Flattening at the curve tolerance makes a number of points that grows with the
        // curve's size, so absurd coordinates (e.g. `scale(1e30)`) would exhaust memory.
        // Nothing beyond MAX_EXTENT_MM can be cut on a table, so such paths are skipped and
        // counted with the non-finite ones.
        let bb = kurbo::Shape::bounding_box(&bez);
        let in_range = [bb.x0, bb.y0, bb.x1, bb.y1].iter().all(|v| v.is_finite() && v.abs() <= MAX_EXTENT_MM);
        if !bez.elements().is_empty() && !in_range {
            self.not_finite += 1;
            return;
        }
        let color = paint_color(p.stroke().map(|s| s.paint())).or_else(|| paint_color(p.fill().map(|f| f.paint())));

        let mut subpaths: Vec<(Vec<Point>, bool)> = Vec::new();
        let mut cur: Vec<Point> = Vec::new();
        let mut start = Point::ZERO;
        kurbo::flatten(bez.elements().iter().copied(), self.tol, |el| match el {
            PathEl::MoveTo(a) => {
                if cur.len() > 1 {
                    subpaths.push((std::mem::take(&mut cur), false));
                }
                start = Point::new(a.x, a.y);
                cur = vec![start];
            }
            PathEl::LineTo(a) => {
                if cur.is_empty() {
                    cur.push(start);
                }
                cur.push(Point::new(a.x, a.y));
            }
            PathEl::ClosePath => {
                if cur.len() > 1 {
                    subpaths.push((std::mem::take(&mut cur), true));
                }
                cur.clear();
            }
            _ => {}
        });
        if cur.len() > 1 {
            subpaths.push((cur, false));
        }
        for (pts, closed) in subpaths {
            if self.points + pts.len() > MAX_POINTS {
                self.too_large = true;
                return;
            }
            self.points += pts.len();
            match finish_path(pts, closed) {
                Ok(path) => self.out.push(DrawingPath { path, layer: layer.to_string(), color }),
                Err(Dropped::NotFinite) => self.not_finite += 1,
                Err(Dropped::Degenerate) => {}
            }
        }
    }
}

fn paint_color(p: Option<&usvg::Paint>) -> Option<u32> {
    match p? {
        usvg::Paint::Color(c) => Some((u32::from(c.red) << 16) | (u32::from(c.green) << 8) | u32::from(c.blue)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;

    fn load(s: &str) -> Drawing {
        import(s.as_bytes(), &SvgOptions::default()).unwrap()
    }

    #[test]
    fn physical_size_from_units() {
        let cases = [
            (r#"width="100mm" height="50mm" viewBox="0 0 100 50""#, 100.0, Some(Units::Millimetre)),
            (r#"width="5cm" height="2.5cm" viewBox="0 0 100 50""#, 50.0, Some(Units::Centimetre)),
            (r#"width="2in" height="1in" viewBox="0 0 100 50""#, 50.8, Some(Units::Inch)),
            (r#"width="144pt" height="72pt" viewBox="0 0 100 50""#, 50.8, Some(Units::Point)),
            (r#"width="192px" height="96px" viewBox="0 0 100 50""#, 50.8, Some(Units::Pixel)),
            (r#"width="192" height="96" viewBox="0 0 100 50""#, 50.8, Some(Units::Pixel)),
        ];
        for (attrs, w, units) in cases {
            let d = load(&format!(r#"<svg xmlns="{SVG_NS}" {attrs}><rect width="100" height="50"/></svg>"#));
            assert_relative_eq!(d.bounds().width(), w, epsilon = 1e-3);
            assert_relative_eq!(d.bounds().height(), w / 2.0, epsilon = 1e-3);
            assert_eq!(d.source_units, units, "{attrs}");
        }
        let pct = load(&format!(
            r#"<svg xmlns="{SVG_NS}" width="100%" viewBox="0 0 192 96"><rect width="192" height="96"/></svg>"#
        ));
        assert_relative_eq!(pct.bounds().width(), 50.8, epsilon = 1e-3);
        assert!(pct.diagnostics.with_code("import.svg.percent_size").next().is_some());
        let vb = load(&format!(r#"<svg xmlns="{SVG_NS}" viewBox="0 0 96 48"><rect width="96" height="48"/></svg>"#));
        assert_relative_eq!(vb.bounds().width(), 25.4, epsilon = 1e-3);
        assert!(vb.diagnostics.with_code("import.svg.no_size").next().is_some());
    }

    #[test]
    fn small_drawing_keeps_its_size_and_place_on_the_page() {
        let d = load(&format!(
            r#"<svg xmlns="{SVG_NS}" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="35" y="10" width="30" height="20"/></svg>"#
        ));
        let b = d.bounds();
        assert!(b.min.approx_eq(Point::new(35., 70.), 1e-3) && b.max.approx_eq(Point::new(65., 90.), 1e-3), "{b:?}");
    }

    #[test]
    fn rounded_rect_open_closed_and_winding() {
        let d = load(&format!(
            r#"<svg xmlns="{SVG_NS}" width="100mm" height="100mm" viewBox="0 0 100 100">
              <rect x="0" y="0" width="40" height="20" rx="5"/>
              <line x1="0" y1="50" x2="10" y2="50"/>
              <polyline points="0,60 10,70 20,60"/>
              <polygon points="0,80 10,80 5,90"/>
              <path d="M50 50 h10 v10 h-10 z m20 0 h10 v10"/>
            </svg>"#
        ));
        let closed: Vec<bool> = d.paths.iter().map(|p| p.path.closed).collect();
        assert_eq!(closed, [true, false, false, true, true, false]);
        let rr = &d.paths[0].path;
        // Rounded corners: no point at the sharp corner, area = 800 - (4 - π)·25.
        assert!(rr.points.iter().all(|p| !p.approx_eq(Point::new(0., 100.), 0.5)));
        // Inscribed polygon: area short by about 2/3 · tolerance · arc length (0.2 mm²).
        assert_relative_eq!(rr.area(), 800.0 - (4.0 - std::f64::consts::PI) * 25.0, epsilon = 0.3);
        // The second subpath of a path starts relative to the first one's start (m20 0).
        assert!(d.paths[5].path.points[0].approx_eq(Point::new(70., 50.), 1e-4));
    }

    #[test]
    fn transforms_use_and_layers() {
        let d = load(&format!(
            r##"<svg xmlns="{SVG_NS}" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:inkscape="{INKSCAPE_NS}" width="100mm" height="100mm" viewBox="0 0 100 100">
              <defs><rect id="tpl" width="6" height="6"/></defs>
              <g id="layer1" inkscape:groupmode="layer" inkscape:label="Cut">
                <g id="g42" transform="translate(10 0) rotate(90)"><rect width="10" height="5" stroke="#ff0000" fill="none"/></g>
              </g>
              <g inkscape:label="Engrave"><use xlink:href="#tpl" x="50" y="50"/></g>
              <g id="plain"><circle cx="80" cy="80" r="10" fill="#00ff00"/></g>
              <circle cx="20" cy="80" r="5"/>
            </svg>"##
        ));
        assert_eq!(d.paths.len(), 4);
        assert_eq!(d.paths[0].layer, "Cut", "Inkscape layer wins over the inner group id");
        assert_eq!(d.paths[0].color, Some(0xFF0000));
        let b = d.paths[0].path.bounds(); // rotated 90° about (10,0): x 5..10, y 0..10 (SVG) -> Y up 90..100
        assert!(b.min.approx_eq(Point::new(5., 90.), 1e-3) && b.max.approx_eq(Point::new(10., 100.), 1e-3), "{b:?}");
        assert_eq!(d.paths[1].layer, "Engrave");
        assert!(d.paths[1].path.bounds().min.approx_eq(Point::new(50., 44.), 1e-3));
        assert_eq!(d.paths[2].layer, "plain");
        assert_eq!(d.paths[2].color, Some(0x00FF00));
        assert_eq!(d.paths[3].layer, "");
        for p in &d.paths[2].path.points {
            assert_relative_eq!(p.distance(Point::new(80., 20.)), 10.0, epsilon = 0.011);
        }
    }

    #[test]
    fn invalid_documents_are_errors() {
        for bad in [
            "this is <not an svg",
            "",
            r#"<svg xmlns="http://www.w3.org/2000/svg"><rect x="0" y="0" width="10" height="10""#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><rect width="96" height="48"/><circle cx="50" cy="#,
            r#"<html><body/></html>"#,
        ] {
            assert!(matches!(import(bad.as_bytes(), &SvgOptions::default()), Err(ImportError::Svg(_))), "{bad}");
        }
        assert!(import(&[0x1f, 0x8b, 0, 0], &SvgOptions::default()).is_err());
        assert!(import(&[0xff, 0xfe, 0x3c, 0], &SvgOptions::default()).is_err());
    }

    #[test]
    fn empty_text_and_missing_namespace() {
        let e =
            load(r#"<svg xmlns="http://www.w3.org/2000/svg" width="50mm" height="50mm" viewBox="0 0 50 50"></svg>"#);
        assert!(e.paths.is_empty());
        assert!(e.diagnostics.with_code("import.empty").next().is_some());
        let t = load(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="50mm" height="50mm"><text x="1" y="1">Hi</text></svg>"#,
        );
        assert!(t.diagnostics.with_code("import.svg.text_ignored").next().is_some());
        let no_ns = load(r#"<svg width="10mm" height="10mm" viewBox="0 0 10 10"><rect width="5" height="5"/></svg>"#);
        assert_eq!(no_ns.paths.len(), 1);
    }

    #[test]
    fn length_suffixes() {
        assert_eq!(length_suffix("100mm"), "mm");
        assert_eq!(length_suffix("1.5e2 in"), "in");
        assert_eq!(length_suffix("5em"), "em");
        assert_eq!(length_suffix("-.5ex"), "ex");
        assert_eq!(length_suffix("192"), "");
        assert_eq!(length_suffix("100%"), "%");
    }

    #[test]
    fn curve_tolerance() {
        let svg = format!(
            r#"<svg xmlns="{SVG_NS}" width="200mm" height="200mm" viewBox="0 0 200 200"><circle cx="100" cy="100" r="90"/></svg>"#
        );
        let fine = load(&svg);
        let coarse = import(svg.as_bytes(), &SvgOptions { tolerance: 0.5 }).unwrap();
        assert!(fine.paths[0].path.len() > 4 * coarse.paths[0].path.len());
        // usvg turns circles into cubic Béziers (radial error 0.027 % of r) before flattening.
        for p in &fine.paths[0].path.points {
            assert_relative_eq!(p.distance(Point::new(100., 100.)), 90.0, epsilon = 0.035);
        }
    }

    #[test]
    fn absurd_scale_is_skipped_not_flattened() {
        // Found by the robustness test on Windows: this asked for a 5 TB allocation.
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" viewBox="0 0 100 100">
            <g transform="rotate(45) scale(1e30)"><circle cx="1" cy="1" r="5"/></g>
            <path d="M1e30 1e30 A1e30 1 0 1 1 -1e30 0"/>
            <rect x="10" y="10" width="20" height="20"/></svg>"#;
        let e = import(svg.as_bytes(), &SvgOptions::default()).unwrap_err();
        assert!(e.to_string().contains("too large"), "{e}");
        // Large but finite drawings within range still import; a 10 km path is skipped.
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" viewBox="0 0 100 100">
            <g transform="scale(1e8)"><rect x="0" y="0" width="5" height="5"/></g>
            <rect x="10" y="10" width="20" height="20"/></svg>"#;
        let d = import(svg.as_bytes(), &SvgOptions::default()).unwrap();
        assert_eq!(d.paths.len(), 1, "only the in-range rectangle is kept");
        assert_eq!(d.diagnostics.with_code("import.svg.bad_number").count(), 1);
        assert_eq!(number_tokens("M0 0 L10-5e3 1e-2,7").collect::<Vec<_>>(), ["0", "0", "10", "-5e3", "1e-2", "7"]);
    }
}
