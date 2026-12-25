//! Behaviour of the Adjuster, mostly mirroring `gcodetrans.spec.js` in the GORDIX Studio test
//! suite, plus the fixed bugs.

use super::*;

const SQUARE: &str = "; test square 50x50, two layers of 1.5 mm
G21
G90
G0 Z5
G0 X0 Y0
G0 X10 Y10
G1 Z-1.5 F300
G1 X60 Y10 F1000
G1 X60 Y60
G1 X10 Y60
G1 X10 Y10
G1 Z-3 F300
G1 X60 Y10 F1000
G1 X60 Y60
G1 X10 Y60
G1 X10 Y10
G0 Z5
G0 X0 Y0
M30
";

const CIRCLE: &str = "(full circle r=20 centred at X30 Y30, one pass at Z-2)
G21
G90
G0 Z5
G0 X50 Y30
G1 Z-2 F200
G2 X50 Y30 I-20 J0 F800
G0 Z5
G0 X0 Y0
M2
";

const RECT: &str = "; 300 x 100 rectangle, perimeter 800 mm, two 3 mm layers to Z-6
G21
G90
G0 Z5
G0 X10 Y10
G1 Z-3 F300
G1 X310 Y10 F1500
G1 X310 Y110
G1 X10 Y110
G1 X10 Y10
G1 Z-6 F300
G1 X310 Y10 F1500
G1 X310 Y110
G1 X10 Y110
G1 X10 Y10
G0 Z5
M30
";

/// Motion as a plain list: (g, x, y, z, f) after each line, like the web suite's `simulate`.
#[derive(Debug, Clone, PartialEq)]
struct M {
    g: u8,
    from: (f64, f64, f64),
    to: (f64, f64, f64),
    f: Option<f64>,
}

fn sim(text: &str) -> Vec<M> {
    let p = crate::parse(text);
    p.segments
        .iter()
        .map(|s| M {
            g: match s.motion {
                Motion::Rapid => 0,
                Motion::Linear => 1,
                Motion::ArcCw => 2,
                Motion::ArcCcw => 3,
            },
            from: (s.from.x, s.from.y, s.from.z),
            to: (s.to.x, s.to.y, s.to.z),
            f: s.feed,
        })
        .collect()
}

fn cut_xy(ms: &[M]) -> Vec<M> {
    ms.iter()
        .filter(|m| m.g != 0 && (m.from.2 < -0.001 || m.to.2 < -0.001))
        .filter(|m| (m.to.0 - m.from.0).hypot(m.to.1 - m.from.1) > 1e-6 || m.g >= 2)
        .cloned()
        .collect()
}

fn plunges(ms: &[M]) -> Vec<(f64, Option<f64>)> {
    ms.iter()
        .filter(|m| m.g == 1 && (m.to.0 - m.from.0).hypot(m.to.1 - m.from.1) < 1e-6 && m.to.2 < m.from.2)
        .map(|m| (m.to.2, m.f))
        .collect()
}

fn run(text: &str, o: &AdjustOptions) -> (String, Vec<M>, Adjusted) {
    let a = adjust_report(text, o).unwrap();
    let g = a.output.gcode.clone();
    let m = sim(&g);
    (g, m, a)
}

#[test]
fn default_keeps_toolpath_structure_and_retract() {
    let (g, m, a) = run(SQUARE, &AdjustOptions::default());
    let lines: Vec<&str> = g.lines().collect();
    assert_eq!(lines[0], "; test square 50x50, two layers of 1.5 mm");
    assert_eq!(&lines[1..3], &["G21", "G90"]);
    assert_eq!(lines.iter().filter(|l| **l == "G21").count(), 1);
    assert_eq!(lines.last(), Some(&"M30"));
    let sig = |ms: &[M]| cut_xy(ms).iter().map(|m| (m.from, m.to, m.f)).collect::<Vec<_>>();
    assert_eq!(sig(&m), sig(&sim(SQUARE)));
    assert_eq!(plunges(&m), vec![(-1.5, Some(300.0)), (-3.0, Some(300.0))]);
    // Fixed: retract stays at Z5 with the option off (the page wrote Z3).
    assert_eq!(m.iter().map(|m| m.to.2).fold(f64::MIN, f64::max), 5.0);
    let d = &a.summary.detected;
    assert_eq!((d.depth, d.layers, d.xy_feed, d.plunge_feed), (3.0, 2, 1000.0, 300.0));
    let b = a.summary.bounds.unwrap();
    assert_eq!((b.min.x, b.max.x, b.min.z, b.max.z), (0.0, 60.0, -3.0, 5.0));
}

#[test]
fn transform_lines_and_arcs() {
    let o = AdjustOptions { scale: 2.0, offset_x: 5.0, offset_y: -5.0, rotation_deg: 90.0, ..Default::default() };
    let (_, m, _) = run(SQUARE, &o);
    let t = |p: (f64, f64, f64)| ((-2.0 * p.1 + 5.0), (2.0 * p.0 - 5.0), p.2);
    let got: Vec<_> = cut_xy(&m).iter().map(|m| m.to).collect();
    let want: Vec<_> = cut_xy(&sim(SQUARE)).iter().map(|m| t(m.to)).collect();
    assert_eq!(got.len(), want.len());
    for (a, b) in got.iter().zip(&want) {
        assert!((a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9 && a.2 == b.2, "{a:?} {b:?}");
    }
    assert!(cut_xy(&m).iter().all(|m| m.f == Some(1000.0)));
    let last = m.last().unwrap();
    assert_eq!((last.to.0, last.to.1), (0.0, 0.0), "home rapid stays at the origin");

    let o = AdjustOptions { scale: 2.0, rotation_deg: 90.0, ..Default::default() };
    let (g, _, _) = run(CIRCLE, &o);
    assert!(g.contains("G2 X-60 Y100 I0 J-40 F800"), "{g}");
}

#[test]
fn arcs_kept_and_r_rewritten() {
    let (g, _, _) = run(CIRCLE, &AdjustOptions::default());
    assert!(g.contains("G2 X50 Y30 I-20 J0 F800"));
    assert!(g.contains("(full circle r=20 centred at X30 Y30, one pass at Z-2)"));
    assert_eq!(g.trim_end().lines().last(), Some("M2"));
    let arc = "; half\nG21\nG90\nG0 Z3\nG0 X10 Y0\nG1 Z-1 F250\nG3 X-10 Y0 R10 F600\nG1 X10 Y0\nG0 Z3\nM30\n";
    let (g, _, a) = run(arc, &AdjustOptions::default());
    assert!(g.contains("G3 X-10 Y0 R10 F600"), "{g}");
    assert!(g.contains("G1 X10 Y0"));
    let b = a.summary.bounds.unwrap();
    assert!((b.max.y - 10.0).abs() < 1e-6 && b.min.x == -10.0);
    // Negative scale is a 180° turn: R keeps its sign.
    let (g, _, _) = run(arc, &AdjustOptions { scale: -1.0, ..Default::default() });
    assert!(g.contains("G3 X10 Y0 R10"), "{g}");
    // Non-uniform scale or flatten_arcs: no arcs left.
    for o in [
        AdjustOptions { scale_y: Some(1.5), ..Default::default() },
        AdjustOptions { flatten_arcs: true, ..Default::default() },
    ] {
        let (g, m, _) = run(CIRCLE, &o);
        assert!(!g.lines().any(|l| l.starts_with("G2 ")), "{g}");
        assert!(m.iter().filter(|m| m.g == 1 && m.to.2 == -2.0).count() > 50);
    }
}

#[test]
fn inch_file_is_converted() {
    let inch = "(inch program: 2 x 2 inch square at 0.125 in deep)\nG20\nG90\nG0 Z0.2\nG0 X0.5 Y0.5\nG1 Z-0.125 F10\nG1 X2.5 Y0.5 F40\nG1 X2.5 Y2.5\nG1 X0.5 Y2.5\nG1 X0.5 Y0.5\nG0 Z0.2\nM30\n";
    let (g, m, a) = run(inch, &AdjustOptions::default());
    assert!(!g.contains("G20"));
    assert_eq!(
        g.lines().take(3).collect::<Vec<_>>(),
        vec!["(inch program: 2 x 2 inch square at 0.125 in deep)", "G21", "G90"]
    );
    let c = cut_xy(&m);
    assert_eq!(
        c.iter().map(|m| (m.to.0, m.to.1)).collect::<Vec<_>>(),
        vec![(63.5, 12.7), (63.5, 63.5), (12.7, 63.5), (12.7, 12.7)]
    );
    assert_eq!(c[0].f, Some(1016.0));
    assert_eq!(a.summary.detected.xy_feed, 1016.0);
    assert_eq!(a.summary.detected.plunge_feed, 254.0);
    assert!((a.summary.detected.depth - 3.175).abs() < 1e-9);
    assert!(a.output.diagnostics.with_code("gcode.adjust.converted_to_mm").count() == 1);
}

#[test]
fn auto_center_with_and_without_rotation() {
    let o = AdjustOptions { auto_center: true, ..Default::default() };
    let (_, m, a) = run(SQUARE, &o);
    assert_eq!((a.summary.offset_x, a.summary.offset_y), (-35.0, -35.0));
    let c = cut_xy(&m);
    let xs: Vec<f64> = c.iter().flat_map(|m| [m.from.0, m.to.0]).collect();
    assert_eq!(xs.iter().cloned().fold(f64::MAX, f64::min), -25.0);
    // Fixed: rotation is taken into account.
    let o = AdjustOptions { auto_center: true, rotation_deg: 90.0, ..Default::default() };
    let (_, m, _) = run(SQUARE, &o);
    let c = cut_xy(&m);
    let b = beltcam_core::Bounds::from_points(
        &c.iter().flat_map(|m| [Point::new(m.from.0, m.from.1), Point::new(m.to.0, m.to.1)]).collect::<Vec<_>>(),
    );
    assert!(b.min.approx_eq(Point::new(-25.0, -25.0), 1e-6) && b.max.approx_eq(Point::new(25.0, 25.0), 1e-6), "{b:?}");
    // Fixed: arcs are measured by their extent, not their end points.
    let (_, _, a) = run(CIRCLE, &AdjustOptions { auto_center: true, ..Default::default() });
    assert_eq!((a.summary.offset_x, a.summary.offset_y), (-30.0, -30.0));
}

#[test]
fn resolution_drops_short_moves() {
    let mut fine = String::from("; fine\nG21\nG90\nG0 Z5\nG0 X10 Y10\nG1 Z-1 F300\n");
    for k in 1..=50 {
        fine += &format!("G1 X{:.1} Y10 F900\n", 10.0 + k as f64 * 0.2);
    }
    fine += "G0 Z5\nM30\n";
    let (_, m, _) = run(&fine, &AdjustOptions::default());
    assert_eq!(cut_xy(&m).len(), 50);
    let (_, m, _) = run(&fine, &AdjustOptions { resolution: 0.5, ..Default::default() });
    let c = cut_xy(&m);
    assert!((16..=18).contains(&c.len()), "{}", c.len());
    assert_eq!(c.last().unwrap().to.0, 20.0);
    for (k, mv) in c.iter().enumerate() {
        assert!(k + 1 == c.len() || (mv.to.0 - mv.from.0).abs() >= 0.5 - 1e-9);
    }
    // Fixed: a dropped move before an arc is still written, so the arc's centre is right.
    let t = "G0 X0 Y0\nG1 Z-1 F100\nG1 X0.05 Y0\nG2 X10.05 Y0 I5 J0\nG0 Z5\n";
    let (g, m, _) = run(t, &AdjustOptions { resolution: 0.1, ..Default::default() });
    let arc = m.iter().find(|m| m.g == 2).unwrap();
    assert_eq!(arc.from.0, 0.05, "{g}");
}

#[test]
fn depth_relayer() {
    let o = AdjustOptions { depth: Some(DepthAdjust { target_depth: 6.0, layers: 3 }), ..Default::default() };
    let (g, m, _) = run(SQUARE, &o);
    assert_eq!(plunges(&m).iter().map(|p| p.0).collect::<Vec<_>>(), vec![-2.0, -4.0, -6.0]);
    let c = cut_xy(&m);
    assert_eq!(c.len(), 12);
    assert!(!g.contains("Z-1.5") && !g.contains("Z-3\n"));
    let o = AdjustOptions { depth: Some(DepthAdjust { target_depth: 6.0, layers: 1 }), ..Default::default() };
    let (_, m, _) = run(SQUARE, &o);
    assert_eq!(plunges(&m).iter().map(|p| p.0).collect::<Vec<_>>(), vec![-6.0]);
    assert_eq!(cut_xy(&m).len(), 4);
    // Nothing to re-layer in a file without cuts.
    let r = "; r\nG21\nG90\nG0 Z5\nG0 X10 Y10\nG0 X40 Y20\nG0 X0 Y0\nM30\n";
    let (g, m, _) = run(r, &o);
    assert!(m.iter().all(|m| m.to.2 >= 0.0));
    assert!(g.contains("G0 X40 Y20"));
    // Huge layer counts are clamped instead of looping for ever.
    let o = AdjustOptions { depth: Some(DepthAdjust { target_depth: 6.0, layers: u32::MAX }), ..Default::default() };
    let (_, m, a) = run(SQUARE, &o);
    assert_eq!(plunges(&m).len(), 1000);
    assert_eq!(a.output.diagnostics.with_code("gcode.adjust.clamped").count(), 1);
}

#[test]
fn depth_relayer_merges_separate_passes_and_zigzags_open_paths() {
    // Two passes of the same square with a retract between them.
    let t = "G0 Z5\nG0 X0 Y0\nG1 Z-1 F300\nG1 X10 F1000\nG1 Y10\nG1 X0\nG1 Y0\nG0 Z5\nG0 X0 Y0\nG1 Z-2 F300\nG1 X10 F1000\nG1 Y10\nG1 X0\nG1 Y0\nG0 Z5\n";
    let o = AdjustOptions { depth: Some(DepthAdjust { target_depth: 3.0, layers: 3 }), ..Default::default() };
    let (_, m, a) = run(t, &o);
    assert_eq!(plunges(&m).iter().map(|p| p.0).collect::<Vec<_>>(), vec![-1.0, -2.0, -3.0]);
    assert_eq!(a.output.diagnostics.with_code("gcode.adjust.passes_merged").count(), 1);
    // Open path: layers go back and forth.
    let t = "G0 Z5\nG0 X0 Y0\nG1 Z-1 F300\nG1 X10 F1000\nG1 X20 Y5\nG0 Z5\n";
    let o = AdjustOptions { depth: Some(DepthAdjust { target_depth: 3.0, layers: 3 }), ..Default::default() };
    let (g, m, _) = run(t, &o);
    let c = cut_xy(&m);
    let ends: Vec<(f64, f64, f64)> = c.iter().map(|m| m.to).collect();
    assert_eq!(
        ends,
        vec![
            (10.0, 0.0, -1.0),
            (20.0, 5.0, -1.0),
            (10.0, 0.0, -2.0),
            (0.0, 0.0, -2.0),
            (10.0, 0.0, -3.0),
            (20.0, 5.0, -3.0)
        ],
        "{g}"
    );
    // Each layer's plunge is where the tool is.
    for w in m.windows(2) {
        assert_eq!(w[0].to, w[1].from);
    }
}

#[test]
fn feed_override() {
    let o = AdjustOptions { feed: Some(FeedAdjust { xy: 1500.0, z: 200.0 }), ..Default::default() };
    let (g, m, _) = run(SQUARE, &o);
    let c = cut_xy(&m);
    assert_eq!(c.len(), 8);
    assert!(c.iter().all(|m| m.f == Some(1500.0)));
    assert_eq!(plunges(&m).iter().map(|p| p.1).collect::<Vec<_>>(), vec![Some(200.0), Some(200.0)]);
    assert!(g.lines().any(|l| l == "G0 X10 Y10 F2000"), "{g}");
    // Fixed: a single full circle is detected as XY feed F800 (the page showed 1200).
    assert_eq!(detect(CIRCLE).xy_feed, 800.0);
}

#[test]
fn retract_height() {
    let (_, m, _) = run(SQUARE, &AdjustOptions { retract_height: Some(2.0), ..Default::default() });
    let ups: Vec<f64> = m.iter().filter(|m| m.to.2 > 0.0).map(|m| m.to.2).collect();
    assert!(!ups.is_empty() && ups.iter().all(|z| *z == 2.0));
    let (_, m, a) = run(SQUARE, &AdjustOptions { retract_height: Some(12.0), ..Default::default() });
    assert!(m.iter().filter(|m| m.to.2 > 0.0).all(|m| m.to.2 == 5.0));
    assert_eq!(a.output.diagnostics.with_code("gcode.adjust.clamped").count(), 1);
    let (_, _, a) = run(SQUARE, &AdjustOptions { retract_height: Some(0.0), ..Default::default() });
    assert_eq!(a.summary.bounds.unwrap().max.z, 0.1);
}

#[test]
fn tabs_on_rectangle() {
    let o = AdjustOptions { tabs: Some(TabOptions::default()), ..Default::default() };
    let (_, m, a) = run(RECT, &o);
    assert!(a.output.diagnostics.iter().all(|d| !d.code.starts_with("gcode.tab.")), "{:?}", a.output.diagnostics);
    assert_eq!(a.summary.tabs_added, 4);
    let bridge: Vec<&M> = m
        .iter()
        .filter(|m| m.g == 1 && (m.to.2 + 3.0).abs() < 1e-6 && (m.from.2 + 3.0).abs() < 1e-6)
        .filter(|m| (m.to.0 - m.from.0).hypot(m.to.1 - m.from.1) > 0.0)
        .collect();
    let len = |m: &M| (m.to.0 - m.from.0).hypot(m.to.1 - m.from.1);
    let tabs: Vec<&&M> = bridge.iter().filter(|m| len(m) <= 50.0).collect();
    assert_eq!(bridge.iter().filter(|m| len(m) > 50.0).count(), 4);
    assert_eq!(tabs.len(), 4);
    for t in &tabs {
        assert!((len(t) - 5.0).abs() < 1e-4);
        assert!(t.to.1 == 10.0 || t.to.1 == 110.0);
        for p in [t.from, t.to] {
            for (x, y) in [(10.0, 10.0), (310.0, 10.0), (310.0, 110.0), (10.0, 110.0)] {
                assert!((p.0 - x).hypot(p.1 - y) > 5.0);
            }
        }
    }
    let deep: Vec<M> = cut_xy(&m).into_iter().filter(|m| m.to.2 == -6.0).collect();
    assert!(deep.len() >= 8);
    assert_eq!((deep.last().unwrap().to.0, deep.last().unwrap().to.1), (10.0, 10.0));

    let o = AdjustOptions { tabs: Some(TabOptions { width: 20.0, height: 2.0 }), ..Default::default() };
    let (_, m, _) = run(RECT, &o);
    let t2: Vec<&M> = m.iter().filter(|m| m.g == 1 && m.from.2 == -4.0 && m.to.2 == -4.0 && len(m) > 0.0).collect();
    assert_eq!(t2.len(), 4);
    assert!(t2.iter().all(|t| (len(t) - 8.0).abs() < 1e-4));

    let o = AdjustOptions { tabs: Some(TabOptions { width: 5.0, height: 6.0 }), ..Default::default() };
    let (_, _, a) = run(RECT, &o);
    let msgs: Vec<&str> = a.output.diagnostics.with_code("gcode.tab.too_high").map(|d| d.message.as_str()).collect();
    assert_eq!(msgs.len(), 1);
    assert!(msgs[0].contains("tab height 6 mm >= cutting depth 6.0 mm"), "{}", msgs[0]);
}

#[test]
fn tab_warnings() {
    let small = "; small\nG21\nG90\nG0 Z5\nG0 X20 Y20\nG1 Z-4 F300\nG1 X24 Y20 F800\nG1 X24 Y24\nG1 X20 Y24\nG1 X20 Y20\nG0 Z5\nG0 X0 Y0\nM30\n";
    let (_, m, a) = run(small, &AdjustOptions { tabs: Some(TabOptions::default()), ..Default::default() });
    let msgs: Vec<String> =
        a.output.diagnostics.iter().filter(|d| d.code.starts_with("gcode.tab.")).map(|d| d.message.clone()).collect();
    assert!(msgs.iter().any(|m| m.starts_with("Contour #1 (X20.0 Y20.0): tabs are too close")), "{msgs:?}");
    assert!(msgs.iter().any(|m| m.contains("tabs occupy 63% of the path")), "{msgs:?}");
    assert!(m.iter().any(|m| m.to.2 == -1.0));
    assert_eq!(m.iter().map(|m| m.to.2).fold(f64::MAX, f64::min), -4.0);

    let tiny = "; tiny\nG21\nG90\nG0 Z5\nG0 X20 Y20\nG1 Z-4 F300\nG1 X21 Y20 F800\nG1 X21 Y21\nG1 X20 Y21\nG1 X20 Y20\nG0 Z5\nM30\n";
    let (_, m, a) = run(tiny, &AdjustOptions { tabs: Some(TabOptions::default()), ..Default::default() });
    let d = a.output.diagnostics.with_code("gcode.tab.too_short").next().unwrap();
    assert_eq!(d.message, "Contour #1 (X20.0 Y20.0): path is only 4.0 mm, too short for a 5 mm tab. No tab added");
    assert_eq!(cut_xy(&m).len(), 4);
}

#[test]
fn tabs_on_a_circle_follow_the_arc() {
    let (g, m, a) = run(CIRCLE, &AdjustOptions { tabs: Some(TabOptions::default()), ..Default::default() });
    assert_eq!(a.summary.tabs_added, 2, "{g}");
    // Every arc piece is centred on (30, 30) with radius 20.
    for mv in m.iter().filter(|m| m.g == 2) {
        for p in [mv.from, mv.to] {
            assert!(((p.0 - 30.0).hypot(p.1 - 30.0) - 20.0).abs() < 1e-3, "{g}");
        }
    }
    let p = crate::parse(&g);
    for s in p.segments.iter().filter(|s| s.arc.is_some()) {
        let arc = s.arc.unwrap();
        assert!(arc.center.approx_eq(Point::new(30.0, 30.0), 1e-3), "{g}");
    }
}

#[test]
fn passthrough_and_edge_cases() {
    assert_eq!(adjust("", &AdjustOptions::default()), Err(AdjustError::EmptyInput));
    let (g, _, a) = run("hello world\nthis is not g-code\n", &AdjustOptions::default());
    assert_eq!(g, "G21\nG90\nhello world\nthis is not g-code\n");
    assert!(a.output.diagnostics.with_code("gcode.syntax").count() > 0);
    assert!(a.summary.bounds.is_none());
    assert_eq!(a.summary.detected.layers, 12);
    assert_eq!(a.summary.detected.xy_feed, 1200.0);
    for bad in [
        AdjustOptions { scale: 0.0, ..Default::default() },
        AdjustOptions { scale: f64::NAN, ..Default::default() },
        AdjustOptions { offset_x: f64::INFINITY, ..Default::default() },
        AdjustOptions { feed: Some(FeedAdjust { xy: 0.0, z: 100.0 }), ..Default::default() },
    ] {
        assert!(matches!(adjust(SQUARE, &bad), Err(AdjustError::InvalidOption { .. })));
    }
}

#[test]
fn g91_is_converted_not_dropped() {
    let rel = "; test square 50x50, two layers of 1.5 mm
G21
G90
G0 Z5
G0 X0 Y0
G0 X10 Y10
G91
G1 Z-6.5 F300
G1 X50 F1000
G1 Y50
G1 X-50
G1 Y-50
G1 Z-1.5 F300
G1 X50 F1000
G1 Y50
G1 X-50
G1 Y-50
G90
G0 Z5
G0 X0 Y0
M30
";
    let (g, m, a) = run(rel, &AdjustOptions::default());
    assert!(!g.contains("G91"), "{g}");
    let sig = |ms: &[M]| cut_xy(ms).iter().map(|m| (m.from, m.to)).collect::<Vec<_>>();
    assert_eq!(sig(&m), sig(&sim(SQUARE)));
    assert_eq!(a.output.diagnostics.with_code("gcode.adjust.converted_to_absolute").count(), 1);
}

#[test]
fn laser_power_and_comments_are_kept() {
    let t =
        "G21\nG90\nM03 S0\nG0 X0 Y0\nG1 X10 Y0 F1500 S100 ; first\n; middle\nG1 X10 Y10 S200\nG1 X0 Y10 M5\nM05\nM30\n";
    let (g, m, _) = run(t, &AdjustOptions { offset_x: 5.0, ..Default::default() });
    assert!(g.contains("G1 X15 Y0 F1500 S100 ; first"), "{g}");
    assert!(g.contains("; middle"));
    assert!(g.contains("G1 X15 Y10 S200"));
    assert!(g.contains("M5\nG1 X5 Y10"), "{g}");
    assert!(g.contains("M03 S0"));
    assert_eq!(m.len(), 4);
    // Comments and other commands inside a contour survive too.
    let t = "G0 Z5\nG0 X0 Y0\nG1 Z-1 F100\n; side 1\nG1 X10\nM8\nG1 Y10\nG0 Z5\n";
    let (g, _, _) = run(t, &AdjustOptions::default());
    let pos = |s: &str| g.find(s).unwrap_or_else(|| panic!("{s} missing in {g}"));
    assert!(pos("; side 1") < pos("G1 X10 Y0"));
    assert!(pos("G1 X10 Y0") < pos("M8") && pos("M8") < pos("G1 X10 Y10"));
}

#[test]
fn g92_is_folded() {
    let t = "G0 X10 Y10\nG92 X0 Y0\nG1 X5 Y0 F100\nG0 Z5\n";
    let (g, m, a) = run(t, &AdjustOptions::default());
    assert!(!g.contains("G92"), "{g}");
    assert_eq!(m.last().unwrap().from.0, 15.0);
    assert!(a.output.diagnostics.with_code("gcode.g92_offset").count() == 1);
}
