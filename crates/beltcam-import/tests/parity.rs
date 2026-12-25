//! Parity with GORDIX Studio's importers.
//!
//! Each case in `tests/golden/<case>/` holds the fixture (`input.*`), the page and settings
//! used (`settings.json`) and the geometry the original page held after loading it
//! (`reference-paths.json`), captured by `tools/golden/import.js`. Every case runs the same
//! file through `beltcam_import::import_auto` and compares geometry, not text:
//!
//! - `dxf-*` cases compare with `GordixDXF.parse` (dxf-curves.js) point by point (1e-6 mm),
//!   with the same closed flags and layers.
//! - SVG and page cases compare shapes after mapping the original's frame (rescaled to Total
//!   Width, centred, Y down, ...) onto ours with one uniform scale and offset; that scale is
//!   checked separately against the true size the file declares.
//! - `raster-*` cases compare draw.html's traced outlines with ours in pixels.
//!
//! Deliberate differences (PARITY.md) are asserted as beltcam's behaviour, not the original's.

use std::path::PathBuf;

use beltcam_core::{Drawing, Point, Units};
use beltcam_import::{DxfOptions, ImportOptions, import_auto};
use serde::Deserialize;

#[derive(Deserialize)]
struct RefFile {
    #[allow(dead_code)]
    source: String,
    #[allow(dead_code)]
    frame: String,
    image: Option<ImageSize>,
    paths: Vec<RefPath>,
}

#[derive(Deserialize)]
struct ImageSize {
    #[allow(dead_code)]
    width: f64,
    height: f64,
}

#[derive(Deserialize)]
struct RefPath {
    points: Vec<[f64; 2]>,
    closed: Option<bool>,
    layer: Option<String>,
}

#[derive(Deserialize)]
struct Settings {
    after_load: serde_json::Value,
}

struct Case {
    name: &'static str,
    settings: Settings,
    reference: RefFile,
    ours: Drawing,
}

fn golden_dir(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden").join(name)
}

fn load(name: &'static str, opts: &ImportOptions) -> Case {
    let dir = golden_dir(name);
    let read = |f: &str| std::fs::read(dir.join(f)).unwrap_or_else(|e| panic!("{name}/{f}: {e}"));
    let settings: Settings = serde_json::from_slice(&read("settings.json")).unwrap();
    let reference: RefFile = serde_json::from_slice(&read("reference-paths.json")).unwrap();
    let input = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .find(|n| n.starts_with("input."))
        .unwrap_or_else(|| panic!("{name}: no input file"));
    let ours = import_auto(&input, &read(&input), opts).unwrap_or_else(|e| panic!("{name}: {e}"));
    Case { name, settings, reference, ours }
}

fn after_load(c: &Case, key: &str) -> f64 {
    c.settings.after_load[key].as_str().and_then(|s| s.parse().ok()).unwrap_or(f64::NAN)
}

// ---------------------------------------------------------------- geometry helpers

fn pt(p: [f64; 2]) -> Point {
    Point::new(p[0], p[1])
}

/// The same clean-up the importer applies: merge exact duplicates, drop a repeated end point.
fn normalise(mut pts: Vec<Point>, closed: bool) -> Vec<Point> {
    pts.dedup_by(|b, a| a.distance(*b) < 1e-9);
    let closes = closed || (pts.len() > 2 && pts[0].distance(*pts.last().unwrap()) < 1e-6);
    if closes {
        while pts.len() > 1 && pts[0].distance(*pts.last().unwrap()) < 1e-6 {
            pts.pop();
        }
    }
    pts
}

fn seg_dist(p: Point, a: Point, b: Point) -> f64 {
    beltcam_core::geom::point_segment_distance(p, a, b)
}

/// Largest distance from any point of `from` to the polyline `to` (closed if `closed`).
fn directed(from: &[Point], to: &[Point], closed: bool) -> f64 {
    let n = to.len();
    let segs = if closed && n > 2 { n } else { n.saturating_sub(1) };
    from.iter()
        .map(|&p| {
            if n == 1 {
                return p.distance(to[0]);
            }
            (0..segs).map(|i| seg_dist(p, to[i], to[(i + 1) % n])).fold(f64::INFINITY, f64::min)
        })
        .fold(0.0, f64::max)
}

fn bounds(paths: impl Iterator<Item = Point>) -> (Point, Point) {
    paths.fold(
        (Point::new(f64::INFINITY, f64::INFINITY), Point::new(f64::NEG_INFINITY, f64::NEG_INFINITY)),
        |(lo, hi), p| (Point::new(lo.x.min(p.x), lo.y.min(p.y)), Point::new(hi.x.max(p.x), hi.y.max(p.y))),
    )
}

// ---------------------------------------------------------------- exact DXF comparison

struct Exact {
    mm_per_unit: f64,
    /// Reference paths that differ on purpose (checked separately by the test).
    skip: &'static [usize],
    /// Paths flattened with a different segment count on purpose (tolerance in final mm):
    /// compared by distance (0.01 mm) instead of point by point.
    loose: &'static [usize],
    /// Block content on layer "0" takes the INSERT's layer in beltcam.
    inherit_layers: bool,
}

/// Compares with GordixDXF.parse output path by path, in order. Returns the largest
/// point deviation in mm.
fn compare_exact(c: &Case, e: &Exact) -> f64 {
    let refs: Vec<(usize, Vec<Point>, &RefPath)> = c
        .reference
        .paths
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let pts = r.points.iter().map(|&p| pt(p) * e.mm_per_unit).collect();
            (i, normalise(pts, r.closed.unwrap_or(false)), r)
        })
        .filter(|(_, p, _)| p.len() >= 2)
        .collect();
    assert_eq!(c.ours.paths.len(), refs.len(), "{}: path count", c.name);
    let mut worst: f64 = 0.0;
    for ((i, rp, r), ours) in refs.iter().zip(&c.ours.paths) {
        if e.skip.contains(i) {
            continue;
        }
        let op = &ours.path.points;
        let ref_closed = r.closed.unwrap_or(false);
        let ends_meet = rp.len() < r.points.len() && !ref_closed;
        assert!(
            ours.path.closed == ref_closed || ends_meet,
            "{} path {i}: closed {} vs {}",
            c.name,
            ours.path.closed,
            ref_closed
        );
        let rl = r.layer.as_deref().unwrap_or("0");
        assert!(
            ours.layer == rl || (e.inherit_layers && rl == "0"),
            "{} path {i}: layer {:?} vs {rl:?}",
            c.name,
            ours.layer
        );
        if e.loose.contains(i) {
            let d = directed(rp, op, ours.path.closed).max(directed(op, rp, ours.path.closed));
            assert!(d < 0.011, "{} path {i}: {d} mm apart", c.name);
            continue;
        }
        assert_eq!(op.len(), rp.len(), "{} path {i}: point count", c.name);
        for (a, b) in op.iter().zip(rp) {
            worst = worst.max(a.distance(*b));
        }
    }
    assert!(worst < 1e-6, "{}: points differ by {worst} mm", c.name);
    eprintln!("{}: {} paths, max deviation {worst:.2e} mm", c.name, c.ours.paths.len());
    worst
}

// ---------------------------------------------------------------- shape comparison

struct Shape {
    /// The reference frame has Y pointing down.
    y_down: bool,
    /// Every reference point must lie this close (mm) to our path.
    ref_on_ours: f64,
    /// Every point of ours must lie this close (mm) to the reference path (looser: the
    /// original's sampling cuts corners or uses coarse segments).
    ours_on_ref: f64,
    /// Reference paths that differ on purpose.
    skip: &'static [usize],
}

struct Matched {
    /// Our size / the original's size (uniform).
    scale: f64,
    /// The original's overall width in its own frame.
    ref_width: f64,
    /// For each reference path, the index of our matching path.
    pairs: Vec<(usize, usize)>,
}

fn compare_shape(c: &Case, s: &Shape) -> Matched {
    let (rlo, rhi) = bounds(c.reference.paths.iter().flat_map(|p| p.points.iter().map(|&q| pt(q))));
    let ob = c.ours.bounds();
    let (rw, rh) = (rhi.x - rlo.x, rhi.y - rlo.y);
    let scale = if rw > 1e-9 { ob.width() / rw } else { ob.height() / rh };
    let rc = rlo.lerp(rhi, 0.5);
    let oc = ob.center();
    let map = |q: [f64; 2]| {
        let d = pt(q) - rc;
        let d = if s.y_down { Point::new(d.x, -d.y) } else { d };
        oc + d * scale
    };
    let mut used = vec![false; c.ours.paths.len()];
    let mut pairs = Vec::new();
    let (mut w1, mut w2): (f64, f64) = (0.0, 0.0);
    for (i, r) in c.reference.paths.iter().enumerate() {
        let rp: Vec<Point> = r.points.iter().map(|&q| map(q)).collect();
        let (lo, hi) = bounds(rp.iter().copied());
        let best = c
            .ours
            .paths
            .iter()
            .enumerate()
            .filter(|(j, _)| !used[*j])
            .map(|(j, p)| {
                let b = p.path.bounds();
                (j, (b.min - lo).length() + (b.max - hi).length())
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let Some((j, bdist)) = best else { panic!("{}: reference path {i} has no match", c.name) };
        used[j] = true;
        pairs.push((i, j));
        if s.skip.contains(&i) {
            continue;
        }
        assert!(bdist < 0.5, "{}: reference path {i} matched path {j} with bounds {bdist} mm apart", c.name);
        let op = &c.ours.paths[j].path;
        let d1 = directed(&rp, &op.points, op.closed);
        let d2 = directed(&op.points, &rp, false);
        assert!(d1 <= s.ref_on_ours, "{}: reference path {i} is {d1} mm from ours", c.name);
        assert!(d2 <= s.ours_on_ref, "{}: our path {j} is {d2} mm from reference path {i}", c.name);
        w1 = w1.max(d1);
        w2 = w2.max(d2);
    }
    eprintln!(
        "{}: {} paths, reference->ours {w1:.4} mm, ours->reference {w2:.4} mm, scale ours/original {scale:.4}",
        c.name,
        pairs.len()
    );
    Matched { scale, ref_width: rw, pairs }
}

fn assert_size(c: &Case, w: f64, h: f64) {
    let b = c.ours.bounds();
    assert!(
        (b.width() - w).abs() < 0.01 && (b.height() - h).abs() < 0.01,
        "{}: size {} x {}, expected {w} x {h}",
        c.name,
        b.width(),
        b.height()
    );
}

fn closed_flags(c: &Case) -> Vec<bool> {
    c.ours.paths.iter().map(|p| p.path.closed).collect()
}

fn has_diag(c: &Case, code: &str) -> bool {
    c.ours.diagnostics.with_code(code).next().is_some()
}

// ---------------------------------------------------------------- DXF reader cases

#[test]
fn dxf_curves() {
    let c = load("dxf-curves", &ImportOptions::default());
    compare_exact(&c, &Exact { mm_per_unit: 1.0, skip: &[], loose: &[], inherit_layers: false });
    assert_eq!(c.ours.source_units, Some(Units::Millimetre));
    assert!(c.ours.diagnostics.is_empty(), "{:?}", c.ours.diagnostics);
}

#[test]
fn dxf_shapes() {
    let c = load("dxf-shapes", &ImportOptions::default());
    compare_exact(&c, &Exact { mm_per_unit: 1.0, skip: &[], loose: &[], inherit_layers: false });
    assert_size(&c, 100.0, 50.0);
    // Open entities stay open (the Draw Converter closed them).
    assert_eq!(closed_flags(&c), [true, true, false, false, false, false, true, true, true]);
}

#[test]
fn dxf_shapes_inch() {
    // 0.01 in, GORDIX Studio's tolerance in drawing units, reproduces its segment counts.
    let opts = ImportOptions { dxf: DxfOptions { tolerance: 0.254, ..Default::default() }, ..Default::default() };
    let c = load("dxf-shapes-inch", &opts);
    // The SPLINE (path 5) is sampled every 0.5 mm of control polygon here, every 0.5 in there.
    compare_exact(&c, &Exact { mm_per_unit: 25.4, skip: &[], loose: &[5], inherit_layers: false });
    assert_eq!(c.ours.source_units, Some(Units::Inch));
    assert_size(&c, 100.0, 50.0);
    // At the default 0.01 mm the circle is much finer than the original's 0.254 mm chords.
    let fine = load("dxf-shapes-inch", &ImportOptions::default());
    assert!(fine.ours.paths[1].path.len() > 3 * c.ours.paths[1].path.len());
}

#[test]
fn dxf_entities() {
    let c = load("dxf-entities", &ImportOptions::default());
    compare_exact(&c, &Exact { mm_per_unit: 1.0, skip: &[], loose: &[], inherit_layers: false });
}

#[test]
fn dxf_bulge_holes() {
    let c = load("dxf-bulge-holes", &ImportOptions::default());
    compare_exact(&c, &Exact { mm_per_unit: 1.0, skip: &[], loose: &[], inherit_layers: false });
    assert_eq!(c.ours.layers(), ["Outline", "Holes"]);
}

#[test]
fn dxf_blocks() {
    let c = load("dxf-blocks", &ImportOptions::default());
    // 25: ELLIPSE with extrusion (0,0,-1), whose minor axis beltcam flips.
    // 3, 8: circles of a block inserted at scale 0.5, flattened to 0.01 mm of the result
    // rather than 0.01 block units.
    compare_exact(&c, &Exact { mm_per_unit: 1.0, skip: &[25], loose: &[3, 8], inherit_layers: true });
    let p = &c.ours.paths;
    // Layer "0" inside blocks takes the INSERT's layer; BYLAYER colours follow it.
    assert_eq!(p[0].layer, "Cut");
    assert_eq!(p[0].color, Some(0xFF0000));
    assert_eq!(p[3].layer, "Engrave", "an explicit layer inside a block is kept");
    assert_eq!(p[2].color, Some(0xFF0000), "BYBLOCK takes the INSERT's colour");
    assert!(p[10..22].iter().all(|q| q.layer == "Engrave"));
    assert_eq!(p[10].color, Some(0x0000FF), "layer Engrave is off (-5) but its colour is 5");
    assert_eq!(p[22].color, Some(0x00FF00));
    assert_eq!(p[30].color, Some(0xFF8000));
    // Mirrored partial ellipse: centre (130,40), a = 10, b = 4, t 0.5..2.5 with the minor
    // axis along -Y, so it bulges downwards.
    let e = &p[25].path;
    let t0 = 0.5f64;
    assert!(e.points[0].approx_eq(Point::new(130.0 + 10.0 * t0.cos(), 40.0 - 4.0 * t0.sin()), 1e-9));
    assert!(e.points.iter().all(|q| q.y <= 40.0 + 1e-9));
    assert!(!e.closed);
    assert!(has_diag(&c, "import.dxf.unsupported_entity"));
    let unsupported: Vec<String> = c
        .ours
        .diagnostics
        .with_code("import.dxf.unsupported_entity")
        .flat_map(|d| d.args.iter().filter(|(k, _)| k == "entity").map(|(_, v)| v.clone()))
        .collect();
    assert_eq!(unsupported, ["POLYLINE (mesh)", "TEXT"]);
}

#[test]
fn dxf_unitless() {
    let c = load("dxf-unitless", &ImportOptions::default());
    compare_exact(&c, &Exact { mm_per_unit: 1.0, skip: &[], loose: &[], inherit_layers: false });
    assert_eq!(c.ours.source_units, None);
    assert!(has_diag(&c, "import.dxf.units_assumed"));
}

// ---------------------------------------------------------------- how the pages size DXF

#[test]
fn cnc_pocket_dxf_true_size() {
    let c = load("cnc-pocket-dxf", &ImportOptions::default());
    let m = compare_shape(&c, &Shape { y_down: false, ref_on_ours: 1e-6, ours_on_ref: 1e-6, skip: &[] });
    // CNC.html stretched the 40 x 30 mm pocket to its default Total Width of 100 mm.
    assert!((m.ref_width - 100.0).abs() < 1e-9);
    assert_size(&c, 40.0, 30.0);
    assert!((m.scale - 0.4).abs() < 1e-9);
}

#[test]
fn draw_shapes_inch_dxf_honours_insunits() {
    let c = load("draw-shapes-inch-dxf", &ImportOptions::default());
    // draw.html's chords are 0.01 in (0.254 mm) high.
    compare_shape(&c, &Shape { y_down: true, ref_on_ours: 0.01, ours_on_ref: 0.26, skip: &[] });
    // draw.html missed $INSUNITS and showed 3.9 mm.
    assert_eq!(after_load(&c, "#target-width"), 3.9);
    assert_size(&c, 100.0, 50.0);
}

// ---------------------------------------------------------------- SVG cases

/// CNC.html sampled curves every 0.05 units and simplified at 0.01 (Smoothness 0.01);
/// circles and ellipses are 64-gons.
const CNC_SHAPE: Shape = Shape { y_down: false, ref_on_ours: 0.02, ours_on_ref: 0.02, skip: &[] };

#[test]
fn cnc_shapes_svg() {
    let c = load("cnc-shapes-svg", &ImportOptions::default());
    let m = compare_shape(&c, &CNC_SHAPE);
    assert!((m.scale - 1.0).abs() < 1e-4);
    assert_eq!(c.ours.paths.len(), 13);
    // line, polyline, the cubic and the quadratic path stay open (CNC.html closed them all).
    assert_eq!(closed_flags(&c), [true, true, true, false, false, true, true, false, false, true, true, true, true]);
    let layers: Vec<&str> = c.ours.paths.iter().map(|p| p.layer.as_str()).collect();
    assert_eq!(layers, [["cut"; 6].as_slice(), &["Engrave"; 6], &[""]].concat());
}

#[test]
fn cnc_margin_svg_keeps_true_size() {
    let c = load("cnc-margin-svg", &ImportOptions::default());
    let m = compare_shape(&c, &CNC_SHAPE);
    // CNC.html set Total Width to the page width (100 mm) and stretched the 30 mm square to it.
    assert_eq!(after_load(&c, "#target-width"), 100.0);
    assert!((m.ref_width - 100.0).abs() < 1e-9);
    assert_size(&c, 30.0, 30.0);
    let b = c.ours.bounds();
    assert!(b.min.approx_eq(Point::new(35.0, 35.0), 1e-3), "position on the page is kept");
}

fn cnc_units(name: &'static str, width: f64, units: Option<Units>, original_width: f64) {
    let c = load(name, &ImportOptions::default());
    compare_shape(&c, &CNC_SHAPE);
    assert_size(&c, width, width / 2.0);
    assert_eq!(c.ours.source_units, units, "{name}");
    assert_eq!(after_load(&c, "#target-width"), original_width, "{name}");
}

#[test]
fn cnc_units_mm() {
    cnc_units("cnc-units-mm", 100.0, Some(Units::Millimetre), 100.0);
}

#[test]
fn cnc_units_in() {
    cnc_units("cnc-units-in", 50.8, Some(Units::Inch), 50.8);
}

#[test]
fn cnc_units_none_is_px_at_96_dpi() {
    cnc_units("cnc-units-none", 50.8, Some(Units::Pixel), 50.8);
}

#[test]
fn cnc_units_percent_uses_viewbox() {
    cnc_units("cnc-units-percent", 50.8, None, 50.8);
    let c = load("cnc-units-percent", &ImportOptions::default());
    assert!(has_diag(&c, "import.svg.percent_size"));
}

#[test]
fn cnc_units_viewbox_only() {
    cnc_units("cnc-units-viewbox", 25.4, None, 25.4);
    assert!(has_diag(&load("cnc-units-viewbox", &ImportOptions::default()), "import.svg.no_size"));
}

#[test]
fn cnc_units_pt() {
    // CNC.html treated pt as px (144 × 25.4/96 = 38.1 mm); 144 pt is 2 in.
    cnc_units("cnc-units-pt", 50.8, Some(Units::Point), 38.1);
}

/// draw.html sampled every 0.2–1 user units along the path, so its corners are cut.
const DRAW_SHAPE: Shape = Shape { y_down: true, ref_on_ours: 0.02, ours_on_ref: 0.2, skip: &[] };

#[test]
fn draw_shapes_svg() {
    let c = load("draw-shapes-svg", &ImportOptions::default());
    let m = compare_shape(&c, &DRAW_SHAPE);
    assert_eq!(m.pairs.len(), 10);
    assert_eq!(c.ours.paths.len(), 10, "the <defs> template is not imported, its <use> is");
    assert_size(&c, 100.0, 60.0);
    // <line> and <polyline> stay open (draw.html closed them, burning the line twice).
    assert_eq!(closed_flags(&c), [true, true, true, false, false, true, true, true, true, true]);
}

#[test]
fn draw_small_on_page_keeps_true_size() {
    let c = load("draw-small-on-page", &ImportOptions::default());
    compare_shape(&c, &DRAW_SHAPE);
    // draw.html stretched the 30 x 20 mm rectangle to the 100 mm page width.
    assert_eq!(c.settings.after_load["#coord-range"].as_str().unwrap().lines().next(), Some("Size: 100.0 x 66.7 mm"));
    assert_size(&c, 30.0, 20.0);
}

#[test]
fn draw_viewbox_only() {
    let c = load("draw-viewbox-only", &ImportOptions::default());
    compare_shape(&c, &DRAW_SHAPE);
    // draw.html showed 100.0 (it uses 0.264583 mm/px); 378 px is 100.0125 mm at 96 dpi.
    assert_eq!(after_load(&c, "#target-width"), 100.0);
    assert_size(&c, 100.0125, 50.00625);
}

#[test]
fn draw_features_svg() {
    let c = load("draw-features-svg", &ImportOptions { ..Default::default() });
    // Reference path 0 is the rect with rx="4" ry="2", which draw.html drew with sharp corners.
    let m = compare_shape(&c, &Shape { skip: &[0], ..DRAW_SHAPE });
    assert_eq!(c.ours.paths.len(), 12);
    let (_, j) = m.pairs[0];
    let rr = &c.ours.paths[j].path;
    // 30 x 20 with elliptical corners 4 x 2: area 600 - (4 - π)·8.
    assert!((rr.area() - (600.0 - (4.0 - std::f64::consts::PI) * 8.0)).abs() < 0.2, "area {}", rr.area());
    let b = rr.bounds();
    assert!(b.min.approx_eq(Point::new(5.0, 55.0), 1e-3) && b.max.approx_eq(Point::new(35.0, 75.0), 1e-3), "{b:?}");
    let layers: Vec<&str> = c.ours.paths.iter().map(|p| p.layer.as_str()).collect();
    assert_eq!(
        layers,
        ["Cut", "Cut", "Engrave", "Engrave", "Engrave", "Engrave", "marks", "marks", "marks", "marks", "", ""]
    );
    assert_eq!(c.ours.paths[0].color, Some(0xFF0000));
    assert_eq!(c.ours.paths[1].color, Some(0x0000FF));
    let closed = closed_flags(&c);
    assert_eq!(closed, [true, true, true, false, false, false, true, false, true, false, true, false]);
    // draw.html's getCTM() frame is CSS px (the 120 mm page is 453.5 px wide).
    assert!((m.scale - 25.4 / 96.0).abs() < 1e-4);
    assert_size(&c, 106.0, 67.5);
}

#[test]
fn vc_shapes_svg() {
    let c = load("vc-shapes-svg", &ImportOptions::default());
    // vc.html sampled paths every 0.05 user units after Smoothness 0.01, circles as 64-gons.
    compare_shape(&c, &Shape { y_down: false, ref_on_ours: 0.02, ours_on_ref: 0.02, skip: &[] });
    assert_eq!(c.ours.source_units, Some(Units::Pixel));
}

#[test]
fn vc_mm_svg_keeps_true_size() {
    let c = load("vc-mm-svg", &ImportOptions::default());
    let m = compare_shape(&c, &CNC_SHAPE);
    // vc.html divided by the content's bounding box but applied the viewBox scale too:
    // the 80 mm rectangle came out 377.94 mm wide.
    assert_eq!(after_load(&c, "#target-width"), 377.94);
    assert!((m.ref_width - 377.94).abs() < 0.01);
    assert_size(&c, 80.0, 30.0);
}

// ---------------------------------------------------------------- raster cases

/// Compares draw.html's traced outlines (canvas px, Y down) with ours mapped back to px.
fn compare_raster(name: &'static str) -> Case {
    let c = load(name, &ImportOptions::default());
    let h = c.reference.image.as_ref().unwrap().height;
    let mm_per_px = 100.0 / c.reference.image.as_ref().unwrap().width;
    assert_eq!(c.ours.paths.len(), c.reference.paths.len(), "{name}: outline count");
    let ours: Vec<Vec<Point>> = c
        .ours
        .paths
        .iter()
        .map(|p| p.path.points.iter().map(|q| Point::new(q.x / mm_per_px, h - q.y / mm_per_px)).collect())
        .collect();
    let mut worst: f64 = 0.0;
    for (i, r) in c.reference.paths.iter().enumerate() {
        assert_ne!(r.closed, Some(false));
        let rp: Vec<Point> = r.points.iter().map(|&q| pt(q)).collect();
        let (lo, hi) = bounds(rp.iter().copied());
        let o = ours
            .iter()
            .min_by(|a, b| {
                let d = |p: &Vec<Point>| {
                    let (l, u) = bounds(p.iter().copied());
                    (l - lo).length() + (u - hi).length()
                };
                d(a).total_cmp(&d(b))
            })
            .unwrap();
        assert_eq!(o.len(), rp.len(), "{name} outline {i}: point count");
        for p in &rp {
            let d = o.iter().map(|q| q.distance(*p)).fold(f64::INFINITY, f64::min);
            worst = worst.max(d);
        }
    }
    assert!(worst < 2e-3, "{name}: outlines differ by {worst} px");
    eprintln!("{name}: {} outlines, max deviation {worst:.1e} px", c.ours.paths.len());
    c
}

#[test]
fn raster_square() {
    let c = compare_raster("raster-square");
    assert!(c.ours.paths[0].path.is_ccw());
}

#[test]
fn raster_square_transparent() {
    compare_raster("raster-square-transparent");
}

#[test]
fn raster_ring_outer_ccw_hole_cw() {
    let c = compare_raster("raster-ring");
    let mut by_area: Vec<_> = c.ours.paths.iter().map(|p| &p.path).collect();
    by_area.sort_by(|a, b| b.area().total_cmp(&a.area()));
    assert!(by_area[0].is_ccw() && !by_area[1].is_ccw());
}

#[test]
fn raster_circle() {
    compare_raster("raster-circle");
}

#[test]
fn raster_speck_is_noise() {
    compare_raster("raster-speck");
}
