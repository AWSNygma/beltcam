//! Parity with GORDIX Studio's G-code Adjuster (`Gcodetrans.html`).
//!
//! Each directory in `tests/golden/` (captured by `tools/golden/gcode.js`) holds the input
//! file, the page's settings, the file the page downloaded and what the page displayed. This
//! test runs the same input and settings through [`beltcam_gcode::adjust_report`] and compares
//! the *motion* of both files, read with a small reader independent of the crate: the same
//! sequence of G0/G1/G2/G3 moves, end points and arc centres within 0.01 mm, and the same
//! feeds. Where the original is buggy the test asserts beltcam's fixed behaviour instead; every
//! such case is listed in `PARITY.md`.

use beltcam_gcode::fmt::js_to_fixed;
use beltcam_gcode::{
    AdjustOptions, Adjusted, DepthAdjust, FeedAdjust, TabOptions, adjust_report, estimate_parsed, parse,
};
use serde_json::Value;
use std::path::{Path, PathBuf};

const TOL: f64 = 0.01;

// ---------- a tiny G-code reader (absolute mm files only) ----------

#[derive(Clone, Debug, PartialEq)]
struct Mv {
    g: u8,
    from: [f64; 3],
    to: [f64; 3],
    f: Option<f64>,
    s: Option<f64>,
    i: Option<f64>,
    j: Option<f64>,
    r: Option<f64>,
    text: String,
}

fn words(code: &str) -> Vec<(char, f64)> {
    let b: Vec<char> = code.chars().collect();
    let mut out = Vec::new();
    let mut k = 0;
    while k < b.len() {
        let c = b[k];
        if c.is_ascii_alphabetic() {
            let mut j = k + 1;
            while j < b.len() && b[j] == ' ' {
                j += 1;
            }
            let st = j;
            while j < b.len() && (b[j].is_ascii_digit() || b[j] == '.' || ((b[j] == '-' || b[j] == '+') && j == st)) {
                j += 1;
            }
            if let Ok(v) = b[st..j].iter().collect::<String>().parse::<f64>() {
                out.push((c.to_ascii_uppercase(), v));
            }
            k = j.max(k + 1);
        } else {
            k += 1;
        }
    }
    out
}

fn read(text: &str) -> Vec<Mv> {
    let mut moves = Vec::new();
    let mut pos = [0.0; 3];
    let (mut g, mut f, mut s) = (None::<u8>, None, None);
    for raw in text.lines() {
        let mut code = String::new();
        let mut depth = 0;
        for ch in raw.chars() {
            match ch {
                ';' if depth == 0 => break,
                '(' => depth += 1,
                ')' => depth -= 1,
                c if depth == 0 => code.push(c),
                _ => {}
            }
        }
        let mut axes: [Option<f64>; 3] = [None; 3];
        let (mut i, mut j, mut r) = (None, None, None);
        for (l, v) in words(&code) {
            match l {
                'G' if (0.0..=3.0).contains(&v) && v.fract() == 0.0 => g = Some(v as u8),
                'F' => f = Some(v),
                'S' => s = Some(v),
                'X' => axes[0] = Some(v),
                'Y' => axes[1] = Some(v),
                'Z' => axes[2] = Some(v),
                'I' => i = Some(v),
                'J' => j = Some(v),
                'R' => r = Some(v),
                _ => {}
            }
        }
        let Some(gv) = g else { continue };
        if axes.iter().all(Option::is_none) && !(gv >= 2 && (i.is_some() || j.is_some())) {
            continue;
        }
        let to = [axes[0].unwrap_or(pos[0]), axes[1].unwrap_or(pos[1]), axes[2].unwrap_or(pos[2])];
        moves.push(Mv { g: gv, from: pos, to, f, s, i, j, r, text: raw.trim().to_string() });
        pos = to;
    }
    moves
}

/// Drops moves that do not move the tool (both files sometimes write `G0 X0 Y0` twice).
fn moving(ms: &[Mv]) -> Vec<Mv> {
    ms.iter().filter(|m| m.g >= 2 || (0..3).any(|k| (m.to[k] - m.from[k]).abs() > 1e-9)).cloned().collect()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= TOL
}

/// Z above the surface compared only as "up" unless the case sets a retract height.
fn up(z: f64, keep: bool) -> f64 {
    if !keep && z > 1e-4 { 1.0 } else { z }
}

fn assert_same_motion(case: &str, ours: &[Mv], theirs: &[Mv], keep_up: bool) {
    let (a, b) = (moving(ours), moving(theirs));
    let show = || {
        let w = a.len().max(b.len());
        (0..w)
            .map(|k| {
                format!(
                    "{:>3} {:<40} | {}",
                    k,
                    a.get(k).map_or("", |m| m.text.as_str()),
                    b.get(k).map_or("", |m| m.text.as_str())
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert_eq!(a.len(), b.len(), "{case}: move count differs (ours | GORDIX Studio)\n{}", show());
    for (k, (m, n)) in a.iter().zip(&b).enumerate() {
        let ok = m.g == n.g
            && near(m.to[0], n.to[0])
            && near(m.to[1], n.to[1])
            && near(up(m.to[2], keep_up), up(n.to[2], keep_up))
            && match (m.f, n.f) {
                (Some(x), Some(y)) => (x - y).abs() < 0.01,
                (None, None) => true,
                _ => false,
            }
            && arc_matches(m, n);
        assert!(ok, "{case}: move {k} differs: ours `{}`, GORDIX Studio `{}`\n{}", m.text, n.text, show());
    }
}

fn arc_matches(m: &Mv, n: &Mv) -> bool {
    if m.g < 2 {
        return true;
    }
    match (m.r, n.r) {
        (Some(a), Some(b)) => near(a, b),
        (None, None) => {
            let c = |x: &Mv| [x.from[0] + x.i.unwrap_or(0.0), x.from[1] + x.j.unwrap_or(0.0)];
            let (p, q) = (c(m), c(n));
            near(p[0], q[0]) && near(p[1], q[1])
        }
        _ => false,
    }
}

fn cuts(ms: &[Mv]) -> Vec<Mv> {
    ms.iter().filter(|m| m.g != 0 && (m.from[2] < -0.001 || m.to[2] < -0.001)).cloned().collect()
}

// ---------- cases ----------

struct Case {
    name: String,
    dir: PathBuf,
    input: String,
    settings: Value,
    page: Value,
    reference: String,
}

fn golden() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden")
}

fn load(dir: &Path) -> Case {
    let rd =
        |f: &str| std::fs::read_to_string(dir.join(f)).unwrap_or_else(|e| panic!("{}: {e}", dir.join(f).display()));
    Case {
        name: dir.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        dir: dir.to_path_buf(),
        input: rd("input.gcode"),
        settings: serde_json::from_str(&rd("settings.json")).unwrap(),
        page: serde_json::from_str(&rd("reference-page.json")).unwrap(),
        reference: rd("reference.gcode"),
    }
}

fn cases() -> Vec<Case> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(golden())
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.join("settings.json").exists())
        .collect();
    dirs.sort();
    dirs.iter().map(|d| load(d)).collect()
}

/// The page's settings in beltcam terms, read the way the page reads its fields
/// (`parseFloat(...) || default`).
fn options(s: &Value) -> AdjustOptions {
    let num = |k: &str| s[k].as_str().and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| *v != 0.0);
    let flag = |k: &str| s[k].as_bool().unwrap_or(false);
    AdjustOptions {
        scale: num("scaleInput").unwrap_or(1.0),
        offset_x: num("offsetX").unwrap_or(0.0),
        offset_y: num("offsetY").unwrap_or(0.0),
        rotation_deg: num("rotationInput").unwrap_or(0.0),
        auto_center: flag("autoCenter"),
        resolution: num("resInput").unwrap_or(0.1),
        depth: flag("thickEnable").then(|| DepthAdjust {
            target_depth: num("targetThickInput").unwrap_or(0.0),
            layers: num("targetLayersInput").map_or(12, |v| v as u32),
        }),
        feed: flag("feedrateEnable").then(|| FeedAdjust {
            xy: num("targetFeedrateInput").unwrap_or(1200.0),
            z: num("targetZFeedrateInput").unwrap_or(400.0),
        }),
        retract_height: flag("retractEnable").then(|| num("retractHeightInput").unwrap_or(3.0)),
        tabs: flag("tabEnable").then(|| TabOptions {
            width: num("tabWidthInput").unwrap_or(5.0),
            height: num("tabHeightInput").unwrap_or(3.0),
        }),
        ..Default::default()
    }
}

fn run(c: &Case) -> Adjusted {
    adjust_report(&c.input, &options(&c.settings)).unwrap_or_else(|e| panic!("{}: {e}", c.name))
}

fn identity(o: &AdjustOptions) -> bool {
    o.scale == 1.0 && o.offset_x == 0.0 && o.offset_y == 0.0 && o.rotation_deg == 0.0 && !o.auto_center
}

/// Rewrites every Z above 0 to `h`, as the page does internally before it estimates time.
fn with_retract(text: &str, h: f64) -> String {
    // In an inch file the page converts to mm first, so the new height is in mm.
    let h = if text.contains("G20") { h / 25.4 } else { h };
    let mut out = String::new();
    for line in text.lines() {
        let mut l = String::new();
        let b: Vec<char> = line.chars().collect();
        let mut k = 0;
        while k < b.len() {
            if (b[k] == 'Z' || b[k] == 'z')
                && !line[..line.char_indices().nth(k).map_or(0, |x| x.0)].contains(['(', ';'])
            {
                let mut j = k + 1;
                while j < b.len() && (b[j].is_ascii_digit() || b[j] == '.' || b[j] == '-' || b[j] == '+') {
                    j += 1;
                }
                let v: f64 = b[k + 1..j].iter().collect::<String>().parse().unwrap_or(0.0);
                l.push_str(&if v > 0.0001 { format!("Z{h}") } else { b[k..j].iter().collect() });
                k = j;
            } else {
                l.push(b[k]);
                k += 1;
            }
        }
        out.push_str(&l);
        out.push('\n');
    }
    out
}

fn minutes_seconds(t: (u64, u64)) -> String {
    format!("{} min {} sec", t.0, t.1)
}

#[test]
fn golden_cases_exist() {
    let cs = cases();
    assert!(cs.len() >= 20, "expected the captured cases in {}", golden().display());
}

#[test]
fn adjuster_matches_gordix_studio() {
    let mut checked = 0;
    for c in cases() {
        let a = run(&c);
        let o = options(&c.settings);
        let ours = read(&a.output.gcode);
        let theirs = read(&c.reference);
        let keep_up = o.retract_height.is_some();
        let name = c.name.as_str();

        // File structure: one header, mm and absolute only, the program end kept.
        let lines: Vec<&str> = a.output.gcode.lines().collect();
        assert_eq!(lines.iter().filter(|l| **l == "G21").count(), 1, "{name}");
        assert_eq!(lines.iter().filter(|l| **l == "G90").count(), 1, "{name}");
        assert!(
            !lines.iter().any(|l| words(l.split(';').next().unwrap_or(""))
                .iter()
                .any(|w| w == &('G', 20.0) || w == &('G', 91.0))),
            "{name}"
        );
        if let Some(end) = c.input.lines().rev().find(|l| !l.trim().is_empty()).filter(|l| l.starts_with('M')) {
            assert_eq!(lines.last().copied(), Some(end.trim()), "{name}");
        }

        // Retract heights: kept as in the input unless the option is on (the page always wrote Z3).
        if !keep_up {
            let unit = if c.input.contains("G20") { 25.4 } else { 1.0 };
            let max_in = read(&c.input).iter().map(|m| m.to[2] * unit).fold(f64::MIN, f64::max);
            let max_out = ours.iter().map(|m| m.to[2]).fold(f64::MIN, f64::max);
            if !c.input.contains("G91") {
                assert!(near(max_in.max(0.0), max_out.max(0.0)), "{name}: retract {max_out} vs input {max_in}");
            }
        }

        match name {
            // G91 relative moves: the page dropped G91 and wrote the increments as absolute
            // coordinates. beltcam's output is the same as for the absolute square.
            "relative_g91" => {
                let sq = load(&golden().join("square_default"));
                assert_same_motion(name, &ours, &read(&sq.reference), false);
                assert!(theirs.iter().any(|m| m.to[0] == -50.0), "the page's output should show the bug");
            }
            // Auto Center with rotation: the page centred the unrotated shape. beltcam's cut is
            // centred on the origin and otherwise identical (shifted by the offset difference).
            "square_center_rot90" => {
                let px: f64 = c.settings["offsetX"].as_str().unwrap().parse().unwrap();
                let py: f64 = c.settings["offsetY"].as_str().unwrap().parse().unwrap();
                let (dx, dy) = (a.summary.offset_x - px, a.summary.offset_y - py);
                let shifted: Vec<Mv> = theirs
                    .iter()
                    .map(|m| {
                        let mv =
                            |p: [f64; 3]| if p[0] == 0.0 && p[1] == 0.0 { p } else { [p[0] + dx, p[1] + dy, p[2]] };
                        Mv { from: mv(m.from), to: mv(m.to), ..m.clone() }
                    })
                    .collect();
                assert_same_motion(name, &cuts(&ours), &cuts(&shifted), false);
                let xs: Vec<f64> = cuts(&ours).iter().flat_map(|m| [m.from[0], m.to[0]]).collect();
                let ys: Vec<f64> = cuts(&ours).iter().flat_map(|m| [m.from[1], m.to[1]]).collect();
                let span = |v: &[f64]| {
                    (v.iter().cloned().fold(f64::MAX, f64::min), v.iter().cloned().fold(f64::MIN, f64::max))
                };
                assert_eq!(span(&xs), (-25.0, 25.0), "{name}");
                assert_eq!(span(&ys), (-25.0, 25.0), "{name}");
            }
            // Laser power on motion lines: the page dropped every S word.
            "laser_s_offset" => {
                assert_same_motion(name, &ours, &theirs, keep_up);
                let s: Vec<Option<f64>> = ours.iter().filter(|m| m.g == 1).map(|m| m.s).collect();
                assert_eq!(s, vec![Some(100.0), Some(200.0), Some(255.0), Some(50.0)], "{name}");
                assert!(theirs.iter().filter(|m| m.g == 1).all(|m| m.s == Some(0.0)), "{name}: page output keeps S0");
            }
            // Separate passes of one contour: the page re-cut every pass to the full new depth.
            // beltcam's output is the page's with the repeated passes removed.
            "two_parts_depth" => {
                let mut blocks: Vec<Vec<Mv>> = Vec::new();
                for m in moving(&theirs) {
                    let cut = m.g != 0;
                    match blocks.last_mut() {
                        Some(b) if b.last().is_some_and(|l| (l.g != 0) == cut) => b.push(m),
                        _ => blocks.push(vec![m]),
                    }
                }
                let mut expected: Vec<Mv> = Vec::new();
                let mut last_cut: Option<Vec<Mv>> = None;
                for b in blocks {
                    if b[0].g != 0 {
                        let sig: Vec<_> = b.iter().map(|m| (m.to[0], m.to[1], m.to[2])).collect();
                        if last_cut
                            .as_ref()
                            .is_some_and(|l| l.iter().map(|m| (m.to[0], m.to[1], m.to[2])).collect::<Vec<_>>() == sig)
                        {
                            continue;
                        }
                        last_cut = Some(b.clone());
                    }
                    expected.extend(b);
                }
                let expected: Vec<Mv> = moving(&rechain(&expected));
                assert_same_motion(name, &ours, &expected, false);
                assert_eq!(cuts(&ours).len(), cuts(&theirs).len() / 2, "{name}");
            }
            // R arcs with tabs: the page put the centre of R arcs on the wrong side, so its tab
            // pieces are on a different circle. beltcam keeps the first layer unchanged and every
            // arc piece on the real circle (centre X40 Y40, radius 20).
            "quarters_r_tabs" => {
                let first = |ms: &[Mv]| ms.iter().take_while(|m| m.to[2] > -3.5).cloned().collect::<Vec<_>>();
                assert_same_motion(name, &first(&ours), &first(&theirs), false);
                let p = parse(&a.output.gcode);
                for s in p.segments.iter().filter_map(|s| s.arc.map(|a| (s, a))) {
                    assert!(s.1.center.approx_eq(beltcam_core::Point::new(40.0, 40.0), TOL), "{name}: {:?}", s.0);
                    assert!(near(s.1.radius, 20.0), "{name}");
                }
                assert!(theirs.iter().any(|m| m.to[1] > 70.0), "the page's output should show the bug");
                assert_eq!(a.summary.tabs_added, 2, "{name}");
            }
            _ => assert_same_motion(name, &ours, &theirs, keep_up),
        }

        // Comments are kept, also inside a contour (the page dropped them there).
        if name == "two_parts_default" {
            assert!(a.output.gcode.contains("(halfway round part 2)"), "{name}");
            assert!(!c.reference.contains("(halfway round part 2)"), "{name}");
        }

        // What the page detected on load.
        let det = &a.summary.detected;
        let d = &c.page["detectedOnLoad"];
        let depth_txt = if det.depth > 0.0 { js_to_fixed(det.depth, 4) } else { "0".into() };
        if name != "relative_g91" {
            assert_eq!(d["origThick"].as_str(), Some(depth_txt.as_str()), "{name}: detected depth");
            assert_eq!(d["layers"].as_str(), Some(det.layers.to_string().as_str()), "{name}: detected layers");
        }
        assert_eq!(d["zFeed"].as_str(), Some(js_to_fixed(det.plunge_feed, 0).as_str()), "{name}: plunge feed");
        if c.input.contains("G2 X50 Y30 I-20 J0") {
            // Full circle: the page fell back to 1200; beltcam finds the file's F800.
            assert_eq!(d["xyFeed"].as_str(), Some("1200"), "{name}");
            assert_eq!(det.xy_feed, 800.0, "{name}");
        } else {
            assert_eq!(d["xyFeed"].as_str(), Some(js_to_fixed(det.xy_feed, 0).as_str()), "{name}: XY feed");
        }

        // Tab warnings, word for word.
        let ours_w: Vec<&str> = a
            .output
            .diagnostics
            .iter()
            .filter(|d| d.code.starts_with("gcode.tab."))
            .map(|d| d.message.as_str())
            .collect();
        let theirs_w: Vec<&str> = c.page["tabWarnings"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        if name != "quarters_r_tabs" {
            assert_eq!(ours_w, theirs_w, "{name}: tab warnings");
        }
        assert_eq!(
            c.page["metricAlert"].as_bool(),
            Some(a.output.diagnostics.with_code("gcode.adjust.converted_to_mm").count() == 1),
            "{name}"
        );

        // Bounds: from the output file, so they follow the transform (the page's display applied
        // scale/offset/rotation twice). Compared with the reference file's own extent.
        let rb =
            beltcam_gcode::adjust_report(&c.reference, &AdjustOptions::default()).ok().and_then(|r| r.summary.bounds);
        if let (Some(ob), Some(rb)) = (a.summary.bounds, rb)
            && !matches!(name, "relative_g91" | "quarters_r_tabs" | "square_center_rot90")
        {
            for (x, y) in [(ob.min.x, rb.min.x), (ob.max.x, rb.max.x), (ob.min.y, rb.min.y), (ob.max.y, rb.max.y)] {
                assert!(near(x, y), "{name}: bounds {ob:?} vs {rb:?}");
            }
            assert!(near(ob.min.z, rb.min.z), "{name}");
        }
        let pb = &c.page["bounds"];
        if identity(&o) && pb["minX"].is_number() && !matches!(name, "relative_g91" | "quarters_r_tabs") {
            let ob = a.summary.bounds.unwrap();
            for (k, v) in
                [("minX", ob.min.x), ("maxX", ob.max.x), ("minY", ob.min.y), ("maxY", ob.max.y), ("minZ", ob.min.z)]
            {
                assert!(near(pb[k].as_f64().unwrap(), v), "{name}: page {k} {} vs ours {v}", pb[k]);
            }
        }

        // Time: the page's model run on the same input gives the time the page showed, for the
        // cases where the page's estimate is not affected by its double transform.
        if identity(&o) && o.depth.is_none() && o.feed.is_none() && o.tabs.is_none() && !c.input.contains("G91") {
            let h = o.retract_height.map_or(3.0, |h| h.clamp(0.1, 5.0));
            let e =
                estimate_parsed(&parse(&with_retract(&c.input, h)), &beltcam_core::machine::MachineLimits::default());
            assert_eq!(
                c.page["time"].as_str(),
                Some(minutes_seconds(e.page.minutes_seconds()).as_str()),
                "{name}: time"
            );
        }
        let _ = &c.dir;
        checked += 1;
    }
    assert!(checked >= 20);
}

/// After removing moves, make each move start where the previous one ended.
fn rechain(ms: &[Mv]) -> Vec<Mv> {
    let mut pos = [0.0; 3];
    ms.iter()
        .map(|m| {
            let n = Mv { from: pos, ..m.clone() };
            pos = m.to;
            n
        })
        .collect()
}
