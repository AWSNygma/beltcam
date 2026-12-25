//! Tests of `generate` and `estimate_like_original` on hand-built drawings.

use super::*;
use beltcam_core::{Drawing, DrawingPath, Path, Point};

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Path {
    Path::closed(vec![Point::new(x0, y0), Point::new(x1, y0), Point::new(x1, y1), Point::new(x0, y1)])
}

fn parts_of(paths: Vec<Path>) -> Vec<Part> {
    build_parts(&Drawing {
        paths: paths.into_iter().map(|path| DrawingPath { path, ..Default::default() }).collect(),
        ..Default::default()
    })
}

fn job_of(ops: &[Operation], s: CutSettings) -> CutJob {
    CutJob { parts: ops.iter().map(|&op| PartJob::with(op, s.clone())).collect(), ..Default::default() }
}

/// (G-word, x, y, z, f) after each motion line; laser state per line.
fn moves(gcode: &str) -> Vec<(String, f64, f64, f64, f64, bool)> {
    let (mut x, mut y, mut z, mut f, mut on) = (0.0, 0.0, 2.0, 0.0, false);
    let mut out = Vec::new();
    for l in gcode.lines() {
        if l.starts_with("M03") {
            on = true;
        } else if l.starts_with("M05") {
            on = false;
        } else if l.starts_with("G0 ") || l.starts_with("G1 ") {
            let mut it = l.split_whitespace();
            let g = it.next().unwrap_or_default().to_string();
            for w in it {
                let v: f64 = w[1..].parse().unwrap();
                assert!(v.is_finite());
                match &w[..1] {
                    "X" => x = v,
                    "Y" => y = v,
                    "Z" => z = v,
                    "F" => f = v,
                    _ => panic!("{w}"),
                }
            }
            out.push((g, x, y, z, f, on));
        }
    }
    out
}

#[test]
fn header_and_footer_match_gordix_studio() {
    let p = parts_of(vec![rect(-50., -25., 50., 25.)]);
    let out = generate(&p, &job_of(&[Operation::Outside], CutSettings::default())).unwrap();
    let lines: Vec<&str> = out.gcode.lines().collect();
    assert_eq!(&lines[..4], &["; CNC V4.0", "G21", "G90", "G0 X0 Y0 F2000"]);
    assert_eq!(lines[lines.len() - 2..], ["G0 Z2.000", "G0 X0 Y0"]);
    assert_eq!(lines[4], "G0 X50.025 Y-28.175");
    assert_eq!(lines[5], "G1 Z-1.000 F300");
    // only the commands GORDIX Studio emits
    for l in &lines {
        assert!(
            l.starts_with("; ") || ["G21", "G90"].contains(l) || l.starts_with("G0 ") || l.starts_with("G1 "),
            "unexpected line {l}"
        );
    }
}

#[test]
fn step_down_zero_or_nan_is_an_error_not_a_hang() {
    let p = parts_of(vec![rect(0., 0., 10., 10.)]);
    for step in [0.0, -1.0, f64::NAN] {
        let s = CutSettings { step_down: step, ..Default::default() };
        let e = generate(&p, &job_of(&[Operation::Outside], s)).unwrap_err();
        assert!(matches!(e, CutError::InvalidSetting { field: "step_down", .. }), "{e}");
    }
    let s = CutSettings { step_down: 1e-6, ..Default::default() };
    assert!(matches!(generate(&p, &job_of(&[Operation::Outside], s)), Err(CutError::TooManyPasses { .. })));
}

#[test]
fn empty_feed_or_tool_is_an_error() {
    let p = parts_of(vec![rect(0., 0., 10., 10.)]);
    let s = CutSettings { feed: f64::NAN, ..Default::default() };
    let e = generate(&p, &job_of(&[Operation::Laser], s)).unwrap_err();
    assert_eq!(e.to_string(), "part 1: feed = NaN is invalid: not a number");
    let s = CutSettings { tool_diameter: f64::NAN, ..Default::default() };
    assert!(generate(&p, &job_of(&[Operation::Inside], s)).is_err());
}

#[test]
fn zero_width_drawing_is_cut_along_the_line() {
    let line = Path::open(vec![Point::new(0., -20.), Point::new(0., 20.)]);
    let p = parts_of(vec![line]);
    assert_eq!(p[0].kind, PartKind::Open);
    let out = generate(&p, &job_of(&[Operation::Outside], CutSettings::default())).unwrap();
    assert_eq!(out.diagnostics.with_code("cut.open_path.centre_line").count(), 1);
    let m = moves(&out.gcode);
    let cuts: Vec<_> = m.iter().filter(|m| m.0 == "G1" && m.3 < 0.0).collect();
    assert!(cuts.iter().all(|m| m.1 == 0.0));
    assert!(cuts.iter().any(|m| m.2 == 20.0) && cuts.iter().any(|m| m.2 == -20.0));
    // laser works too
    let out = generate(&p, &job_of(&[Operation::Laser], CutSettings::default())).unwrap();
    assert!(out.gcode.contains("G1 X0.000 Y20.000 F1000"));
}

#[test]
fn laser_reaches_z_before_m03_and_never_moves_z_while_on() {
    let p = parts_of(vec![rect(-50., -25., 50., 25.), rect(-10., -10., 10., 10.)]);
    let out = generate(&p, &job_of(&[Operation::Laser, Operation::Laser], CutSettings::default())).unwrap();
    let lines: Vec<&str> = out.gcode.lines().collect();
    let on = lines.iter().position(|l| l.starts_with("M03")).unwrap();
    assert_eq!(lines[on - 1], "G0 Z0.000");
    assert_eq!(lines.iter().filter(|l| l.contains('Z')).count(), 1);
    assert_eq!(lines.iter().filter(|l| **l == "M03 S255").count(), 2);
    assert_eq!(lines.iter().filter(|l| **l == "M05").count(), 2);
    for m in moves(&out.gcode).windows(2) {
        if m[1].5 {
            assert_eq!(m[0].3, m[1].3);
        }
    }
    // the inner square goes first (deeper), and no move is burned between the two squares
    assert_eq!(lines[4], "G0 X-10.000 Y-10.000");

    // no laser Z at all, custom power and S max
    let mut j = job_of(&[Operation::Laser, Operation::None], CutSettings { laser_power: 128.0, ..Default::default() });
    j.laser_z = None;
    j.laser_s_max = 200.0;
    let out = generate(&p, &j).unwrap();
    assert!(!out.gcode.contains('Z'));
    assert!(out.gcode.contains("M03 S128"));
    j.parts[0].settings.laser_power = 220.0;
    assert!(generate(&p, &j).is_err());
}

#[test]
fn laser_switches_off_between_close_paths() {
    // the second square starts 8.2 mm from where the first ends: the page (d = 6.35 by
    // default, 1.5 x d = 9.5 mm) would keep the laser on and burn the link
    let p = parts_of(vec![rect(0., 0., 10., 10.), rect(-8., -2., -3., 3.)]);
    let out = generate(&p, &job_of(&[Operation::Laser, Operation::Laser], CutSettings::default())).unwrap();
    let lines: Vec<&str> = out.gcode.lines().collect();
    let off = lines.iter().position(|l| *l == "M05").unwrap();
    assert_eq!(lines[off + 1], "G0 X-8.000 Y-2.000");
    assert_eq!(lines[off + 2], "M03 S255");
}

#[test]
fn configurable_safe_z() {
    let p = parts_of(vec![rect(0., 0., 30., 20.)]);
    let mut j = job_of(&[Operation::Outside], CutSettings::default());
    j.safe_z = 5.0;
    let out = generate(&p, &j).unwrap();
    assert!(out.gcode.contains("G0 Z5.000"));
    assert!(!out.gcode.contains("G0 Z2.000"));
}

#[test]
fn machining_order_laser_pocket_inner_outer_deepest_first() {
    let p = parts_of(vec![
        rect(-50., -30., 50., 30.),  // plate
        rect(-40., -20., -10., 20.), // hole
        rect(-30., -10., -20., 10.), // loose part in the hole
        rect(10., -10., 30., 10.),   // pocket
        rect(35., -5., 45., 5.),     // laser
    ]);
    let ops = [Operation::Outside, Operation::Inside, Operation::Outside, Operation::Pocket, Operation::Laser];
    let s = CutSettings { tool_diameter: 3.0, depth: 1.0, ..Default::default() };
    let out = generate(&p, &job_of(&ops, s)).unwrap();
    let travels: Vec<(f64, f64)> =
        moves(&out.gcode).iter().filter(|m| m.0 == "G0" && !(m.1 == 0.0 && m.2 == 0.0)).map(|m| (m.1, m.2)).collect();
    let first_in = |b: Bounds| travels.iter().position(|&(x, y)| b.contains(Point::new(x, y))).unwrap();
    let laser = first_in(rect(34., -6., 46., 6.).bounds());
    let pocket = first_in(rect(11., -9., 29., 9.).bounds());
    let loose = first_in(rect(-32., -12., -18., 12.).bounds());
    let hole = first_in(rect(-39., -19., -11., 19.).bounds());
    let plate = first_in(rect(-52., -32., 52., 32.).bounds().expanded(0.0));
    assert!(laser < pocket && pocket < hole && hole < loose, "{laser} {pocket} {hole} {loose}");
    // outer: the loose part (depth 2) before the plate (depth 0)
    let plate_outer = travels.iter().position(|&(x, y)| x.abs() > 50.0 || y.abs() > 30.0).unwrap();
    assert!(loose < plate_outer && plate <= plate_outer);
}

use beltcam_core::Bounds;

#[test]
fn pocket_retracts_between_paths_by_default() {
    let p = parts_of(vec![rect(0., 0., 40., 30.)]);
    let s = CutSettings { tool_diameter: 6.0, depth: 1.0, ..Default::default() };
    let out = generate(&p, &job_of(&[Operation::Pocket], s.clone())).unwrap();
    let m = moves(&out.gcode);
    // every move at depth is either along a scan line (horizontal) or the contour
    for w in m.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        if b.0 == "G1" && b.3 < 0.0 && a.3 < 0.0 && (a.2 - b.2).abs() > 1e-9 && (a.1 - b.1).abs() < 1e-9 {
            // vertical at depth: only on the contour (x = 3 or 37)
            assert!((a.1 - 3.0).abs() < 1e-6 || (a.1 - 37.0).abs() < 1e-6, "link at depth {a:?} -> {b:?}");
        }
    }
    let retracts = out.gcode.lines().filter(|l| *l == "G0 Z2.000").count();
    assert_eq!(retracts, 9, "8 scan lines + contour");

    // stay-down: the 3 mm zig-zag links lie on cleared material
    let mut j = job_of(&[Operation::Pocket], s);
    j.stay_down_links = true;
    let out = generate(&p, &j).unwrap();
    assert_eq!(out.gcode.lines().filter(|l| *l == "G0 Z2.000").count(), 2);
}

#[test]
fn stay_down_never_links_two_separate_pocket_regions() {
    // two pockets 2 mm apart in one group: the page would stay down (start within 1.5 x D)
    // and cut through the wall between them
    let p = parts_of(vec![rect(0., 0., 20., 20.), rect(22., 0., 42., 20.)]);
    let s = CutSettings { tool_diameter: 6.0, depth: 1.0, ..Default::default() };
    let mut j = job_of(&[Operation::Pocket, Operation::Pocket], s);
    j.stay_down_links = true;
    let out = generate(&p, &j).unwrap();
    for w in moves(&out.gcode).windows(2) {
        let (a, b) = (&w[0], &w[1]);
        if b.0 == "G1" && b.3 < 0.0 && a.3 < 0.0 {
            let crosses_wall = (a.1 <= 20.0 && b.1 >= 22.0) || (b.1 <= 20.0 && a.1 >= 22.0);
            assert!(!crosses_wall, "cut through the wall: {a:?} -> {b:?}");
        }
    }
}

#[test]
fn tabs_only_below_tab_top_with_plunge_feed_verticals() {
    let p = parts_of(vec![rect(-50., -25., 50., 25.)]);
    let s = CutSettings {
        depth: 6.0,
        step_down: 2.0,
        use_tabs: true,
        tab_width: 5.0,
        tab_height: 2.0,
        plunge_feed: 250.0,
        ..Default::default()
    };
    let out = generate(&p, &job_of(&[Operation::Outside], s)).unwrap();
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    let m = moves(&out.gcode);
    let rises: Vec<_> = m
        .windows(2)
        .filter(|w| w[1].0 == "G1" && w[1].3 > w[0].3 && w[1].1 == w[0].1 && w[1].2 == w[0].2 && w[0].3 < 0.0)
        .collect();
    assert_eq!(rises.len(), 3);
    for r in &rises {
        assert_eq!((r[0].3, r[1].3, r[1].4), (-6.0, -4.0, 250.0));
    }
    assert!(m.iter().all(|m| m.3 >= -6.0));
}

#[test]
fn tab_warnings_are_diagnostics() {
    // d8 hole: inner offset 0.825 mm radius is too short for a tab; too-high tabs
    let n = 72;
    let circle = |cx: f64, r: f64| {
        Path::closed(
            (0..n)
                .map(|k| {
                    Point::new(
                        cx + r * (k as f64 / n as f64 * std::f64::consts::TAU).cos(),
                        r * (k as f64 / n as f64 * std::f64::consts::TAU).sin(),
                    )
                })
                .collect(),
        )
    };
    let p = parts_of(vec![circle(0.0, 4.0), rect(20., -20., 60., 20.)]);
    let s = CutSettings { use_tabs: true, tab_height: 6.0, depth: 3.0, ..Default::default() };
    let out = generate(&p, &job_of(&[Operation::Inside, Operation::Outside], s)).unwrap();
    assert_eq!(out.diagnostics.with_code("cut.tab.short").count(), 1);
    assert_eq!(out.diagnostics.with_code("cut.tab.too_high").count(), 1);
    let d = out.diagnostics.with_code("cut.tab.too_high").next().unwrap();
    assert_eq!(
        d.message,
        "Part #2: tab height 6 mm >= cutting depth 3 mm, tab reaches the material surface (not cut through)"
    );
}

#[test]
fn tool_too_big_is_reported() {
    let p = parts_of(vec![rect(0., 0., 4., 4.), rect(10., 0., 14., 4.)]);
    let out = generate(&p, &job_of(&[Operation::Inside, Operation::Outside], CutSettings::default())).unwrap();
    assert_eq!(out.diagnostics.with_code("cut.offset.empty").count(), 1);
    let e = generate(&p[..1], &job_of(&[Operation::Pocket], CutSettings::default())).unwrap_err();
    assert_eq!(e, CutError::NothingToCut);
}

#[test]
fn nothing_to_cut_and_job_length() {
    let p = parts_of(vec![rect(0., 0., 10., 10.)]);
    assert_eq!(generate(&p, &CutJob::default()).unwrap_err(), CutError::NothingToCut);
    assert!(matches!(
        generate(&p, &job_of(&[Operation::Laser, Operation::Laser], CutSettings::default())),
        Err(CutError::JobLength { .. })
    ));
    assert_eq!(generate(&[], &CutJob::default()).unwrap_err(), CutError::NothingToCut);
}

#[test]
fn open_paths_are_not_pocketed() {
    let p = parts_of(vec![
        Path::open(vec![Point::new(0., 0.), Point::new(10., 0.), Point::new(10., 10.)]),
        rect(20., 0., 40., 20.),
    ]);
    let out = generate(&p, &job_of(&[Operation::Pocket, Operation::Pocket], CutSettings::default())).unwrap();
    assert_eq!(out.diagnostics.with_code("cut.pocket.open_path").count(), 1);
}

#[test]
fn estimate_matches_the_page_for_a_laser_rectangle() {
    // CNC.html test: G0 to (-50,-25) 55.90 mm @2000, cut 300 mm @1000, G0 home -> 21.4 s
    let p = parts_of(vec![rect(-50., -25., 50., 25.)]);
    let t = estimate_like_original(&p, &job_of(&[Operation::Laser], CutSettings::default())).unwrap();
    assert!((t - (2.0 * 55.9017 / 2000.0 * 60.0 + 18.0)).abs() < 0.01, "{t}");
    assert_eq!(format_hms(t), "00:00:21");
    assert_eq!(format_hms(3725.9), "01:02:05");
    assert_eq!(format_hms(f64::NAN), "00:00:00");
}

#[test]
fn feed_and_depth_above_machine_limits_warn() {
    let p = parts_of(vec![rect(0., 0., 10., 10.)]);
    let s = CutSettings { feed: 2500.0, depth: 31.0, step_down: 5.0, ..Default::default() };
    let out = generate(&p, &job_of(&[Operation::Outside], s)).unwrap();
    assert_eq!(out.diagnostics.with_code("cut.feed.above_machine_max").count(), 1);
    assert_eq!(out.diagnostics.with_code("cut.depth.above_machine_max").count(), 1);
}

#[test]
fn huge_programs_are_rejected_not_built() {
    // 1 m square pocket, 0.5 mm tool at 90 % overlap, 0.05 mm steps: billions of moves
    let p = parts_of(vec![rect(0., 0., 1000., 1000.)]);
    let s = CutSettings { tool_diameter: 0.5, overlap: 0.9, depth: 10.0, step_down: 0.05, ..Default::default() };
    assert!(matches!(generate(&p, &job_of(&[Operation::Pocket], s)), Err(CutError::TooLarge { .. })));
}

#[test]
fn bad_geometry_is_rejected() {
    let mut p = parts_of(vec![rect(0., 0., 10., 10.)]);
    p[0].path.points[0].x = 1e9;
    assert_eq!(
        generate(&p, &job_of(&[Operation::Laser], CutSettings::default())).unwrap_err(),
        CutError::BadGeometry { part: 1 }
    );
}

mod prop {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #![proptest_config(ProptestConfig { cases: 48, ..ProptestConfig::default() })]

        /// Any rectangle, operation and settings: no panic, finite numbers, never deeper than
        /// the depth, and always back at safe Z before travelling.
        #[test]
        fn never_panics_or_goes_too_deep(
            w in 0.0f64..200.0, h in 0.0f64..200.0,
            d in 0.1f64..20.0, depth in 0.1f64..10.0, step in 0.05f64..12.0,
            overlap in -1.0f64..2.0, tabs in any::<bool>(), tab_w in 0.0f64..20.0,
            op in 0usize..4, stay in any::<bool>(),
        ) {
            let ops = [Operation::Laser, Operation::Outside, Operation::Inside, Operation::Pocket];
            let p = parts_of(vec![rect(-w / 2.0, -h / 2.0, w / 2.0, h / 2.0), rect(-w / 4.0, -h / 4.0, w / 4.0, h / 4.0)]);
            let s = CutSettings { tool_diameter: d, depth, step_down: step, overlap, use_tabs: tabs, tab_width: tab_w, ..Default::default() };
            let mut j = job_of(&[ops[op], ops[op]], s);
            j.stay_down_links = stay;
            match generate(&p, &j) {
                Ok(out) => {
                    let m = moves(&out.gcode);
                    for w in m.windows(2) {
                        prop_assert!(w[1].3 >= -depth - 1e-3);
                        if w[1].0 == "G0" && (w[1].1 != w[0].1 || w[1].2 != w[0].2) && ops[op] != Operation::Laser {
                            prop_assert!(w[0].3 > 0.0, "rapid at depth");
                        }
                    }
                }
                Err(e) => prop_assert!(matches!(e, CutError::NothingToCut | CutError::TooLarge { .. }), "{e}"),
            }
        }
    }
}
