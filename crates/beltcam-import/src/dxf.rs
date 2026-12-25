//! ASCII DXF import.
//!
//! A port of GORDIX Studio's `dxf-curves.js` (`GordixDXF.parse`) with these entities:
//! `LINE`, `ARC`, `CIRCLE`, `ELLIPSE` (full and partial), `LWPOLYLINE` and `POLYLINE`/`VERTEX`
//! with bulge arcs, `SPLINE` (NURBS from control points, knots and weights, or a Catmull-Rom
//! curve through fit points when there are no usable control points) and `INSERT` (block base
//! point, scale, rotation, column/row arrays and nested blocks). Paper-space entities are
//! skipped and entities whose extrusion direction is (0, 0, −1) are mirrored in X.
//!
//! Differences from the original are listed in `PARITY.md`. The main ones: `$INSUNITS` sets
//! the size (files without units are read as millimetres with a diagnostic), the curve
//! tolerance is in millimetres of the final drawing, entities on layer `0` and `BYBLOCK`
//! colours inside a block take the inserting entity's layer and colour, and recursive or
//! oversized block expansions stop with a diagnostic instead of hanging.

use std::collections::{BTreeMap, HashMap};
use std::f64::consts::{PI, TAU};

use beltcam_core::{Diagnostic, Diagnostics, Drawing, DrawingPath, Point, Transform, Units};
use serde::{Deserialize, Serialize};

use crate::error::ImportError;
use crate::util::{Dropped, MAX_POINTS, finish_path, max_scale, warn_if_empty};

/// First bytes of a binary DXF file, which beltcam does not read.
pub(crate) const BINARY_SENTINEL: &[u8] = b"AutoCAD Binary DXF";

/// Deepest block nesting followed (as in the original).
const MAX_DEPTH: usize = 16;
/// Most copies one `INSERT` array may produce.
const MAX_ARRAY_COPIES: usize = 100_000;
/// Most block expansions in one file.
const MAX_EXPANSIONS: usize = 1_000_000;

/// Options for [`import`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DxfOptions {
    /// Largest distance in mm between a curve (arc, circle, ellipse, bulge) and the polyline
    /// that replaces it. Default 0.01, the value GORDIX Studio used (in drawing units there).
    pub tolerance: f64,
    /// Units used when the file declares none (`$INSUNITS` missing or 0). Default mm.
    pub assume_units: Units,
    /// Units to use instead of the file's `$INSUNITS`, when the file is known to be wrong.
    pub force_units: Option<Units>,
}

impl Default for DxfOptions {
    fn default() -> Self {
        Self { tolerance: 0.01, assume_units: Units::Millimetre, force_units: None }
    }
}

/// Reads an ASCII DXF file into a drawing in millimetres (Y up, the file's own origin).
///
/// Returns [`ImportError::BinaryDxf`] for binary DXF and [`ImportError::NotDxf`] when the
/// bytes contain no DXF structure. A valid file without geometry returns an empty drawing
/// with an `import.empty` warning.
pub fn import(bytes: &[u8], opts: &DxfOptions) -> Result<Drawing, ImportError> {
    if bytes.starts_with(BINARY_SENTINEL) {
        return Err(ImportError::BinaryDxf);
    }
    let text = decode(bytes);
    let lines = split_lines(&text);
    let pairs = read_pairs(&lines);
    let sections = find_sections(&pairs);

    let entity_pairs = match sections.get("ENTITIES") {
        Some(&(s, e)) => &pairs[s..e],
        None => &pairs[..], // a bare entity list without sections (dxf-curves.js:350-351)
    };
    let entities = attach_vertices(split_entities(entity_pairs));
    if sections.is_empty() && !entities.iter().any(|e| KNOWN.contains(&e.kind.as_str())) {
        return Err(ImportError::NotDxf);
    }

    let mut diags = Diagnostics::new();
    let (factor, source_units) = resolve_units(&pairs, &sections, opts, &mut diags);

    let layer_colors = sections.get("TABLES").map(|&(s, e)| read_layer_colors(&pairs[s..e])).unwrap_or_default();
    let blocks = sections.get("BLOCKS").map(|&(s, e)| read_blocks(&pairs[s..e])).unwrap_or_default();

    let tolerance = if opts.tolerance.is_finite() && opts.tolerance > 0.0 {
        opts.tolerance.max(1e-6)
    } else {
        diags.push(
            Diagnostic::warning(
                "import.dxf.bad_tolerance",
                "The curve tolerance must be a positive number; used 0.01 mm.",
            )
            .arg("tolerance", opts.tolerance),
        );
        0.01
    };

    let mut st = State { tol: tolerance, layer_colors, diags, ..State::default() };
    let root = Transform::uniform(factor);
    for e in &entities {
        // Paper-space entities are not part of the model (dxf-curves.js:356-357).
        if first(e.codes, 67) == Some(1.0) {
            continue;
        }
        entity_to_paths(e, &blocks, &mut st, &root, None, 0);
    }
    st.finish_diagnostics();

    let mut d = Drawing { paths: st.out, source_units, diagnostics: st.diags };
    warn_if_empty(&mut d);
    Ok(d)
}

// ---------------------------------------------------------------- reading group-code pairs

#[derive(Clone, Copy, Debug)]
struct Pair<'a> {
    code: i32,
    value: &'a str,
}

/// UTF-8 when valid, else Latin-1 (close to the Windows code pages older DXF files use).
fn decode(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    }
}

/// Splits on `\r\n`, `\r` or `\n`, like `text.split(/\r\n|\r|\n/)`.
fn split_lines(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let b = text.as_bytes();
    let (mut start, mut i) = (0, 0);
    while i < b.len() {
        match b[i] {
            b'\n' => {
                out.push(&text[start..i]);
                i += 1;
                start = i;
            }
            b'\r' => {
                out.push(&text[start..i]);
                i += if b.get(i + 1) == Some(&b'\n') { 2 } else { 1 };
                start = i;
            }
            _ => i += 1,
        }
    }
    out.push(&text[start..]);
    out
}

/// Pairs (code line, value line). A code line that is not a number is skipped so the reader
/// re-aligns, as in dxf-curves.js:16-25.
fn read_pairs<'a>(lines: &[&'a str]) -> Vec<Pair<'a>> {
    let mut pairs = Vec::with_capacity(lines.len() / 2);
    let mut i = 0;
    while i + 1 < lines.len() {
        match js_int(lines[i]) {
            Some(code) => {
                pairs.push(Pair { code, value: lines[i + 1].trim() });
                i += 2;
            }
            None => i += 1,
        }
    }
    pairs
}

/// JavaScript `parseInt(s, 10)`: leading integer, or None.
fn js_int(s: &str) -> Option<i32> {
    let t = s.trim();
    let (neg, digits) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let end = digits.bytes().position(|c| !c.is_ascii_digit()).unwrap_or(digits.len());
    if end == 0 {
        return None;
    }
    let v: i64 = digits[..end].parse().ok()?;
    let v = if neg { -v } else { v };
    i32::try_from(v).ok()
}

/// JavaScript `parseFloat`: the longest leading decimal number. NaN when there is none or the
/// value is not finite.
fn js_float(s: &str) -> f64 {
    let t = s.trim();
    if let Ok(v) = t.parse::<f64>()
        && t.bytes().all(|c| c.is_ascii_digit() || matches!(c, b'+' | b'-' | b'.' | b'e' | b'E'))
    {
        return if v.is_finite() { v } else { f64::NAN };
    }
    let b = t.as_bytes();
    let mut i = 0;
    if matches!(b.first(), Some(b'+' | b'-')) {
        i = 1;
    }
    let int_start = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let mut digits = i - int_start;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        let frac_start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        digits += i - frac_start;
    }
    if digits == 0 {
        return f64::NAN;
    }
    let mut end = i;
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if matches!(b.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        let exp_start = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > exp_start {
            end = j;
        }
    }
    match t[..end].parse::<f64>() {
        Ok(v) if v.is_finite() => v,
        _ => f64::NAN,
    }
}

/// Section name → pair range (after the `2 / NAME` pair, up to `0 / ENDSEC`).
fn find_sections(pairs: &[Pair]) -> HashMap<String, (usize, usize)> {
    let mut out = HashMap::new();
    let mut i = 0;
    while i < pairs.len() {
        if pairs[i].code == 0
            && pairs[i].value.eq_ignore_ascii_case("SECTION")
            && let Some(name) = pairs.get(i + 1).filter(|p| p.code == 2)
        {
            let s = i + 2;
            let mut j = s;
            while j < pairs.len() && !(pairs[j].code == 0 && pairs[j].value.eq_ignore_ascii_case("ENDSEC")) {
                j += 1;
            }
            out.insert(name.value.to_ascii_uppercase(), (s.min(j), j)); // a repeated section wins, as in dxf-curves.js:336
            i = j;
        }
        i += 1;
    }
    out
}

// ---------------------------------------------------------------- entities

#[derive(Clone, Copy, Debug)]
struct Vertex {
    x: f64,
    y: f64,
    bulge: f64,
}

#[derive(Debug)]
struct Entity<'a> {
    kind: String,
    codes: &'a [Pair<'a>],
    /// For `POLYLINE`: the `VERTEX` records that followed it.
    vertices: Vec<Vertex>,
}

/// One entity per `0 / TYPE` pair, holding the pairs up to the next `0` (dxf-curves.js:28-41).
fn split_entities<'a>(pairs: &'a [Pair<'a>]) -> Vec<Entity<'a>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < pairs.len() {
        if pairs[i].code == 0 {
            let start = i + 1;
            let mut j = start;
            while j < pairs.len() && pairs[j].code != 0 {
                j += 1;
            }
            out.push(Entity {
                kind: pairs[i].value.to_ascii_uppercase(),
                codes: &pairs[start..j],
                vertices: Vec::new(),
            });
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

/// Moves the `VERTEX` records after each `POLYLINE` into it and drops the `SEQEND`
/// (dxf-curves.js:310-327). Spline frame control points (vertex flag 16) are skipped.
fn attach_vertices(ents: Vec<Entity<'_>>) -> Vec<Entity<'_>> {
    let mut out = Vec::with_capacity(ents.len());
    let mut it = ents.into_iter().peekable();
    while let Some(mut e) = it.next() {
        if e.kind == "POLYLINE" {
            while let Some(v) = it.next_if(|n| n.kind == "VERTEX") {
                if (first_or(v.codes, 70, 0.0) as i64) & 16 != 0 {
                    continue;
                }
                e.vertices.push(Vertex {
                    x: first_or(v.codes, 10, 0.0),
                    y: first_or(v.codes, 20, 0.0),
                    bulge: first_or(v.codes, 42, 0.0),
                });
            }
            it.next_if(|n| n.kind == "SEQEND");
        }
        out.push(e);
    }
    out
}

/// First value of group code `c`, parsed (NaN if present but not a number).
fn first(codes: &[Pair], c: i32) -> Option<f64> {
    codes.iter().find(|p| p.code == c).map(|p| js_float(p.value))
}
fn first_or(codes: &[Pair], c: i32, def: f64) -> f64 {
    first(codes, c).unwrap_or(def)
}
fn first_str<'a>(codes: &[Pair<'a>], c: i32) -> Option<&'a str> {
    codes.iter().find(|p| p.code == c).map(|p| p.value)
}
fn first_int(codes: &[Pair], c: i32) -> Option<i64> {
    codes.iter().find(|p| p.code == c).and_then(|p| js_int(p.value)).map(i64::from)
}
fn all(codes: &[Pair], c: i32) -> Vec<f64> {
    codes.iter().filter(|p| p.code == c).map(|p| js_float(p.value)).collect()
}

/// Entity types this importer draws; anything else is reported as unsupported.
const KNOWN: &[&str] = &["LINE", "LWPOLYLINE", "POLYLINE", "CIRCLE", "ARC", "ELLIPSE", "SPLINE", "INSERT"];
/// Entity types that carry no geometry of their own and are skipped silently.
const STRUCTURAL: &[&str] = &["VERTEX", "SEQEND", "BLOCK", "ENDBLK", "EOF", "ENDSEC", "SECTION", "VIEWPORT"];

// ---------------------------------------------------------------- header, tables, blocks

fn resolve_units(
    pairs: &[Pair],
    sections: &HashMap<String, (usize, usize)>,
    opts: &DxfOptions,
    diags: &mut Diagnostics,
) -> (f64, Option<Units>) {
    // $INSUNITS is the pair right after `9 / $INSUNITS`, group code 70.
    let code = sections.get("HEADER").and_then(|&(s, e)| {
        let h = &pairs[s..e];
        h.iter()
            .position(|p| p.code == 9 && p.value.eq_ignore_ascii_case("$INSUNITS"))
            .and_then(|i| h.get(i + 1))
            .filter(|p| p.code == 70)
            .and_then(|p| js_int(p.value))
    });
    let declared = code.and_then(Units::from_dxf_insunits);
    if let Some(u) = opts.force_units {
        diags.push(
            Diagnostic::info(
                "import.dxf.units_forced",
                format!("Units set to {} instead of the file's units.", u.symbol()),
            )
            .arg("units", u.symbol()),
        );
        return (u.to_mm(), declared);
    }
    match (code, declared) {
        (_, Some(u)) => (u.to_mm(), Some(u)),
        (None | Some(0), None) => {
            let u = opts.assume_units;
            diags.push(
                Diagnostic::warning(
                    "import.dxf.units_assumed",
                    format!("The file does not say which units it uses ($INSUNITS); read it as {}.", u.symbol()),
                )
                .arg("units", u.symbol()),
            );
            (u.to_mm(), None)
        }
        (Some(c), None) => match other_insunits(c) {
            Some((name, f)) => {
                diags.push(
                    Diagnostic::info("import.dxf.units_other", format!("The file is in {name}; converted to mm."))
                        .arg("units", name),
                );
                (f, None)
            }
            None => {
                let u = opts.assume_units;
                diags.push(
                    Diagnostic::warning(
                        "import.dxf.units_unknown",
                        format!("Unknown $INSUNITS value {c}; read the file as {}.", u.symbol()),
                    )
                    .arg("code", c)
                    .arg("units", u.symbol()),
                );
                (u.to_mm(), None)
            }
        },
    }
}

/// `$INSUNITS` codes that `Units` has no variant for: (name, mm per unit).
fn other_insunits(code: i32) -> Option<(&'static str, f64)> {
    Some(match code {
        3 => ("miles", 1_609_344.0),
        7 => ("kilometres", 1e6),
        8 => ("microinches", 25.4e-6),
        9 => ("mils", 0.0254),
        10 => ("yards", 914.4),
        11 => ("angstroms", 1e-7),
        12 => ("nanometres", 1e-6),
        13 => ("microns", 1e-3),
        14 => ("decimetres", 100.0),
        15 => ("decametres", 1e4),
        16 => ("hectometres", 1e5),
        17 => ("gigametres", 1e12),
        _ => return None,
    })
}

/// Layer name → colour, from the `LAYER` entries of the TABLES section.
fn read_layer_colors(pairs: &[Pair]) -> HashMap<String, u32> {
    let mut out = HashMap::new();
    for e in split_entities(pairs) {
        if e.kind != "LAYER" {
            continue;
        }
        let Some(name) = first_str(e.codes, 2) else { continue };
        let color = match first_int(e.codes, 420) {
            Some(tc) => Some((tc & 0xFF_FFFF) as u32),
            // A negative colour means the layer is off; the colour is its absolute value.
            None => first_int(e.codes, 62).and_then(|c| aci_rgb(c.unsigned_abs())),
        };
        if let Some(c) = color {
            out.insert(name.to_string(), c);
        }
    }
    out
}

#[derive(Debug)]
struct Block<'a> {
    base: Point,
    ents: Vec<Entity<'a>>,
}

/// Block name → base point and entities (dxf-curves.js:334-347).
fn read_blocks<'a>(pairs: &'a [Pair<'a>]) -> HashMap<String, Block<'a>> {
    let mut out: HashMap<String, Block<'a>> = HashMap::new();
    let mut cur: Option<(String, Block<'a>)> = None;
    for e in attach_vertices(split_entities(pairs)) {
        match e.kind.as_str() {
            "BLOCK" => {
                if let Some((n, b)) = cur.take() {
                    out.insert(n, b);
                }
                let name = first_str(e.codes, 2).unwrap_or("").to_string();
                let base = Point::new(first_or(e.codes, 10, 0.0), first_or(e.codes, 20, 0.0));
                cur = Some((name, Block { base, ents: Vec::new() }));
            }
            "ENDBLK" => {
                if let Some((n, b)) = cur.take() {
                    out.insert(n, b);
                }
            }
            _ => {
                if let Some((_, b)) = cur.as_mut() {
                    b.ents.push(e);
                }
            }
        }
    }
    if let Some((n, b)) = cur.take() {
        out.insert(n, b);
    }
    out
}

/// AutoCAD Colour Index → 0xRRGGBB. Colour 7 ("white/black") is returned as white.
fn aci_rgb(i: u64) -> Option<u32> {
    let rgb = |r: u32, g: u32, b: u32| (r << 16) | (g << 8) | b;
    Some(match i {
        1 => rgb(255, 0, 0),
        2 => rgb(255, 255, 0),
        3 => rgb(0, 255, 0),
        4 => rgb(0, 255, 255),
        5 => rgb(0, 0, 255),
        6 => rgb(255, 0, 255),
        7 => rgb(255, 255, 255),
        8 => rgb(128, 128, 128),
        9 => rgb(192, 192, 192),
        10..=249 => {
            let idx = i - 10;
            let hue = (idx / 10) as f64 * 15.0;
            let sub = idx % 10;
            let level = [255.0, 165.0, 127.0, 76.0, 38.0][(sub / 2) as usize];
            let pastel = sub % 2 == 1;
            let (r, g, b) = hue_rgb(hue);
            let ch = |f: f64| {
                let f = if pastel { f * 0.5 + 0.5 } else { f };
                (level * f).floor() as u32
            };
            rgb(ch(r), ch(g), ch(b))
        }
        250 => rgb(51, 51, 51),
        251 => rgb(80, 80, 80),
        252 => rgb(105, 105, 105),
        253 => rgb(130, 130, 130),
        254 => rgb(190, 190, 190),
        255 => rgb(255, 255, 255),
        _ => return None,
    })
}

/// Fully saturated colour of a hue (degrees), channels 0..=1.
fn hue_rgb(h: f64) -> (f64, f64, f64) {
    let hp = h / 60.0;
    let f = hp - hp.floor();
    match hp.floor() as i64 {
        0 => (1.0, f, 0.0),
        1 => (1.0 - f, 1.0, 0.0),
        2 => (0.0, 1.0, f),
        3 => (0.0, 1.0 - f, 1.0),
        4 => (f, 0.0, 1.0),
        _ => (1.0, 0.0, 1.0 - f),
    }
}

// ---------------------------------------------------------------- entities to paths

/// What block content inherits from the `INSERT` that placed it.
#[derive(Clone, Debug)]
struct Inherit {
    layer: String,
    color: Option<u32>,
}

#[derive(Default)]
struct State {
    tol: f64,
    layer_colors: HashMap<String, u32>,
    out: Vec<DrawingPath>,
    diags: Diagnostics,
    points: usize,
    expansions: usize,
    stack: Vec<String>,
    unsupported: BTreeMap<String, usize>,
    not_finite: usize,
    missing_blocks: BTreeMap<String, usize>,
    recursive_blocks: BTreeMap<String, usize>,
    too_deep: bool,
    too_large: bool,
    array_clamped: bool,
    spline_fallback: usize,
}

impl State {
    fn emit(&mut self, pts: Vec<Point>, closed: bool, xf: &Transform, layer: &str, color: Option<u32>) {
        if pts.len() < 2 || self.too_large {
            return;
        }
        if self.points + pts.len() > MAX_POINTS {
            self.too_large = true;
            return;
        }
        self.points += pts.len();
        let mapped = pts.into_iter().map(|p| xf.apply(p)).collect();
        match finish_path(mapped, closed) {
            Ok(path) => self.out.push(DrawingPath { path, layer: layer.to_string(), color }),
            Err(Dropped::NotFinite) => self.not_finite += 1,
            Err(Dropped::Degenerate) => {}
        }
    }

    fn layer_color(&self, layer: &str) -> Option<u32> {
        self.layer_colors.get(layer).copied()
    }

    fn finish_diagnostics(&mut self) {
        for (kind, n) in std::mem::take(&mut self.unsupported) {
            self.diags.push(
                Diagnostic::warning(
                    "import.dxf.unsupported_entity",
                    format!("Skipped {n} {kind} entities (not supported)."),
                )
                .arg("entity", &kind)
                .arg("count", n),
            );
        }
        for (name, n) in std::mem::take(&mut self.missing_blocks) {
            self.diags.push(
                Diagnostic::warning(
                    "import.dxf.missing_block",
                    format!("{n} INSERT(s) refer to block \"{name}\", which is not defined."),
                )
                .arg("block", &name)
                .arg("count", n),
            );
        }
        for (name, n) in std::mem::take(&mut self.recursive_blocks) {
            self.diags.push(
                Diagnostic::warning(
                    "import.dxf.recursive_block",
                    format!("Block \"{name}\" inserts itself; skipped {n} recursive insert(s)."),
                )
                .arg("block", &name)
                .arg("count", n),
            );
        }
        if self.too_deep {
            self.diags.push(
                Diagnostic::warning(
                    "import.dxf.nesting_too_deep",
                    format!("Blocks nested deeper than {MAX_DEPTH} levels were skipped."),
                )
                .arg("max", MAX_DEPTH),
            );
        }
        if self.array_clamped {
            self.diags.push(
                Diagnostic::warning(
                    "import.dxf.array_too_large",
                    format!("An INSERT array had more than {MAX_ARRAY_COPIES} copies; it was cut short."),
                )
                .arg("max", MAX_ARRAY_COPIES),
            );
        }
        if self.too_large {
            self.diags.push(
                Diagnostic::error(
                    "import.too_large",
                    format!("The drawing has more than {MAX_POINTS} points; the rest was not imported."),
                )
                .arg("max", MAX_POINTS),
            );
        }
        if self.not_finite > 0 {
            self.diags.push(
                Diagnostic::warning(
                    "import.dxf.bad_number",
                    format!("Skipped {} entities with invalid or out-of-range numbers.", self.not_finite),
                )
                .arg("count", self.not_finite),
            );
        }
        if self.spline_fallback > 0 {
            self.diags.push(
                Diagnostic::info(
                    "import.dxf.spline_fallback",
                    format!(
                        "{} SPLINE(s) had unusable knots; drawn as a smooth curve through their points.",
                        self.spline_fallback
                    ),
                )
                .arg("count", self.spline_fallback),
            );
        }
    }
}

/// Number of segments for an arc of radius `r` (mm) and `sweep` radians, so the chord height
/// stays under `tol` (dxf-curves.js:57-64).
fn seg_count(r: f64, sweep: f64, tol: f64) -> usize {
    let r = r.abs();
    let sweep = sweep.abs();
    if !(r.is_finite() && sweep.is_finite()) {
        return 4;
    }
    if r <= tol {
        return (sweep / (PI / 8.0)).ceil().max(2.0) as usize;
    }
    let step = 2.0 * (1.0 - tol / r).clamp(-1.0, 1.0).acos();
    let n = (sweep / step).ceil();
    n.clamp(4.0, 1440.0) as usize
}

/// Counter-clockwise sweep from `a0` to `a1` in (0, 2π], as dxf-curves.js:67-69.
fn ccw_sweep(a0: f64, a1: f64) -> Option<f64> {
    let s = a1 - a0;
    if !s.is_finite() {
        return None;
    }
    if s > 0.0 {
        return Some(if s > TAU + 1e-9 { TAU } else { s });
    }
    let r = s.rem_euclid(TAU);
    Some(if r <= 0.0 { TAU } else { r })
}

fn arc_points(c: Point, r: f64, a0: f64, a1: f64, tol: f64) -> Option<Vec<Point>> {
    let sweep = ccw_sweep(a0, a1)?;
    let n = seg_count(r, sweep, tol);
    Some(
        (0..=n)
            .map(|i| {
                c + Point::new((a0 + sweep * i as f64 / n as f64).cos(), (a0 + sweep * i as f64 / n as f64).sin()) * r
            })
            .collect(),
    )
}

/// Points after `p0` along a bulge segment to `p1` (bulge = tan(θ/4), positive = CCW),
/// dxf-curves.js:78-96.
fn bulge_points(p0: Point, p1: Point, b: f64, tol: f64, out: &mut Vec<Point>) {
    if b == 0.0 || b.abs() < 1e-12 || !b.is_finite() {
        out.push(p1);
        return;
    }
    let d = p1 - p0;
    let chord = d.length();
    if chord < 1e-12 || !chord.is_finite() {
        out.push(p1);
        return;
    }
    let theta = 4.0 * b.atan();
    let r = chord / (2.0 * (theta.abs() / 2.0).sin());
    let m = p0.lerp(p1, 0.5);
    let dist = (chord / 2.0) / (theta / 2.0).tan();
    let nrm = Point::new(-d.y / chord, d.x / chord);
    let c = m + nrm * dist;
    let a0 = (p0.y - c.y).atan2(p0.x - c.x);
    let n = seg_count(r, theta, tol);
    for i in 1..n {
        let a = a0 + theta * i as f64 / n as f64;
        out.push(c + Point::new(a.cos(), a.sin()) * r);
    }
    out.push(p1);
}

/// dxf-curves.js:98-107.
fn poly_with_bulge(verts: &[Vertex], closed: bool, tol: f64) -> Vec<Point> {
    let Some(v0) = verts.first() else { return Vec::new() };
    let mut pts = vec![Point::new(v0.x, v0.y)];
    let n = verts.len();
    let last = if closed { n } else { n - 1 };
    for i in 0..last {
        let (a, b) = (verts[i], verts[(i + 1) % n]);
        bulge_points(Point::new(a.x, a.y), Point::new(b.x, b.y), a.bulge, tol, &mut pts);
    }
    pts
}

fn ellipse_points(c: &[Pair], tol: f64, mirrored: bool) -> Option<(Vec<Point>, bool)> {
    let center = Point::new(first_or(c, 10, 0.0), first_or(c, 20, 0.0));
    let major = Point::new(first_or(c, 11, 1.0), first_or(c, 21, 0.0));
    let ratio = first_or(c, 40, 1.0);
    let (t0, t1) = (first_or(c, 41, 0.0), first_or(c, 42, TAU));
    let a = major.length();
    let b = a * ratio;
    let rot = major.y.atan2(major.x);
    let sweep = ccw_sweep(t0, t1)?;
    let n = seg_count(a, sweep, tol);
    let (s, co) = rot.sin_cos();
    // The minor axis is extrusion × major axis; with extrusion (0,0,-1) it points the other way.
    let side = if mirrored { -1.0 } else { 1.0 };
    let pts = (0..=n)
        .map(|i| {
            let t = t0 + sweep * i as f64 / n as f64;
            let (ex, ey) = (a * t.cos(), side * b * t.sin());
            Point::new(center.x + ex * co - ey * s, center.y + ex * s + ey * co)
        })
        .collect();
    Some((pts, (sweep - TAU).abs() < 1e-6))
}

// ---- NURBS (de Boor), dxf-curves.js:109-149

fn find_span(k: usize, p: usize, u: f64, knots: &[f64]) -> usize {
    let n = k - 1;
    if u >= knots[n + 1] {
        return n;
    }
    if u <= knots[p] {
        return p;
    }
    let (mut lo, mut hi) = (p, n + 1);
    let mut mid = (lo + hi) / 2;
    // Knots are validated as non-decreasing, so this halves the interval every step.
    for _ in 0..128 {
        if !(u < knots[mid] || u >= knots[mid + 1]) {
            break;
        }
        if u < knots[mid] {
            hi = mid;
        } else {
            lo = mid;
        }
        mid = (lo + hi) / 2;
    }
    mid
}

fn de_boor(p: usize, knots: &[f64], ctrl: &[Point], w: &[f64], u: f64) -> Point {
    let k = find_span(ctrl.len(), p, u, knots);
    let mut d: Vec<(f64, f64, f64)> = (0..=p)
        .map(|j| {
            let (cp, wt) = (ctrl[j + k - p], w[j + k - p]);
            (cp.x * wt, cp.y * wt, wt)
        })
        .collect();
    for r in 1..=p {
        for j in (r..=p).rev() {
            let i = j + k - p;
            let den = knots[i + p - r + 1] - knots[i];
            let al = if den == 0.0 { 0.0 } else { (u - knots[i]) / den };
            let (a, b) = (d[j - 1], d[j]);
            d[j] = ((1.0 - al) * a.0 + al * b.0, (1.0 - al) * a.1 + al * b.1, (1.0 - al) * a.2 + al * b.2);
        }
    }
    let q = d[p];
    Point::new(q.0 / q.2, q.1 / q.2)
}

/// Returns the spline's points and whether it is closed (dxf-curves.js:151-182).
fn spline_points(c: &[Pair], scale: f64, st: &mut State) -> (Vec<Point>, bool) {
    let deg = first_or(c, 71, 3.0);
    let closed = (first_or(c, 70, 0.0) as i64) & 1 == 1;
    let knots = all(c, 40);
    let wts = all(c, 41);
    let (cx, cy) = (all(c, 10), all(c, 20));
    let (fx, fy) = (all(c, 11), all(c, 21));
    let ctrl: Vec<Point> = cx.iter().zip(&cy).map(|(&x, &y)| Point::new(x, y)).collect();

    let usable = deg.fract() == 0.0
        && deg >= 1.0
        && (deg as usize) < ctrl.len()
        && knots.len() == ctrl.len() + deg as usize + 1
        && knots.iter().all(|k| k.is_finite())
        && knots.windows(2).all(|w| w[0] <= w[1]);
    if ctrl.len() >= 2 && usable && knots[ctrl.len()] > knots[deg as usize] {
        let p = deg as usize;
        let w: Vec<f64> =
            (0..ctrl.len()).map(|i| if wts.len() == ctrl.len() && wts[i] > 0.0 { wts[i] } else { 1.0 }).collect();
        let (u0, u1) = (knots[p], knots[ctrl.len()]);
        // Sample count from the control polygon length, at about 0.5 mm spacing.
        let len: f64 = ctrl.windows(2).map(|s| s[0].distance(s[1])).sum::<f64>() * scale;
        let n = ((ctrl.len() * 12) as f64).max((len / 0.5).ceil());
        let n = if n.is_finite() { n.clamp(16.0, 5000.0) as usize } else { 5000 };
        let mut pts: Vec<Point> = (0..=n)
            .map(|s| {
                let mut u = u0 + (u1 - u0) * s as f64 / n as f64;
                if s == n {
                    u = u1 - 1e-12 * u1.abs().max(1.0);
                }
                de_boor(p, &knots, &ctrl, &w, u)
            })
            .collect();
        if let Some(last) = pts.last_mut() {
            *last = de_boor(p, &knots, &ctrl, &w, u1 - 1e-9 * (u1 - u0).abs().max(1.0));
        }
        return (pts, closed);
    }
    let mut fit: Vec<Point> = fx.iter().zip(&fy).map(|(&x, &y)| Point::new(x, y)).collect();
    if fit.len() < 2 && ctrl.len() >= 2 {
        if !knots.is_empty() || ctrl.len() > 2 {
            st.spline_fallback += 1;
        }
        fit = ctrl;
    }
    (catmull_rom(&fit, closed), closed)
}

/// Catmull-Rom curve through `f`, 16 points per span (dxf-curves.js:184-202).
fn catmull_rom(f: &[Point], closed: bool) -> Vec<Point> {
    let n = f.len();
    if n < 3 {
        return f.to_vec();
    }
    let mut out = vec![f[0]];
    let segs = if closed { n } else { n - 1 };
    for i in 0..segs {
        let p0 = f[if closed { (i + n - 1) % n } else { i.saturating_sub(1) }];
        let p1 = f[i];
        let p2 = f[(i + 1) % n];
        let p3 = f[if closed { (i + 2) % n } else { (i + 2).min(n - 1) }];
        for t in 1..=16 {
            let s = t as f64 / 16.0;
            let (s2, s3) = (s * s, s * s * s);
            let cr = |a: f64, b: f64, c: f64, d: f64| {
                0.5 * (2.0 * b
                    + (-a + c) * s
                    + (2.0 * a - 5.0 * b + 4.0 * c - d) * s2
                    + (-a + 3.0 * b - 3.0 * c + d) * s3)
            };
            out.push(Point::new(cr(p0.x, p1.x, p2.x, p3.x), cr(p0.y, p1.y, p2.y, p3.y)));
        }
    }
    out
}

/// Negates X when the entity's extrusion direction points down (OCS Z = −1),
/// dxf-curves.js:206-210.
fn mirror_if_needed(c: &[Pair], mut pts: Vec<Point>) -> Vec<Point> {
    if first_or(c, 230, 1.0) < 0.0 {
        for p in &mut pts {
            p.x = -p.x;
        }
    }
    pts
}

/// Resolved layer and colour of an entity, taking `INSERT` inheritance into account.
fn layer_and_color(c: &[Pair], st: &State, inherit: Option<&Inherit>) -> (String, Option<u32>) {
    let own = first_str(c, 8).unwrap_or("0");
    let layer = match inherit {
        Some(i) if own == "0" => i.layer.clone(),
        _ => own.to_string(),
    };
    let color = match first_int(c, 420) {
        Some(tc) => Some((tc & 0xFF_FFFF) as u32),
        None => match first_int(c, 62) {
            Some(0) => inherit.and_then(|i| i.color), // BYBLOCK
            Some(256) | None => st.layer_color(&layer),
            Some(i) if (1..=255).contains(&i) => aci_rgb(i as u64),
            Some(_) => None,
        },
    };
    (layer, color)
}

/// dxf-curves.js:212-307.
fn entity_to_paths(
    ent: &Entity,
    blocks: &HashMap<String, Block>,
    st: &mut State,
    xf: &Transform,
    inherit: Option<&Inherit>,
    depth: usize,
) {
    if st.too_large {
        return;
    }
    let c = ent.codes;
    let scale = max_scale(xf);
    if !(scale.is_finite() && scale > 0.0) {
        return; // a zero or invalid block scale collapses everything to a point
    }
    // Tolerance in the entity's own units, so the result is within `st.tol` mm.
    let tol = st.tol / scale;
    let (layer, color) = layer_and_color(c, st, inherit);
    match ent.kind.as_str() {
        "LINE" => {
            let pts = vec![
                Point::new(first_or(c, 10, 0.0), first_or(c, 20, 0.0)),
                Point::new(first_or(c, 11, 0.0), first_or(c, 21, 0.0)),
            ];
            st.emit(pts, false, xf, &layer, color);
        }
        "LWPOLYLINE" => {
            let mut verts: Vec<Vertex> = Vec::new();
            for p in c {
                let v = js_float(p.value);
                match p.code {
                    10 => verts.push(Vertex { x: v, y: 0.0, bulge: 0.0 }),
                    20 => {
                        if let Some(cur) = verts.last_mut() {
                            cur.y = v;
                        }
                    }
                    42 => {
                        if let Some(cur) = verts.last_mut() {
                            cur.bulge = v;
                        }
                    }
                    _ => {}
                }
            }
            let closed = (first_or(c, 70, 0.0) as i64) & 1 == 1;
            let pts = mirror_if_needed(c, poly_with_bulge(&verts, closed, tol));
            st.emit(pts, closed, xf, &layer, color);
        }
        "POLYLINE" => {
            let flags = first_or(c, 70, 0.0) as i64;
            if flags & (16 | 64) != 0 {
                *st.unsupported.entry("POLYLINE (mesh)".to_string()).or_default() += 1;
                return;
            }
            let closed = flags & 1 == 1;
            let pts = mirror_if_needed(c, poly_with_bulge(&ent.vertices, closed, tol));
            st.emit(pts, closed, xf, &layer, color);
        }
        "CIRCLE" => {
            let r = first_or(c, 40, 0.0);
            let center = Point::new(first_or(c, 10, 0.0), first_or(c, 20, 0.0));
            if r > 0.0
                && let Some(pts) = arc_points(center, r, 0.0, TAU, tol)
            {
                st.emit(mirror_if_needed(c, pts), true, xf, &layer, color);
            }
        }
        "ARC" => {
            let r = first_or(c, 40, 0.0);
            let center = Point::new(first_or(c, 10, 0.0), first_or(c, 20, 0.0));
            let (a0, a1) = (first_or(c, 50, 0.0).to_radians(), first_or(c, 51, 360.0).to_radians());
            if r > 0.0
                && let Some(pts) = arc_points(center, r, a0, a1, tol)
            {
                st.emit(mirror_if_needed(c, pts), false, xf, &layer, color);
            }
        }
        "ELLIPSE" => {
            let mirrored = first_or(c, 230, 1.0) < 0.0;
            if let Some((pts, closed)) = ellipse_points(c, tol, mirrored) {
                st.emit(pts, closed, xf, &layer, color);
            }
        }
        "SPLINE" => {
            let (pts, closed) = spline_points(c, scale, st);
            st.emit(pts, closed, xf, &layer, color);
        }
        "INSERT" => insert(c, blocks, st, xf, Inherit { layer, color }, depth),
        k if STRUCTURAL.contains(&k) => {}
        k => *st.unsupported.entry(k.to_string()).or_default() += 1,
    }
}

fn insert(c: &[Pair], blocks: &HashMap<String, Block>, st: &mut State, xf: &Transform, inh: Inherit, depth: usize) {
    if depth > MAX_DEPTH {
        st.too_deep = true;
        return;
    }
    let name = first_str(c, 2).unwrap_or("");
    let Some(blk) = blocks.get(name) else {
        *st.missing_blocks.entry(name.to_string()).or_default() += 1;
        return;
    };
    if st.stack.iter().any(|n| n == name) {
        *st.recursive_blocks.entry(name.to_string()).or_default() += 1;
        return;
    }
    let ins = Point::new(first_or(c, 10, 0.0), first_or(c, 20, 0.0));
    let (sx, sy) = (first_or(c, 41, 1.0), first_or(c, 42, 1.0));
    let rot = first_or(c, 50, 0.0).to_radians();
    // `for (ci = 0; ci < cols; ci++)` runs ceil(cols) times; NaN runs zero times.
    let count = |v: f64| if v.is_nan() { 0 } else { v.max(1.0).ceil().min(MAX_ARRAY_COPIES as f64) as usize };
    let (cols, rows) = (count(first_or(c, 70, 1.0)), count(first_or(c, 71, 1.0)));
    let (cs, rs) = (first_or(c, 44, 0.0), first_or(c, 45, 0.0));
    let mirrored = first_or(c, 230, 1.0) < 0.0;
    let mut copies = 0usize;
    st.stack.push(name.to_string());
    'outer: for ci in 0..cols {
        for ri in 0..rows {
            copies += 1;
            st.expansions += 1;
            if copies > MAX_ARRAY_COPIES {
                st.array_clamped = true;
                break 'outer;
            }
            if st.expansions > MAX_EXPANSIONS || st.too_large {
                st.too_large = true;
                break 'outer;
            }
            let mut local = Transform::translate(-blk.base.x, -blk.base.y)
                .then(Transform::scale(sx, sy))
                .then(Transform::translate(ci as f64 * cs, ri as f64 * rs))
                .then(Transform::rotate(rot))
                .then(Transform::translate(ins.x, ins.y));
            if mirrored {
                local = local.then(Transform::scale(-1.0, 1.0));
            }
            let child = local.then(*xf);
            for be in &blk.ents {
                entity_to_paths(be, blocks, st, &child, Some(&inh), depth + 1);
            }
        }
    }
    st.stack.pop();
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;

    fn dxf(body: &[&str]) -> String {
        let mut s = String::new();
        for l in body {
            s.push_str(l);
            s.push('\n');
        }
        s
    }

    fn mm_header() -> Vec<&'static str> {
        vec!["0", "SECTION", "2", "HEADER", "9", "$INSUNITS", "70", "4", "0", "ENDSEC"]
    }

    fn entities(ents: &[&str]) -> String {
        let mut v = mm_header();
        v.extend(["0", "SECTION", "2", "ENTITIES"]);
        v.extend_from_slice(ents);
        v.extend(["0", "ENDSEC", "0", "EOF"]);
        dxf(&v)
    }

    fn load(s: &str) -> Drawing {
        import(s.as_bytes(), &DxfOptions::default()).unwrap()
    }

    #[test]
    fn js_number_parsing() {
        assert_eq!(js_int(" 70 "), Some(70));
        assert_eq!(js_int("-5x"), Some(-5));
        assert_eq!(js_int("x5"), None);
        assert_eq!(js_float("1.5e3"), 1500.0);
        assert_eq!(js_float("12abc"), 12.0);
        assert_eq!(js_float(".5"), 0.5);
        assert_eq!(js_float("1.5.3"), 1.5);
        assert_eq!(js_float("2e"), 2.0);
        assert!(js_float("inf").is_nan());
        assert!(js_float("NaN").is_nan());
        assert!(js_float("1e999").is_nan());
        assert!(js_float("").is_nan());
    }

    #[test]
    fn line_endings_and_realignment() {
        let crlf = entities(&["0", "LINE", "8", "L", "10", "0", "20", "0", "11", "5", "21", "0"]).replace('\n', "\r\n");
        let d = load(&crlf);
        assert_eq!(d.paths.len(), 1);
        assert_eq!(d.paths[0].layer, "L");
        assert!(!d.paths[0].path.closed);
        let cr = entities(&["0", "LINE", "10", "0", "20", "0", "11", "5", "21", "0"]).replace('\n', "\r");
        assert_eq!(load(&cr).paths.len(), 1);
        // A stray non-numeric line is skipped and the reader re-aligns.
        let stray = entities(&["0", "LINE", "junk", "10", "0", "20", "0", "11", "5", "21", "0"]);
        assert_eq!(load(&stray).paths[0].path.points[1], Point::new(5., 0.));
    }

    #[test]
    fn garbage_and_binary_are_errors_empty_is_ok() {
        assert_eq!(
            import(b"this is not a DXF file\nat all\n12345\n", &DxfOptions::default()),
            Err(ImportError::NotDxf)
        );
        assert_eq!(import(b"AutoCAD Binary DXF\r\n\x1a\0", &DxfOptions::default()), Err(ImportError::BinaryDxf));
        assert_eq!(import(b"", &DxfOptions::default()), Err(ImportError::NotDxf));
        let d = load(&entities(&[]));
        assert!(d.paths.is_empty());
        assert!(d.diagnostics.with_code("import.empty").next().is_some());
        // No sections at all, but entity records: read as a bare entity list.
        let bare = load("0\nLINE\n10\n0\n20\n0\n11\n1\n21\n1\n0\nEOF\n");
        assert_eq!(bare.paths.len(), 1);
    }

    #[test]
    fn insunits() {
        let inch = dxf(&[
            "0",
            "SECTION",
            "2",
            "HEADER",
            "9",
            "$ACADVER",
            "1",
            "AC1015",
            "9",
            "$INSUNITS",
            "70",
            "1",
            "0",
            "ENDSEC",
            "0",
            "SECTION",
            "2",
            "ENTITIES",
            "0",
            "LINE",
            "10",
            "0",
            "20",
            "0",
            "11",
            "1",
            "21",
            "0",
            "0",
            "ENDSEC",
        ]);
        let d = load(&inch);
        assert_eq!(d.source_units, Some(Units::Inch));
        assert_relative_eq!(d.bounds().width(), 25.4);
        assert!(d.diagnostics.is_empty(), "{:?}", d.diagnostics);
        let none = load("0\nSECTION\n2\nENTITIES\n0\nLINE\n10\n0\n20\n0\n11\n1\n21\n0\n0\nENDSEC\n");
        assert_eq!(none.source_units, None);
        assert_relative_eq!(none.bounds().width(), 1.0);
        assert!(none.diagnostics.with_code("import.dxf.units_assumed").next().is_some());
        let forced =
            import(inch.as_bytes(), &DxfOptions { force_units: Some(Units::Millimetre), ..Default::default() })
                .unwrap();
        assert_relative_eq!(forced.bounds().width(), 1.0);
        let mils = inch.replace("$INSUNITS\n70\n1", "$INSUNITS\n70\n9");
        assert_relative_eq!(load(&mils).bounds().width(), 0.0254);
        let weird = inch.replace("$INSUNITS\n70\n1", "$INSUNITS\n70\n99");
        assert!(load(&weird).diagnostics.with_code("import.dxf.units_unknown").next().is_some());
    }

    #[test]
    fn arc_is_open_ccw_and_circle_closed() {
        let d = load(&entities(&[
            "0", "ARC", "10", "0", "20", "0", "40", "10", "50", "0", "51", "90", "0", "CIRCLE", "10", "0", "20", "0",
            "40", "5",
        ]));
        let arc = &d.paths[0].path;
        assert!(!arc.closed);
        assert!(arc.points[0].approx_eq(Point::new(10., 0.), 1e-9));
        assert!(arc.points.last().unwrap().approx_eq(Point::new(0., 10.), 1e-9));
        for p in &arc.points {
            assert_relative_eq!(p.length(), 10.0, epsilon = 1e-9);
        }
        // Chord height within tolerance: n = ceil((π/2) / (2 acos(1 - 0.01/10))).
        let step = 2.0 * (1.0f64 - 0.001).acos();
        assert_eq!(arc.len(), ((PI / 2.0) / step).ceil() as usize + 1);
        let circle = &d.paths[1].path;
        assert!(circle.closed && circle.is_ccw());
        // Arc 350° -> 10° goes through 0°, not the long way round.
        let wrap = load(&entities(&["0", "ARC", "10", "0", "20", "0", "40", "1", "50", "350", "51", "10"]));
        assert!(wrap.bounds().min.x > 0.98);
    }

    #[test]
    fn bulge_semicircle_and_closed_flag() {
        // Open LWPOLYLINE (0,0)->(10,0) with bulge 1: CCW semicircle below the chord.
        let d = load(&entities(&[
            "0",
            "LWPOLYLINE",
            "90",
            "2",
            "70",
            "0",
            "10",
            "0",
            "20",
            "0",
            "42",
            "1",
            "10",
            "10",
            "20",
            "0",
        ]));
        let p = &d.paths[0].path;
        assert!(!p.closed);
        for q in &p.points {
            assert_relative_eq!(q.distance(Point::new(5., 0.)), 5.0, epsilon = 1e-9);
            assert!(q.y <= 1e-9);
        }
        assert_eq!(*p.points.last().unwrap(), Point::new(10., 0.));
        // Closed slot: two bulges.
        let slot = load(&entities(&[
            "0",
            "LWPOLYLINE",
            "70",
            "1",
            "10",
            "0",
            "20",
            "0",
            "10",
            "10",
            "20",
            "0",
            "42",
            "1",
            "10",
            "10",
            "20",
            "4",
            "10",
            "0",
            "20",
            "4",
            "42",
            "1",
        ]));
        let s = &slot.paths[0].path;
        assert!(s.closed);
        assert_relative_eq!(s.bounds().width(), 14.0, epsilon = 1e-6);
    }

    #[test]
    fn extrusion_mirrors_x() {
        let d = load(&entities(&["0", "CIRCLE", "230", "-1", "10", "-110", "20", "35", "40", "5"]));
        assert!(d.bounds().center().approx_eq(Point::new(110., 35.), 1e-9));
        let lw =
            load(&entities(&["0", "LWPOLYLINE", "70", "0", "230", "-1.0", "10", "5", "20", "0", "10", "6", "20", "1"]));
        assert_eq!(lw.paths[0].path.points[0], Point::new(-5., 0.));
    }

    #[test]
    fn mirrored_partial_ellipse_uses_flipped_minor_axis() {
        // Quarter ellipse from t=0 to t=π/2, a=10, b=5. Normal extrusion: ends at (0, 5).
        let up = load(&entities(&[
            "0",
            "ELLIPSE",
            "10",
            "0",
            "20",
            "0",
            "11",
            "10",
            "21",
            "0",
            "40",
            "0.5",
            "41",
            "0",
            "42",
            "1.5707963267948966",
        ]));
        assert!(up.paths[0].path.points.last().unwrap().approx_eq(Point::new(0., 5.), 1e-9));
        assert!(!up.paths[0].path.closed);
        let down = load(&entities(&[
            "0",
            "ELLIPSE",
            "10",
            "0",
            "20",
            "0",
            "11",
            "10",
            "21",
            "0",
            "230",
            "-1",
            "40",
            "0.5",
            "41",
            "0",
            "42",
            "1.5707963267948966",
        ]));
        assert!(down.paths[0].path.points.last().unwrap().approx_eq(Point::new(0., -5.), 1e-9));
        let full = load(&entities(&["0", "ELLIPSE", "10", "0", "20", "0", "11", "0", "21", "8", "40", "0.5"]));
        assert!(full.paths[0].path.closed);
        assert_relative_eq!(full.bounds().width(), 8.0, epsilon = 0.01);
        assert_relative_eq!(full.bounds().height(), 16.0, epsilon = 0.011);
    }

    #[test]
    fn spline_nurbs_and_fit_points() {
        let d = load(&entities(&[
            "0", "SPLINE", "70", "8", "71", "3", "40", "0", "40", "0", "40", "0", "40", "0", "40", "1", "40", "1",
            "40", "1", "40", "1", "10", "60", "20", "0", "10", "65", "20", "20", "10", "75", "20", "20", "10", "80",
            "20", "0", "0", "SPLINE", "70", "8", "71", "3", "11", "90", "21", "0", "11", "95", "21", "10", "11", "100",
            "21", "0",
        ]));
        let s = &d.paths[0].path;
        assert!(s.points[0].approx_eq(Point::new(60., 0.), 1e-9));
        assert!(s.points.last().unwrap().approx_eq(Point::new(80., 0.), 1e-6));
        assert_eq!(s.len(), 104); // max(4 * 12, ceil(51.23 / 0.5)) + 1
        let f = &d.paths[1].path;
        assert_eq!(f.len(), 33);
        assert!(f.points.iter().any(|p| p.approx_eq(Point::new(95., 10.), 1e-9)));
        // Rational quarter circle: weights 1, √2/2, 1 with degree 2.
        let q = load(&entities(&[
            "0",
            "SPLINE",
            "71",
            "2",
            "40",
            "0",
            "40",
            "0",
            "40",
            "0",
            "40",
            "1",
            "40",
            "1",
            "40",
            "1",
            "41",
            "1",
            "41",
            "0.7071067811865476",
            "41",
            "1",
            "10",
            "10",
            "20",
            "0",
            "10",
            "10",
            "20",
            "10",
            "10",
            "0",
            "20",
            "10",
        ]));
        for p in &q.paths[0].path.points {
            assert_relative_eq!(p.length(), 10.0, epsilon = 1e-6);
        }
        // Bad knots fall back to a curve through the control points.
        let bad = load(&entities(&[
            "0", "SPLINE", "71", "3", "40", "1", "40", "0", "10", "0", "20", "0", "10", "5", "20", "5", "10", "9",
            "20", "0",
        ]));
        assert_eq!(bad.paths.len(), 1);
        assert!(bad.diagnostics.with_code("import.dxf.spline_fallback").next().is_some());
    }

    fn with_blocks(blocks: &[&str], ents: &[&str]) -> String {
        let mut v = mm_header();
        v.extend([
            "0", "SECTION", "2", "TABLES", "0", "TABLE", "2", "LAYER", "0", "LAYER", "2", "Red", "62", "-1", "0",
            "ENDTAB", "0", "ENDSEC",
        ]);
        v.extend(["0", "SECTION", "2", "BLOCKS"]);
        v.extend_from_slice(blocks);
        v.extend(["0", "ENDSEC", "0", "SECTION", "2", "ENTITIES"]);
        v.extend_from_slice(ents);
        v.extend(["0", "ENDSEC", "0", "EOF"]);
        dxf(&v)
    }

    const SQ: &[&str] = &[
        "0",
        "BLOCK",
        "2",
        "SQ",
        "10",
        "1",
        "20",
        "1",
        "0",
        "LWPOLYLINE",
        "8",
        "0",
        "62",
        "0",
        "70",
        "1",
        "10",
        "1",
        "20",
        "1",
        "10",
        "3",
        "20",
        "1",
        "10",
        "3",
        "20",
        "3",
        "10",
        "1",
        "20",
        "3",
        "0",
        "ENDBLK",
    ];

    #[test]
    fn insert_scale_rotation_array_and_inheritance() {
        let d = load(&with_blocks(
            SQ,
            &[
                "0", "INSERT", "8", "Red", "2", "SQ", "10", "10", "20", "20", "41", "2", "42", "3", "50", "90", "70",
                "2", "71", "2", "44", "10", "45", "100",
            ],
        ));
        assert_eq!(d.paths.len(), 4);
        // Copy (0,0): block square 2x2 at base (1,1) -> scaled 4x6 -> rotated 90° -> at (10,20).
        let b = d.paths[0].path.bounds();
        assert!(b.min.approx_eq(Point::new(4., 20.), 1e-9) && b.max.approx_eq(Point::new(10., 24.), 1e-9), "{b:?}");
        // Layer 0 + BYBLOCK inherit the INSERT's layer and its BYLAYER colour (layer Red, colour 1).
        assert!(d.paths.iter().all(|p| p.layer == "Red" && p.color == Some(0xFF0000)));
        // Column spacing runs along the rotated X axis (now +Y); row spacing along rotated Y (-X).
        let c = |i: usize| d.paths[i].path.bounds().center();
        let centers: Vec<Point> = (0..4).map(c).collect();
        assert!(centers.iter().any(|p| p.approx_eq(Point::new(7., 32.), 1e-9)), "{centers:?}");
        assert!(centers.iter().any(|p| p.approx_eq(Point::new(-93., 22.), 1e-9)), "{centers:?}");
    }

    #[test]
    fn nested_and_recursive_blocks() {
        let blocks = [
            SQ,
            &[
                "0", "BLOCK", "2", "TWO", "10", "0", "20", "0", "0", "INSERT", "2", "SQ", "10", "0", "20", "0", "0",
                "INSERT", "2", "SQ", "10", "5", "20", "0", "0", "ENDBLK",
            ],
            &[
                "0", "BLOCK", "2", "LOOP", "0", "INSERT", "2", "LOOP", "0", "LINE", "10", "0", "20", "0", "11", "1",
                "21", "1", "0", "ENDBLK",
            ],
        ]
        .concat();
        let d = load(&with_blocks(
            &blocks,
            &[
                "0", "INSERT", "2", "TWO", "10", "100", "20", "0", "41", "2", "42", "2", "0", "INSERT", "2", "LOOP",
                "0", "INSERT", "2", "NOPE",
            ],
        ));
        assert_eq!(d.paths.len(), 3);
        assert_relative_eq!(d.paths[1].path.bounds().min.x, 110.0, epsilon = 1e-9);
        assert!(d.diagnostics.with_code("import.dxf.recursive_block").next().is_some());
        assert!(d.diagnostics.with_code("import.dxf.missing_block").next().is_some());
    }

    #[test]
    fn exponential_blocks_are_bounded() {
        // B0 inserts B1 a million times (array), B1 inserts a line: capped, not hung.
        let blocks = [
            &["0", "BLOCK", "2", "B1", "0", "LINE", "10", "0", "20", "0", "11", "1", "21", "0", "0", "ENDBLK"][..],
            &[
                "0", "BLOCK", "2", "B0", "0", "INSERT", "2", "B1", "70", "1000", "71", "1000", "44", "1", "45", "1",
                "0", "ENDBLK",
            ],
        ]
        .concat();
        let d = load(&with_blocks(&blocks, &["0", "INSERT", "2", "B0", "70", "1e9", "71", "1e9"]));
        assert!(d.paths.len() <= MAX_EXPANSIONS);
        assert!(!d.diagnostics.is_empty());
    }

    #[test]
    fn paper_space_unsupported_and_colors() {
        let d = load(&entities(&[
            "0", "CIRCLE", "67", "1", "10", "0", "20", "0", "40", "5", "0", "TEXT", "1", "hi", "0", "TEXT", "0",
            "LINE", "62", "3", "10", "0", "20", "0", "11", "1", "21", "0", "0", "LINE", "420", "1193046", "10", "0",
            "20", "0", "11", "1", "21", "0",
        ]));
        assert_eq!(d.paths.len(), 2);
        assert_eq!(d.paths[0].color, Some(0x00FF00));
        assert_eq!(d.paths[1].color, Some(0x123456));
        let u: Vec<_> = d.diagnostics.with_code("import.dxf.unsupported_entity").collect();
        assert_eq!(u.len(), 1);
        assert!(u[0].args.contains(&("count".to_string(), "2".to_string())));
    }

    #[test]
    fn aci_palette_samples() {
        assert_eq!(aci_rgb(10), Some(0xFF0000));
        assert_eq!(aci_rgb(11), Some(0xFF7F7F));
        assert_eq!(aci_rgb(13), Some(0xA55252));
        assert_eq!(aci_rgb(30), Some(0xFF7F00));
        assert_eq!(aci_rgb(140), Some(0x00BFFF));
        assert_eq!(aci_rgb(256), None);
    }

    #[test]
    fn bad_numbers_do_not_hang_or_panic() {
        let d = load(&entities(&[
            "0",
            "ARC",
            "10",
            "0",
            "20",
            "0",
            "40",
            "1",
            "50",
            "-1e300",
            "51",
            "1e300",
            "0",
            "CIRCLE",
            "10",
            "1e308",
            "20",
            "0",
            "40",
            "1e308",
            "0",
            "LINE",
            "10",
            "x",
            "20",
            "0",
            "11",
            "1",
            "21",
            "1",
            "0",
            "LWPOLYLINE",
            "10",
            "0",
            "20",
            "0",
            "42",
            "1e200",
            "10",
            "1",
            "20",
            "0",
        ]));
        assert!(d.paths.iter().all(|p| p.path.is_finite()));
        assert!(d.diagnostics.with_code("import.dxf.bad_number").next().is_some());
    }
}
