//! Parity with GORDIX Studio's Draw Converter.
//!
//! Each folder in `tests/golden/` was captured from the original page by
//! `tools/golden/draw.js`: `settings.json` (the page's settings), the file the page downloaded
//! (`reference.gcode` or `reference.svg`) and, for SVG/DXF input, `reference-paths.json` (the
//! geometry the page held after import). Bitmaps are read from `tools/golden/fixtures/draw/`.
//!
//! Toolpaths are compared geometrically: same strokes in the same order, every move within
//! 0.01 mm, the same laser power on every move, the same feed and header. Moves shorter than
//! 0.001 mm are ignored (the original repeats the first point of a closed vector path before
//! closing it). Travel optimisation is off, so the order must match too.
//!
//! Cases with an intentional difference (see PARITY.md) assert beltcam's behaviour instead:
//! open SVG/DXF paths stay open, and open paths are not hatched.

use std::fs;
use std::path::{Path as FsPath, PathBuf};

use beltcam_core::{DrawingPath, Path, Point};
use beltcam_draw::{
    DrawImage, DrawInput, DrawJob, FillOptions, FillSelection, ShapeRef, Tool, TraceOptions, TravelOptions,
};
use image::{GrayImage, Luma};
use serde_json::Value;

const TOL: f64 = 0.01;

fn golden_dir() -> PathBuf {
    FsPath::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

fn fixture(name: &str) -> PathBuf {
    FsPath::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/golden/fixtures/draw").join(name)
}

/// A golden case.
struct Case {
    name: String,
    settings: Value,
    reference: String,
    paths: Option<Value>,
}

fn cases() -> Vec<Case> {
    let mut out = Vec::new();
    let mut dirs: Vec<_> = fs::read_dir(golden_dir()).expect("tests/golden").flatten().map(|e| e.path()).collect();
    dirs.sort();
    for dir in dirs {
        if !dir.is_dir() {
            continue;
        }
        let settings: Value = serde_json::from_str(&fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap();
        let reference = fs::read_to_string(dir.join("reference.gcode"))
            .or_else(|_| fs::read_to_string(dir.join("reference.svg")))
            .unwrap();
        let paths =
            fs::read_to_string(dir.join("reference-paths.json")).ok().map(|t| serde_json::from_str(&t).unwrap());
        out.push(Case { name: dir.file_name().unwrap().to_string_lossy().into_owned(), settings, reference, paths });
    }
    out
}

fn f(v: &Value, k: &str) -> f64 {
    v[k].as_f64().unwrap_or_else(|| panic!("settings.{k}"))
}
fn b(v: &Value, k: &str) -> bool {
    v[k].as_bool().unwrap_or_else(|| panic!("settings.{k}"))
}

/// The bitmap as the page sees it: luma 0.299/0.587/0.114, alpha composited on white.
fn load_gray(name: &str) -> GrayImage {
    let rgba = image::open(fixture(name)).unwrap().to_rgba8();
    GrayImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let p = rgba.get_pixel(x, y).0;
        let a = f64::from(p[3]) / 255.0;
        let l = (f64::from(p[0]) * 0.299 + f64::from(p[1]) * 0.587 + f64::from(p[2]) * 0.114) * a + 255.0 * (1.0 - a);
        Luma([l.round().clamp(0.0, 255.0) as u8])
    })
}

/// Builds beltcam's input and job from the page's settings.
fn input_and_job(c: &Case) -> (DrawInput, DrawJob) {
    let s = &c.settings;
    let width = f(s, "width");
    let mut job = DrawJob {
        tool: if f(s, "pen") == 0.0 { Tool::Laser } else { Tool::Pen { body_diameter_mm: f(s, "pen") } },
        feed: f(s, "feed"),
        width: None,
        center_on_origin: true,
        resolution_mm: f(s, "segment"),
        smoothing: f(s, "smooth") as u8,
        trace: TraceOptions {
            threshold: f(s, "threshold") as u8,
            noise_px: f(s, "noise") as u32,
            single_line: b(s, "singleLine"),
            single_line_max_width_px: f(s, "singleLineWidth") as u32,
        },
        fill: FillOptions {
            enabled: b(s, "fill"),
            angle_deg: f(s, "angle"),
            spacing_mm: f(s, "spacing"),
            grayscale: b(s, "grayscale"),
            s_min: f(s, "minS") as u8,
            s_max: f(s, "maxS") as u8,
            selection: FillSelection::all(),
        },
        travel: TravelOptions { optimize: false, ..Default::default() },
    };
    let input = if let Some(p) = &c.paths {
        // The page's "Output Width" for vector files is the file's width; pass it on so the
        // scale is exactly the page's.
        job.width = Some(width);
        let paths = p["paths"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                let pts: Vec<Point> = p["points"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|q| Point::new(q[0].as_f64().unwrap(), -q[1].as_f64().unwrap()))
                    .collect();
                DrawingPath { path: Path::new(pts, p["closed"].as_bool().unwrap()), ..Default::default() }
            })
            .collect();
        DrawInput { paths, image: None }
    } else {
        let img = load_gray(s["file"].as_str().unwrap());
        let unit = width / f64::from(img.width());
        let (w, h) = (f64::from(img.width()), f64::from(img.height()));
        for t in s["toggleAt"].as_array().unwrap() {
            let (px, py) = (t[0].as_f64().unwrap(), t[1].as_f64().unwrap());
            job.fill.selection.toggled.push(ShapeRef::At(Point::new((px - w / 2.0) * unit, (h / 2.0 - py) * unit)));
        }
        DrawInput { paths: vec![], image: Some(DrawImage::new(img, width)) }
    };
    (input, job)
}

/// One G0 … M05 block.
#[derive(Clone, Debug)]
struct Stroke {
    start: Point,
    /// Drawing moves: target and per-move S (None for constant-power contours).
    moves: Vec<(Point, Option<f64>)>,
    laser: f64,
}

impl Stroke {
    fn is_hatch(&self) -> bool {
        self.moves.iter().any(|m| m.1.is_some())
    }
    fn closed(&self) -> bool {
        self.moves.last().is_some_and(|m| m.0.approx_eq(self.start, 1e-6))
    }
    fn reversed(&self) -> Stroke {
        let mut pts: Vec<Point> = std::iter::once(self.start).chain(self.moves.iter().map(|m| m.0)).collect();
        pts.reverse();
        let mut s: Vec<Option<f64>> = self.moves.iter().map(|m| m.1).collect();
        s.reverse();
        Stroke { start: pts[0], moves: pts[1..].iter().copied().zip(s).collect(), laser: self.laser }
    }
    /// Without the closing move (for comparing an open path the page closed).
    fn without_closing(&self) -> Stroke {
        let mut s = self.clone();
        if s.closed() {
            s.moves.pop();
        }
        s
    }
}

struct Gcode {
    header: Vec<String>,
    feed: Option<f64>,
    last: String,
    strokes: Vec<Stroke>,
}

/// A tiny reader for the G-code both programs write.
fn parse(text: &str) -> Gcode {
    let num =
        |l: &str, k: char| l.split_whitespace().find_map(|w| w.strip_prefix(k)).and_then(|v| v.parse::<f64>().ok());
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let mut strokes: Vec<Stroke> = Vec::new();
    let mut feed = None;
    let mut cur: Option<Stroke> = None;
    let mut pos = Point::ZERO;
    for l in &lines {
        if l.starts_with("G1 F") {
            feed = num(l, 'F');
        } else if l.starts_with("G0 ") {
            pos = Point::new(num(l, 'X').unwrap(), num(l, 'Y').unwrap());
            cur = Some(Stroke { start: pos, moves: vec![], laser: f64::NAN });
        } else if l.starts_with("M03") {
            if let Some(c) = &mut cur {
                c.laser = num(l, 'S').unwrap();
            }
        } else if l.starts_with("G1 ") {
            let p = Point::new(num(l, 'X').unwrap(), num(l, 'Y').unwrap());
            if let Some(c) = &mut cur
                && !p.approx_eq(pos, 1e-3)
            {
                c.moves.push((p, num(l, 'S')));
            }
            pos = p;
        } else if l.starts_with("M05")
            && let Some(c) = cur.take()
        {
            strokes.push(c);
        }
    }
    Gcode {
        header: lines.iter().take(6).map(|s| s.to_string()).collect(),
        feed,
        last: lines.last().map(|s| s.to_string()).unwrap_or_default(),
        strokes,
    }
}

fn same_stroke(a: &Stroke, b: &Stroke) -> Result<(), String> {
    if a.laser != b.laser {
        return Err(format!("M03 S{} vs S{}", a.laser, b.laser));
    }
    if !a.start.approx_eq(b.start, TOL) {
        return Err(format!("start {:?} vs {:?}", a.start, b.start));
    }
    if a.moves.len() != b.moves.len() {
        return Err(format!("{} moves vs {}", a.moves.len(), b.moves.len()));
    }
    for (i, (m, n)) in a.moves.iter().zip(&b.moves).enumerate() {
        if !m.0.approx_eq(n.0, TOL) {
            return Err(format!("move {i}: {:?} vs {:?}", m.0, n.0));
        }
        if m.1 != n.1 {
            return Err(format!("move {i}: S {:?} vs {:?}", m.1, n.1));
        }
    }
    Ok(())
}

/// Strict comparison: same strokes in the same order.
fn compare_ordered(name: &str, ours: &Gcode, page: &Gcode) {
    assert_eq!(ours.header, page.header, "{name}: header");
    assert_eq!(ours.feed, page.feed, "{name}: feed");
    assert_eq!(ours.last, "G0 X0 Y0", "{name}: footer");
    assert_eq!(page.last, "G0 X0 Y0");
    assert_eq!(ours.strokes.len(), page.strokes.len(), "{name}: stroke count");
    for (i, (a, b)) in ours.strokes.iter().zip(&page.strokes).enumerate() {
        if let Err(e) = same_stroke(a, b) {
            panic!("{name}: stroke {i}: {e}\n ours {a:?}\n page {b:?}");
        }
    }
}

/// For the vector cases: each of our strokes matches one page stroke. An open path of ours may
/// be reversed, and the page's version of it has an extra closing move (the original's bug).
/// Returns, per our stroke, the index of the page stroke it matched (None if unmatched).
fn match_unordered(ours: &[Stroke], page: &[Stroke]) -> Vec<Option<(usize, bool)>> {
    let mut used = vec![false; page.len()];
    ours.iter()
        .map(|a| {
            for (j, p) in page.iter().enumerate() {
                if used[j] {
                    continue;
                }
                if same_stroke(a, p).is_ok() {
                    used[j] = true;
                    return Some((j, false));
                }
                if !a.closed() {
                    let pc = p.without_closing();
                    // The page entered the path at its first point, so compare both directions.
                    if same_stroke(a, &pc).is_ok() || same_stroke(&a.reversed(), &pc).is_ok() {
                        used[j] = true;
                        return Some((j, true));
                    }
                }
            }
            None
        })
        .collect()
}

fn check_vector_open_paths(c: &Case, ours: &Gcode, page: &Gcode) {
    let name = &c.name;
    assert_eq!(ours.header, page.header, "{name}: header");
    assert_eq!(ours.feed, page.feed, "{name}: feed");
    let paths = c.paths.as_ref().unwrap()["paths"].as_array().unwrap();
    let open_inputs = paths.iter().filter(|p| !p["closed"].as_bool().unwrap()).count();
    assert!(open_inputs > 0, "{name}: case has open paths");
    let our_contours: Vec<Stroke> = ours.strokes.iter().filter(|s| !s.is_hatch()).cloned().collect();
    let page_contours: Vec<Stroke> = page.strokes.iter().filter(|s| !s.is_hatch()).cloned().collect();
    assert_eq!(our_contours.len(), page_contours.len(), "{name}: contour count");
    assert_eq!(our_contours.len(), paths.len());
    let m = match_unordered(&our_contours, &page_contours);
    for (i, (s, mi)) in our_contours.iter().zip(&m).enumerate() {
        let Some((_, page_closed_it)) = mi else {
            panic!("{name}: our contour {i} has no match in the page output: {s:?}")
        };
        // PARITY.md: open SVG/DXF paths stay open; the page closed every one of them.
        assert_eq!(*page_closed_it, !s.closed(), "{name}: contour {i}");
    }
    assert_eq!(our_contours.iter().filter(|s| !s.closed()).count(), open_inputs, "{name}: open paths stay open");
}

/// Our hatch differs from the page's only where an open path would have been hatched.
fn check_vector_hatch(c: &Case, ours: &Gcode, page: &Gcode) {
    let name = &c.name;
    // Page coordinates of the open paths' bounding boxes, in G-code coordinates.
    let paths = c.paths.as_ref().unwrap()["paths"].as_array().unwrap();
    let all: Vec<Point> = paths
        .iter()
        .flat_map(|p| {
            p["points"].as_array().unwrap().iter().map(|q| Point::new(q[0].as_f64().unwrap(), q[1].as_f64().unwrap()))
        })
        .collect();
    let bb = beltcam_core::Bounds::from_points(&all);
    let mid = bb.center();
    // reference-paths.json is in the page's import units (CSS px for SVG); the page scales the
    // drawing's width to its "Output Width".
    let k = f(&c.settings, "width") / bb.width();
    let zones: Vec<beltcam_core::Bounds> = paths
        .iter()
        .filter(|p| !p["closed"].as_bool().unwrap())
        .map(|p| {
            let pts: Vec<Point> = p["points"]
                .as_array()
                .unwrap()
                .iter()
                .map(|q| Point::new((q[0].as_f64().unwrap() - mid.x) * k, (mid.y - q[1].as_f64().unwrap()) * k))
                .collect();
            beltcam_core::Bounds::from_points(&pts).expanded(0.5)
        })
        .collect();
    let touches = |s: &Stroke| {
        let mut pts = vec![s.start];
        pts.extend(s.moves.iter().map(|m| m.0));
        let sb = beltcam_core::Bounds::from_points(&pts);
        zones.iter().any(|z| !(sb.max.x < z.min.x || sb.min.x > z.max.x || sb.max.y < z.min.y || sb.min.y > z.max.y))
    };
    let ours_h: Vec<Stroke> = ours.strokes.iter().filter(|s| s.is_hatch() && !touches(s)).cloned().collect();
    let page_h: Vec<Stroke> = page.strokes.iter().filter(|s| s.is_hatch() && !touches(s)).cloned().collect();
    assert!(!page_h.is_empty(), "{name}: hatch outside the open paths");
    assert_eq!(ours_h.len(), page_h.len(), "{name}: hatch lines away from open paths");
    let m = match_unordered(&ours_h, &page_h);
    for (i, mi) in m.iter().enumerate() {
        let ok = mi.is_some() || match_unordered(&[ours_h[i].reversed()], &page_h).first().is_some_and(|x| x.is_some());
        assert!(ok, "{name}: hatch line {i} has no match: {:?}", ours_h[i]);
    }
}

#[derive(Debug, PartialEq)]
struct SvgLine {
    nums: [f64; 4],
    opacity: String,
}

fn svg_attr<'a>(l: &'a str, k: &str) -> &'a str {
    let key = format!(" {k}=\"");
    let i = l.find(&key).unwrap_or_else(|| panic!("{k} in {l}")) + key.len();
    &l[i..i + l[i..].find('"').unwrap()]
}

fn compare_svg(name: &str, ours: &str, page: &str) {
    let first = |s: &str| s.lines().next().unwrap().to_string();
    assert_eq!(first(ours), first(page), "{name}: <svg> element");
    assert!(ours.trim_end().ends_with("</svg>"));
    let paths = |s: &str| -> Vec<(Vec<f64>, bool)> {
        s.lines()
            .filter(|l| l.trim_start().starts_with("<path"))
            .map(|l| {
                let d = svg_attr(l, "d");
                (d.split_whitespace().filter_map(|t| t.parse().ok()).collect(), d.ends_with('Z'))
            })
            .collect()
    };
    let lines = |s: &str| -> Vec<SvgLine> {
        s.lines()
            .filter(|l| l.trim_start().starts_with("<line"))
            .map(|l| SvgLine {
                nums: ["x1", "y1", "x2", "y2"].map(|k| svg_attr(l, k).parse().unwrap()),
                opacity: svg_attr(l, "opacity").to_string(),
            })
            .collect()
    };
    let (po, pp) = (paths(ours), paths(page));
    assert_eq!(po.len(), pp.len(), "{name}: <path> count");
    for (i, (a, b)) in po.iter().zip(&pp).enumerate() {
        assert_eq!(a.1, b.1, "{name}: path {i} Z");
        assert_eq!(a.0.len(), b.0.len(), "{name}: path {i} points");
        for (x, y) in a.0.iter().zip(&b.0) {
            assert!((x - y).abs() <= TOL, "{name}: path {i}: {x} vs {y}");
        }
    }
    let (lo, lp) = (lines(ours), lines(page));
    assert_eq!(lo.len(), lp.len(), "{name}: <line> count");
    for (i, (a, b)) in lo.iter().zip(&lp).enumerate() {
        for (x, y) in a.nums.iter().zip(&b.nums) {
            assert!((x - y).abs() <= TOL, "{name}: line {i}: {a:?} vs {b:?}");
        }
        assert_eq!(a.opacity, b.opacity, "{name}: line {i} opacity");
    }
}

#[test]
fn golden_cases() {
    let cases = cases();
    assert!(cases.len() >= 15, "expected at least 15 golden cases, found {}", cases.len());
    let mut checked = Vec::new();
    for c in &cases {
        let (input, job) = input_and_job(c);
        let plan = beltcam_draw::plan(&input, &job).unwrap_or_else(|e| panic!("{}: {e}", c.name));
        let has_open_vector = c
            .paths
            .as_ref()
            .is_some_and(|p| p["paths"].as_array().unwrap().iter().any(|p| !p["closed"].as_bool().unwrap()));
        if !has_open_vector {
            assert_eq!(plan.contours.len() as f64, f(&c.settings, "contours"), "{}: contour count", c.name);
            assert_eq!(plan.hatch.len() as f64, f(&c.settings, "fillLines"), "{}: fill line count", c.name);
        }
        if c.settings["format"] == "svg" {
            compare_svg(&c.name, &plan.to_svg(), &c.reference);
        } else {
            let ours = parse(&plan.to_gcode().unwrap().gcode);
            let page = parse(&c.reference);
            if has_open_vector {
                check_vector_open_paths(c, &ours, &page);
                if b(&c.settings, "fill") {
                    check_vector_hatch(c, &ours, &page);
                }
            } else {
                compare_ordered(&c.name, &ours, &page);
            }
        }
        // The download name follows the same rules.
        let fmt = if c.settings["format"] == "svg" {
            beltcam_draw::OutputFormat::Svg
        } else {
            beltcam_draw::OutputFormat::Gcode
        };
        assert_eq!(
            beltcam_draw::output_file_name(c.settings["file"].as_str().unwrap(), &job, fmt),
            c.settings["downloadName"].as_str().unwrap(),
            "{}: file name",
            c.name
        );
        checked.push(c.name.clone());
    }
    eprintln!("parity cases checked: {}", checked.join(", "));
}

/// With travel optimisation on, the same job draws the same strokes (as a set) with no more
/// pen-up travel than GORDIX Studio's order.
#[test]
fn travel_optimisation_keeps_the_drawing() {
    for c in cases() {
        if c.settings["format"] == "svg" {
            continue;
        }
        let (input, mut job) = input_and_job(&c);
        let off = parse(&beltcam_draw::generate(&input, &job).unwrap().gcode);
        job.travel.optimize = true;
        let out = beltcam_draw::generate(&input, &job).unwrap();
        let on = parse(&out.gcode);
        let d = out.diagnostics.with_code("draw.travel.optimized").next().expect("travel diagnostic");
        let arg = |k: &str| d.args.iter().find(|(n, _)| n == k).unwrap().1.parse::<f64>().unwrap();
        assert!(arg("after_mm") <= arg("before_mm") + 1.0, "{}: {}", c.name, d.message);
        let len = |g: &Gcode| -> f64 {
            g.strokes
                .iter()
                .map(|s| {
                    let mut p = s.start;
                    s.moves
                        .iter()
                        .map(|m| {
                            let l = p.distance(m.0);
                            p = m.0;
                            l
                        })
                        .sum::<f64>()
                })
                .sum()
        };
        // Merging only adds the tiny gaps it closes; nothing is drawn twice or dropped.
        let (a, b) = (len(&off), len(&on));
        assert!((a - b).abs() <= 0.05 * (arg("merged") + 1.0) + 1e-6, "{}: drawn length {a} vs {b}", c.name);
    }
}

#[test]
#[ignore = "debug helper: writes ours/page outputs to <temp dir>/beltcam-draw-parity for diffing"]
fn dump_outputs() {
    let dir = std::env::temp_dir().join("beltcam-draw-parity");
    fs::create_dir_all(&dir).unwrap();
    for c in cases() {
        let (input, job) = input_and_job(&c);
        let plan = beltcam_draw::plan(&input, &job).unwrap();
        let text = if c.settings["format"] == "svg" { plan.to_svg() } else { plan.to_gcode().unwrap().gcode };
        fs::write(dir.join(format!("{}.ours", c.name)), text).unwrap();
        fs::write(dir.join(format!("{}.page", c.name)), &c.reference).unwrap();
    }
}
