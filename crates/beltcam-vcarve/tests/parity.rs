//! Parity with GORDIX Studio's vc.html, on the cases captured by `tools/golden/vcarve.js`.
//!
//! Each case in `tests/golden/<case>/` has the page's settings, the geometry it carved
//! (`reference-paths.json`) and the G-code it downloaded. We run the same input through this
//! crate and compare **parsed toolpaths**; tolerances and every intentional difference are
//! explained in `PARITY.md`.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path as FsPath, PathBuf};

use beltcam_core::{Path, Point};
use beltcam_vcarve::*;
use serde_json::Value;

// ---------- tolerances (see PARITY.md) ----------

/// Both programs round to 3 decimals.
const XY_EXACT: f64 = 0.0015;
/// Relief depth: our grey values are whole numbers (GrayImage), the page used the float
/// 0.299 R + 0.587 G + 0.114 B; half a grey level is 3 mm / 510 = 0.006 mm.
const RELIEF_Z: f64 = 0.01;
/// Medial axis: largest distance between our cut and the page's, in XY and in depth at the same
/// place (same triangulation, but chains may be joined, reversed and thinned by `cleanPath`
/// differently, so points along a stroke are not the same ones).
const MEDIAL_XY: f64 = 0.06;
const MEDIAL_Z: f64 = 0.06;
/// Deepest point and cut bounds.
const MEDIAL_ZMIN: f64 = 0.01;
const MEDIAL_BOUNDS: f64 = 0.06;

// ---------- a tiny G-code reader ----------

#[derive(Clone, Copy, Debug)]
struct Mv {
    g: u8,
    x: f64,
    y: f64,
    z: f64,
    /// XY changed on this line
    moved_xy: bool,
}

#[derive(Debug, Default)]
struct Gc {
    lines: Vec<String>,
    moves: Vec<Mv>,
    feeds: BTreeSet<String>,
    problems: Vec<String>,
}

fn parse_gcode(text: &str, safe_z: f64) -> Gc {
    let mut g = Gc { lines: text.lines().map(str::to_string).collect(), ..Default::default() };
    let (mut x, mut y, mut z) = (0.0, 0.0, f64::NAN);
    for (i, raw) in text.lines().enumerate() {
        let t = raw.trim();
        if t.is_empty() || t.starts_with(';') {
            continue;
        }
        let mut words: HashMap<char, f64> = HashMap::new();
        for w in t.split_whitespace() {
            let mut cs = w.chars();
            let Some(c) = cs.next() else { continue };
            match cs.as_str().parse::<f64>() {
                Ok(v) if v.is_finite() => {
                    words.insert(c, v);
                }
                _ => g.problems.push(format!("line {}: bad word {w}", i + 1)),
            }
            if c == 'F' {
                g.feeds.insert(cs.as_str().to_string());
            }
        }
        let Some(&code) = words.get(&'G') else { continue };
        if code != 0.0 && code != 1.0 {
            continue;
        }
        let nx = words.get(&'X').copied().unwrap_or(x);
        let ny = words.get(&'Y').copied().unwrap_or(y);
        let nz = words.get(&'Z').copied().unwrap_or(z);
        let moved_xy = nx != x || ny != y;
        if code == 0.0 && moved_xy && z.is_finite() && z < safe_z - 1e-9 {
            g.problems.push(format!("line {}: rapid XY move with the tool at Z{z}", i + 1));
        }
        g.moves.push(Mv { g: code as u8, x: nx, y: ny, z: nz, moved_xy });
        (x, y, z) = (nx, ny, nz);
    }
    g
}

impl Gc {
    /// Polylines of feed moves, split at every rapid. Each polyline starts at the position
    /// before its first G1.
    fn polylines(&self) -> Vec<Vec<[f64; 3]>> {
        let mut out: Vec<Vec<[f64; 3]>> = Vec::new();
        let mut cur: Vec<[f64; 3]> = Vec::new();
        let mut prev: Option<Mv> = None;
        for m in &self.moves {
            if m.g == 0 {
                if cur.len() >= 2 {
                    out.push(std::mem::take(&mut cur));
                }
                cur.clear();
            } else {
                if cur.is_empty()
                    && let Some(p) = prev
                {
                    cur.push([p.x, p.y, p.z]);
                }
                cur.push([m.x, m.y, m.z]);
            }
            prev = Some(*m);
        }
        if cur.len() >= 2 {
            out.push(cur);
        }
        out
    }

    /// End points of G1 moves below or at Z0 that move in XY.
    fn cut_points(&self) -> Vec<[f64; 3]> {
        self.moves.iter().filter(|m| m.g == 1 && m.moved_xy && m.z <= 1e-9).map(|m| [m.x, m.y, m.z]).collect()
    }

    /// The strokes the page wrote: each starts at a vertical G1 (the plunge) and takes every
    /// following G1 that moves in XY.
    fn strokes(&self) -> Vec<Vec<beltcam_core::Point3>> {
        let mut out: Vec<Vec<beltcam_core::Point3>> = Vec::new();
        for m in self.moves.iter().filter(|m| m.g == 1) {
            let p = beltcam_core::Point3::new(m.x, m.y, m.z);
            match out.last_mut() {
                Some(s) if m.moved_xy => s.push(p),
                _ => out.push(vec![p]),
            }
        }
        out
    }

    fn cut_bounds(&self) -> (f64, f64, f64, f64, f64) {
        let mut b = (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY, 0.0f64);
        for m in self.moves.iter().filter(|m| m.g == 1 && m.z < 0.0) {
            b = (b.0.min(m.x), b.1.max(m.x), b.2.min(m.y), b.3.max(m.y), b.4.min(m.z));
        }
        b
    }

    fn cut_length(&self) -> f64 {
        self.polylines()
            .iter()
            .flat_map(|p| p.windows(2).map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1])).collect::<Vec<_>>())
            .sum()
    }
}

// ---------- cases ----------

struct Case {
    name: String,
    dir: PathBuf,
    settings: Value,
    refpaths: Value,
    gcode: Option<String>,
}

fn golden_dir() -> PathBuf {
    FsPath::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden")
}

fn load_cases() -> Vec<Case> {
    let mut v: Vec<Case> = std::fs::read_dir(golden_dir())
        .expect("tests/golden exists")
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .map(|e| {
            let dir = e.path();
            let read = |n: &str| std::fs::read_to_string(dir.join(n)).ok();
            Case {
                name: e.file_name().to_string_lossy().to_string(),
                settings: serde_json::from_str(&read("settings.json").expect("settings.json")).expect("json"),
                refpaths: serde_json::from_str(&read("reference-paths.json").expect("reference-paths.json"))
                    .expect("json"),
                gcode: read("reference.gcode"),
                dir,
            }
        })
        .collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

fn num(v: &Value) -> f64 {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(f64::NAN)
}

/// The tool, depth and resolution the user typed (the page's `jobConfig` holds the depth after
/// its own clamp; we want to exercise ours).
fn tool_of(c: &Case) -> (Tool, f64) {
    let jc = &c.settings["page"]["jobConfig"];
    let kind = if jc["toolType"] == "ballnose" { ToolKind::BallNose } else { ToolKind::VBit };
    let tool = Tool { kind, diameter: num(&jc["d"]), angle_deg: num(&jc["vbitAngle"]) };
    let typed = &c.settings["set"]["fields"]["mill-depth"];
    let depth = if typed.is_null() { 3.0 } else { num(typed) };
    (tool, depth)
}

fn ref_paths(c: &Case) -> Vec<Path> {
    c.refpaths["paths"]
        .as_array()
        .expect("paths")
        .iter()
        .map(|p| {
            let pts: Vec<Point> = p.as_array().unwrap().iter().map(|q| Point::new(num(&q[0]), num(&q[1]))).collect();
            // The page stores every outline of 3+ points closed (first point repeated).
            Path::new(pts.clone(), pts.len() > 2)
        })
        .collect()
}

fn vcarve_job(c: &Case) -> VCarveJob {
    let jc = &c.settings["page"]["jobConfig"];
    let (tool, depth) = tool_of(c);
    VCarveJob {
        mode: if c.settings["mode"] == "line" { VCarveMode::Line } else { VCarveMode::MedialAxis },
        tool,
        depth,
        resolution: num(&jc["resolution"]),
        feed: num(&jc["f"]),
        region: if jc["carveLayer"] == "odd" { CarveRegion::Odd } else { CarveRegion::Even },
        smoothing: num(&c.settings["page"]["smoothness"]),
        ..VCarveJob::default()
    }
}

/// The image as the page saw it: grey = 0.299 R + 0.587 G + 0.114 B of the canvas pixels.
fn load_gray(c: &Case) -> image::GrayImage {
    let file = c.settings["file"].as_str().unwrap();
    let p = FsPath::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/golden/fixtures/vc").join(file);
    let bytes = std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    let rgba = image::load_from_memory(&bytes).expect("decodes").to_rgba8();
    image::GrayImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let px = rgba.get_pixel(x, y).0;
        let g = 0.299 * f64::from(px[0]) + 0.587 * f64::from(px[1]) + 0.114 * f64::from(px[2]);
        image::Luma([g.round().clamp(0.0, 255.0) as u8])
    })
}

fn relief_job(c: &Case) -> ReliefJob {
    let jc = &c.settings["page"]["jobConfig"];
    let (tool, depth) = tool_of(c);
    let r = &c.refpaths["relief"];
    ReliefJob {
        tool,
        depth,
        resolution: num(&jc["resolution"]),
        stepover: {
            let typed = &c.settings["set"]["fields"]["path-overlap"];
            if typed.is_null() { 1.8 } else { num(typed) }
        },
        angle_deg: num(&jc["pathAngle"]),
        mode: if jc["carveLayer"] == "odd" { ReliefMode::Relief } else { ReliefMode::Intaglio },
        width: num(&r["mmW"]),
        height: Some(num(&r["mmH"])),
        feed: num(&jc["f"]),
        ..ReliefJob::default()
    }
}

/// Seconds of a page `HH:MM:SS`.
fn hms_secs(s: &str) -> f64 {
    s.split(':').fold(0.0, |a, p| a * 60.0 + p.parse::<f64>().unwrap_or(0.0))
}

fn check_frame(name: &str, ours: &Gc, refg: &Gc) {
    assert!(ours.problems.is_empty(), "{name}: our G-code: {:?}", ours.problems);
    assert!(refg.problems.is_empty(), "{name}: reference G-code: {:?}", refg.problems);
    assert_eq!(ours.lines[..4], refg.lines[..4], "{name}: header");
    let (on, rn) = (ours.lines.len(), refg.lines.len());
    assert_eq!(ours.lines[on - 2..], refg.lines[rn - 2..], "{name}: footer");
    assert_eq!(ours.feeds, refg.feeds, "{name}: feeds");
}

// ---------- comparisons ----------

/// Line V-carve: the same moves in the same order.
fn compare_exact(name: &str, ours: &Gc, refg: &Gc) {
    assert_eq!(ours.moves.len(), refg.moves.len(), "{name}: move count");
    for (k, (a, b)) in ours.moves.iter().zip(&refg.moves).enumerate() {
        assert_eq!(a.g, b.g, "{name}: move {k} kind");
        assert!(
            (a.x - b.x).abs() <= XY_EXACT
                && (a.y - b.y).abs() <= XY_EXACT
                && ((a.z - b.z).abs() <= XY_EXACT || (a.z.is_nan() && b.z.is_nan())),
            "{name}: move {k}: ours {a:?} page {b:?}"
        );
    }
}

/// Segments of polylines in a uniform grid, for nearest-point queries in XY.
struct SegIndex {
    segs: Vec<([f64; 3], [f64; 3])>,
    cell: f64,
    map: HashMap<(i64, i64), Vec<usize>>,
}

impl SegIndex {
    fn new(polys: &[Vec<[f64; 3]>]) -> Self {
        let cell = 1.0;
        let mut ix = SegIndex { segs: Vec::new(), cell, map: HashMap::new() };
        for p in polys {
            for w in p.windows(2) {
                let (a, b) = (w[0], w[1]);
                if (b[0] - a[0]).hypot(b[1] - a[1]) < 1e-9 {
                    continue; // vertical plunge
                }
                let k = ix.segs.len();
                ix.segs.push((a, b));
                let (x0, x1) = ((a[0].min(b[0]) / cell).floor() as i64, (a[0].max(b[0]) / cell).floor() as i64);
                let (y0, y1) = ((a[1].min(b[1]) / cell).floor() as i64, (a[1].max(b[1]) / cell).floor() as i64);
                for cx in x0..=x1 {
                    for cy in y0..=y1 {
                        ix.map.entry((cx, cy)).or_default().push(k);
                    }
                }
            }
        }
        ix
    }

    /// Distance to the nearest segment, the depth there, and that segment.
    fn nearest(&self, x: f64, y: f64) -> (f64, f64, usize) {
        let (kx, ky) = ((x / self.cell).floor() as i64, (y / self.cell).floor() as i64);
        let mut best = (f64::INFINITY, 0.0, usize::MAX);
        for r in 0..200i64 {
            if (r - 1) as f64 * self.cell > best.0 {
                break;
            }
            for cx in kx - r..=kx + r {
                for cy in ky - r..=ky + r {
                    if (cx - kx).abs() != r && (cy - ky).abs() != r {
                        continue;
                    }
                    for &k in self.map.get(&(cx, cy)).map(Vec::as_slice).unwrap_or(&[]) {
                        let (a, b) = self.segs[k];
                        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                        let t = (((x - a[0]) * dx + (y - a[1]) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                        let d = (a[0] + t * dx - x).hypot(a[1] + t * dy - y);
                        if d < best.0 {
                            best = (d, a[2] + t * (b[2] - a[2]), k);
                        }
                    }
                }
            }
        }
        best
    }
}

/// Largest XY distance and depth difference from samples of `a` (every 0.05 mm) to `b`.
/// Segments with an end point for which `skip` is true are left out on both sides.
fn field_distance(a: &[Vec<[f64; 3]>], b: &[Vec<[f64; 3]>], skip: &dyn Fn(&[f64; 3]) -> bool) -> (f64, f64, [f64; 3]) {
    let ix = SegIndex::new(b);
    let (mut dxy, mut dz, mut at) = (0.0f64, 0.0f64, [0.0; 3]);
    let mut at_z = [0.0; 3];
    for p in a {
        for w in p.windows(2) {
            let (s, e) = (w[0], w[1]);
            let len = (e[0] - s[0]).hypot(e[1] - s[1]);
            if len < 1e-9 || skip(&s) || skip(&e) {
                continue;
            }
            let n = (len / 0.05).ceil() as usize;
            for k in 0..=n {
                let t = k as f64 / n as f64;
                let q = [s[0] + (e[0] - s[0]) * t, s[1] + (e[1] - s[1]) * t, s[2] + (e[2] - s[2]) * t];
                let (d, z, k) = ix.nearest(q[0], q[1]);
                if let Some(&(p0, p1)) = ix.segs.get(k)
                    && (skip(&p0) || skip(&p1))
                {
                    continue;
                }
                if d > dxy {
                    dxy = d;
                    at = q;
                }
                if (z - q[2]).abs() > dz {
                    dz = (z - q[2]).abs();
                    at_z = q;
                }
            }
        }
    }
    if std::env::var("PARITY_DEBUG").is_ok() {
        eprintln!("max dz {dz:.4} at {at_z:?}");
    }
    (dxy, dz, at)
}

fn compare_medial(name: &str, ours: &Gc, refg: &Gc) -> String {
    let (ob, rb) = (ours.cut_bounds(), refg.cut_bounds());
    assert!((ob.4 - rb.4).abs() <= MEDIAL_ZMIN, "{name}: deepest Z ours {} page {}", ob.4, rb.4);
    for (k, (a, b)) in [ob.0, ob.1, ob.2, ob.3].iter().zip([rb.0, rb.1, rb.2, rb.3]).enumerate() {
        assert!((a - b).abs() <= MEDIAL_BOUNDS, "{name}: cut bounds [{k}] ours {a} page {b}");
    }
    let (op, rp) = (ours.polylines(), refg.polylines());
    let (d1, z1, at1) = field_distance(&op, &rp, &|_| false);
    let (d2, z2, at2) = field_distance(&rp, &op, &|_| false);
    assert!(d1 <= MEDIAL_XY, "{name}: our cut is {d1:.4} mm from the page's at {at1:?}");
    assert!(d2 <= MEDIAL_XY, "{name}: the page's cut is {d2:.4} mm from ours at {at2:?}");
    assert!(z1.max(z2) <= MEDIAL_Z, "{name}: depth differs by {:.4} mm", z1.max(z2));
    let (ol, rl) = (ours.cut_length(), refg.cut_length());
    assert!((ol - rl).abs() <= 0.02 * rl + 0.1, "{name}: cut length ours {ol:.2} page {rl:.2}");
    format!("xy {:.4}/{:.4} z {:.4}/{:.4} len {ol:.2}/{rl:.2} strokes {}/{}", d1, d2, z1, z2, op.len(), rp.len())
}

/// Relief: the same sample points in the same order with the same depth, except where the page
/// read past the image (bottom row, right column), which must now follow the image.
fn compare_relief(c: &Case, ours: &Gc, refg: &Gc, img: &image::GrayImage, job: &ReliefJob) -> String {
    let name = &c.name;
    let (hw, hh) = (job.width / 2.0, job.height.unwrap() / 2.0);
    let on_edge = |p: &[f64; 3]| (p[0] - hw).abs() < 1e-3 || (p[1] + hh).abs() < 1e-3;
    let (oc, rc) = (ours.cut_points(), refg.cut_points());
    // 1. same surface away from the edges: every point of either toolpath lies on the other at
    //    the same depth. (Points are compared as polylines because cleanPath drops collinear
    //    samples spaced exactly one resolution apart, and which ones depends on the edge depth.)
    let res = job.resolution;
    let _ = res;
    let near_edge = on_edge;
    let (op, rp) = (ours.polylines(), refg.polylines());
    let (d1, z1, at1) = field_distance(&op, &rp, &near_edge);
    let (d2, z2, at2) = field_distance(&rp, &op, &near_edge);
    assert!(d1 <= XY_EXACT && d2 <= XY_EXACT, "{name}: paths apart by {d1:.4} at {at1:?} / {d2:.4} at {at2:?}");
    assert!(z1.max(z2) <= RELIEF_Z, "{name}: depth differs by {:.4} mm", z1.max(z2));
    let compared = rc.iter().filter(|p| !near_edge(p)).count();
    let worst = z1.max(z2);
    // 2. same passes in the same order and direction
    assert_eq!(op.len(), rp.len(), "{name}: number of passes between rapids");
    for (k, (a, b)) in op.iter().zip(&rp).enumerate() {
        let (a0, a1, b0, b1) = (a[0], a[a.len() - 1], b[0], b[b.len() - 1]);
        let same = |p: [f64; 3], q: [f64; 3]| (p[0] - q[0]).abs() <= XY_EXACT && (p[1] - q[1]).abs() <= XY_EXACT;
        assert!(same(a0, b0) && same(a1, b1), "{name}: pass {k} runs {a0:?}->{a1:?}, page {b0:?}->{b1:?}");
    }
    // 3. edge fix: with a V-bit (no compensation) the edge samples read the last row / column
    let mut edge_fixed = 0usize;
    let depth = job.tool.effective_depth(job.depth).0;
    if job.tool.kind == ToolKind::VBit {
        let (w, h) = (img.width() as f64, img.height() as f64);
        for p in oc.iter().filter(|p| on_edge(p)) {
            let (x, y) = (p[0] + hw, p[1] + hh);
            // G-code coordinates are rounded: a sample on a pixel border may read either pixel.
            let fx = (x / job.width) * w;
            let fy = ((2.0 * hh - y) / (2.0 * hh)) * h;
            let mut ok = false;
            let mut want = 0.0;
            for ex in [-1e-6, 1e-6] {
                for ey in [-1e-6, 1e-6] {
                    let px = (fx + ex).floor().clamp(0.0, w - 1.0) as u32;
                    let py = (fy + ey).floor().clamp(0.0, h - 1.0) as u32;
                    let g = f64::from(img.get_pixel(px, py).0[0]) / 255.0;
                    want = match job.mode {
                        ReliefMode::Intaglio => -depth * (1.0 - g),
                        ReliefMode::Relief => -depth * g,
                    };
                    ok |= (p[2] - want).abs() <= RELIEF_Z;
                }
            }
            assert!(ok, "{name}: edge sample {p:?} should be at {want:.3}");
            edge_fixed += 1;
        }
        // and the page really had the bug there: every edge sample it wrote is "white"
        let white = match job.mode {
            ReliefMode::Intaglio => 0.0,
            ReliefMode::Relief => -depth,
        };
        for p in rc.iter().filter(|p| on_edge(p)) {
            assert!((p[2] - white).abs() <= 1e-3, "{name}: page edge sample {p:?} expected white ({white})");
        }
    }
    format!("{compared} samples, worst dz {worst:.4}, {edge_fixed} edge samples fixed")
}

/// Our port of the page's time estimate, run on the page's own strokes, gives the time it showed.
fn check_estimator(c: &Case, refg: &Gc, motion: Motion) {
    let plan = Plan { strokes: refg.strokes(), motion, diagnostics: Default::default() };
    let page = c.settings["page"]["estTime"].as_str().unwrap();
    let ours = plan.estimate_seconds();
    // the page computed from unrounded points; ours from the 3-decimal G-code
    assert!(
        (ours - hms_secs(page)).abs() < 1.0 + 1e-3 * ours,
        "{}: estimate of the page's strokes {ours:.3} s, page {page}",
        c.name
    );
}

#[test]
fn golden_cases_match_the_page() {
    let cases = load_cases();
    assert!(cases.len() >= 15, "expected the captured cases, found {}", cases.len());
    let mut report = Vec::new();
    for c in &cases {
        let mode = c.settings["mode"].as_str().unwrap().to_string();
        let refusal = c.settings["page"]["modal"].as_str();
        let est_page = hms_secs(c.settings["page"]["estTime"].as_str().unwrap_or("00:00:00"));
        let summary = match mode.as_str() {
            "vcarve" | "line" => {
                let job = vcarve_job(c);
                let paths = ref_paths(c);
                let res = plan_vcarve(&paths, &job);
                if let Some(msg) = refusal {
                    let err = res.expect_err(&format!("{}: page refused ({msg}), we must too", c.name));
                    assert!(matches!(err, VCarveError::TooWide { .. }), "{}: {err}", c.name);
                    assert!(err.to_string().starts_with(msg.split('.').next().unwrap()), "{}: message", c.name);
                    report.push(format!("{:28} refused like the page: {}", c.name, err.code()));
                    continue;
                }
                let plan = res.unwrap_or_else(|e| panic!("{}: {e}", c.name));
                let gcode = plan.to_gcode().unwrap();
                let (ours, refg) = (parse_gcode(&gcode, 1.0), parse_gcode(c.gcode.as_deref().unwrap(), 1.0));
                check_frame(&c.name, &ours, &refg);
                let est = plan.estimate_seconds();
                check_estimator(c, &refg, plan.motion);
                let s = if mode == "line" {
                    compare_exact(&c.name, &ours, &refg);
                    assert_eq!(
                        format_hms(est),
                        c.settings["page"]["estTime"].as_str().unwrap(),
                        "{}: estimate",
                        c.name
                    );
                    "same moves, same estimate".to_string()
                } else {
                    // The triangulation differs (spade), but on every captured case the program is
                    // the page's move for move; the field comparison stays as the stated fallback.
                    compare_exact(&c.name, &ours, &refg);
                    let s = compare_medial(&c.name, &ours, &refg);
                    assert_eq!(
                        format_hms(est),
                        c.settings["page"]["estTime"].as_str().unwrap(),
                        "{}: estimate",
                        c.name
                    );
                    s
                };
                // depth never below -max_depth
                let (lo, _) = ours.moves.iter().fold((0.0f64, 0.0f64), |a, m| (a.0.min(m.z), a.1));
                assert!(lo >= -job.depth - 1e-9, "{}: below max depth", c.name);
                s
            }
            "relief" => {
                let img = load_gray(c);
                for s in c.refpaths["relief"]["samples"].as_array().unwrap() {
                    let (x, y, g) = (num(&s[0]) as u32, num(&s[1]) as u32, num(&s[2]));
                    assert!((f64::from(img.get_pixel(x, y).0[0]) - g).abs() <= 0.5, "{}: grey at {x},{y}", c.name);
                }
                let job = relief_job(c);
                let plan = plan_relief(&img, &job).unwrap_or_else(|e| panic!("{}: {e}", c.name));
                let gcode = plan.to_gcode().unwrap();
                let (ours, refg) = (parse_gcode(&gcode, 1.0), parse_gcode(c.gcode.as_deref().unwrap(), 1.0));
                check_frame(&c.name, &ours, &refg);
                let s = compare_relief(c, &ours, &refg, &img, &job);
                let est = plan.estimate_seconds();
                check_estimator(c, &refg, plan.motion);
                // the fixed edge samples change plunge and retract heights a little
                assert!((est - est_page).abs() <= 0.10 * est_page + 1.0, "{}: estimate {est} vs {est_page}", c.name);
                let lo = ours.moves.iter().map(|m| m.z).fold(0.0, f64::min);
                assert!(lo >= -job.depth - 1e-9, "{}: below max depth", c.name);
                s
            }
            other => panic!("{}: unknown mode {other}", c.name),
        };
        report.push(format!("{:28} {summary}", c.name));
        let _ = &c.dir;
    }
    println!("{}", report.join("\n"));
}

/// Cases whose outcome GORDIX Studio gets wrong; we assert our behaviour (PARITY.md).
#[test]
fn intentional_differences() {
    let cases = load_cases();
    let get = |n: &str| cases.iter().find(|c| c.name == n).unwrap_or_else(|| panic!("case {n}"));

    // Relief bottom pass over black: page stays at Z0 (read past the image), we cut full depth.
    let c = get("relief-grad-intaglio");
    let img = load_gray(c);
    let job = relief_job(c);
    let g = parse_gcode(&plan_relief(&img, &job).unwrap().to_gcode().unwrap(), 1.0);
    let r = parse_gcode(c.gcode.as_deref().unwrap(), 1.0);
    let bottom_left =
        |gc: &Gc| gc.cut_points().iter().filter(|p| p[1] < -9.999 && p[0] < -19.0).map(|p| p[2]).fold(0.0, f64::min);
    assert!(bottom_left(&r) > -0.01, "page: bottom pass stays at the surface");
    assert!(bottom_left(&g) < -2.9, "ours: bottom pass follows the image");

    // V-bit depth limit is the exact cone depth (page rounds 5.196 up to 5.2 for 60 deg).
    let (d, clamped) = Tool::vbit(6.0, 60.0).effective_depth(5.2);
    assert!(clamped && d < 5.2 && (d - 5.196152).abs() < 1e-6);

    // Feed 0 or negative: the page writes F0 / F-5; we refuse.
    let c = get("line-square-f1000");
    for f in [0.0, -5.0, f64::NAN] {
        let job = VCarveJob { feed: f, ..vcarve_job(c) };
        assert!(matches!(vcarve(&ref_paths(c), &job), Err(VCarveError::BadFeed(_))));
    }

    // Line V-carve keeps open paths open (the page closes them).
    let open = vec![Path::open(vec![Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(10.0, 10.0)])];
    let plan = plan_vcarve(&open, &VCarveJob { mode: VCarveMode::Line, ..Default::default() }).unwrap();
    assert_eq!(plan.strokes[0].len(), 3);
    assert!(plan.strokes[0][2].x == 10.0 && plan.strokes[0][2].y == 10.0);

    // Configurable safe Z.
    let c = get("vc-slot-v90");
    let job = VCarveJob { safe_z: 5.0, ..vcarve_job(c) };
    let out = vcarve(&ref_paths(c), &job).unwrap();
    let g = parse_gcode(&out.gcode, 5.0);
    assert!(g.problems.is_empty());
    assert!(out.gcode.contains("G0 Z5.000") && !out.gcode.contains("G0 Z1.000"));

    // Too wide with flat_bottom: carved, clamped at depth, reported.
    let c = get("vc-wide-circle-error");
    let job = VCarveJob { flat_bottom: true, ..vcarve_job(c) };
    let out = vcarve(&ref_paths(c), &job).unwrap();
    let g = parse_gcode(&out.gcode, 1.0);
    assert!((g.cut_bounds().4 + 3.0).abs() < 1e-9, "clamped at -3");
    let d = out.diagnostics.with_code("vcarve.flat_bottom").next().expect("flat-bottom warning");
    let area: f64 = d.args.iter().find(|(k, _)| k == "uncut_area_mm2").unwrap().1.parse().unwrap();
    // 40 mm disc carved by a single plunge that clears r = 3: about pi (20² - 3²) = 1228 mm²
    assert!((area - 1228.0).abs() < 60.0, "{area}");
}
