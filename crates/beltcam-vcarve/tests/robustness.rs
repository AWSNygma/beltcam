//! Degenerate and random input must never panic or hang, and every program must stay between
//! `-depth` and the safe height with only finite numbers.

use beltcam_core::{Path, Point};
use beltcam_vcarve::*;
use proptest::prelude::*;

/// Checks a finished program: finite numbers, Z within `-depth..=safe_z`.
fn check_program(gcode: &str, depth: f64, safe_z: f64) {
    for line in gcode.lines().filter(|l| !l.starts_with(';')) {
        for w in line.split_whitespace().skip(1) {
            let v: f64 = w[1..].parse().unwrap_or_else(|_| panic!("bad number in {line:?}"));
            assert!(v.is_finite(), "{line}");
            if w.starts_with('Z') {
                assert!(v >= -depth - 0.0005 && v <= safe_z + 1e-9, "Z out of range in {line:?} (depth {depth})");
            }
            if w.starts_with('F') {
                assert!(v > 0.0, "{line}");
            }
        }
    }
}

fn run_vcarve(paths: &[Path], job: &VCarveJob) {
    if let Ok(out) = vcarve(paths, job) {
        let depth = job.tool.effective_depth(job.depth).0;
        check_program(&out.gcode, depth, job.safe_z);
    }
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Path {
    Path::closed(vec![Point::new(x0, y0), Point::new(x1, y0), Point::new(x1, y1), Point::new(x0, y1)])
}

#[test]
fn degenerate_paths() {
    let job = VCarveJob { region: CarveRegion::Odd, ..Default::default() };
    let cases: Vec<Vec<Path>> = vec![
        vec![],
        vec![Path::closed(vec![])],
        vec![Path::closed(vec![Point::new(1.0, 1.0)])],
        vec![Path::closed(vec![Point::new(1.0, 1.0); 10])],
        // zero area: collinear, and a rectangle of zero height
        vec![Path::closed(vec![Point::new(0.0, 0.0), Point::new(5.0, 0.0), Point::new(10.0, 0.0)])],
        vec![rect(0.0, 0.0, 10.0, 0.0)],
        vec![rect(0.0, 0.0, 0.0, 0.0)],
        // tiny, huge, far away
        vec![rect(0.0, 0.0, 1e-6, 1e-6)],
        vec![rect(1e8, 1e8, 1e8 + 4.0, 1e8 + 4.0)],
        // self-intersecting bow tie, and two identical overlapping squares
        vec![Path::closed(vec![
            Point::new(0.0, 0.0),
            Point::new(4.0, 4.0),
            Point::new(4.0, 0.0),
            Point::new(0.0, 4.0),
        ])],
        vec![rect(0.0, 0.0, 4.0, 4.0), rect(0.0, 0.0, 4.0, 4.0)],
        // touching loops
        vec![rect(0.0, 0.0, 4.0, 4.0), rect(4.0, 0.0, 8.0, 4.0)],
        // open path only
        vec![Path::open(vec![Point::new(0.0, 0.0), Point::new(10.0, 0.0)])],
        // beyond the coordinate limit (refused)
        vec![rect(0.0, 0.0, 1e300, 1e300)],
    ];
    for paths in &cases {
        for mode in [VCarveMode::MedialAxis, VCarveMode::Line] {
            for flat_bottom in [false, true] {
                for tool in [Tool::default(), Tool::ball_nose(6.0), Tool::flat(3.0)] {
                    run_vcarve(paths, &VCarveJob { mode, flat_bottom, tool, ..job.clone() });
                }
            }
        }
    }
}

/// A 3 m square, larger than any GORDIX table, finishes.
#[test]
fn table_sized_drawing_finishes() {
    let big = vec![rect(-1500.0, -1500.0, 1500.0, 1500.0)];
    let job = VCarveJob { region: CarveRegion::Odd, flat_bottom: true, ..Default::default() };
    let out = vcarve(&big, &job).unwrap();
    check_program(&out.gcode, 3.0, 1.0);
}

/// A 2 km square: the sample count is capped at about 120 000 points, so this finishes in about
/// 0.25 s in release (half a minute in a debug build, hence ignored by default:
/// `cargo test --release -p beltcam-vcarve -- --ignored`).
#[test]
#[ignore]
fn huge_drawing_finishes() {
    let huge = vec![rect(-1e6, -1e6, 1e6, 1e6)];
    let job = VCarveJob { region: CarveRegion::Odd, ..Default::default() };
    assert!(matches!(vcarve(&huge, &job), Err(VCarveError::TooWide { .. })));
    let out = vcarve(&huge, &VCarveJob { flat_bottom: true, ..job }).unwrap();
    check_program(&out.gcode, 3.0, 1.0);
}

#[test]
fn out_of_range_is_refused() {
    let r = vec![rect(0.0, 0.0, 2e9, 1.0)];
    assert!(matches!(vcarve(&r, &VCarveJob::default()), Err(VCarveError::OutOfRange(_))));
    let img = image::GrayImage::new(2, 2);
    let job = ReliefJob { center: Point::new(1e12, 0.0), ..Default::default() };
    assert!(matches!(relief(&img, &job), Err(VCarveError::OutOfRange(_))));
}

#[test]
fn edge_settings() {
    let slot = vec![rect(-50.0, -50.0, 50.0, 50.0), rect(-30.0, -2.0, 30.0, 2.0)];
    for res in [0.0, -1.0, 0.001, 0.01, 0.05, 5.0, 100.0, f64::NAN, f64::INFINITY] {
        let job = VCarveJob { resolution: res, ..Default::default() };
        let out = vcarve(&slot, &job).unwrap_or_else(|e| panic!("res {res}: {e}"));
        check_program(&out.gcode, 3.0, 1.0);
    }
    for feed in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(matches!(vcarve(&slot, &VCarveJob { feed, ..Default::default() }), Err(VCarveError::BadFeed(_))));
        assert!(matches!(
            vcarve(&slot, &VCarveJob { plunge_feed: feed, ..Default::default() }),
            Err(VCarveError::BadFeed(_))
        ));
    }
    for depth in [0.0, -1.0, f64::NAN] {
        assert!(matches!(vcarve(&slot, &VCarveJob { depth, ..Default::default() }), Err(VCarveError::BadDepth(_))));
    }
    for safe_z in [0.0, -1.0, f64::NAN] {
        assert!(matches!(vcarve(&slot, &VCarveJob { safe_z, ..Default::default() }), Err(VCarveError::BadSafeZ(_))));
    }
    for smoothing in [0.0, -1.0, 100.0, f64::NAN] {
        assert!(vcarve(&slot, &VCarveJob { smoothing, ..Default::default() }).is_ok());
    }
    // depth deeper than the cone is limited and reported
    let out = vcarve(&slot, &VCarveJob { depth: 50.0, ..Default::default() }).unwrap();
    assert_eq!(out.diagnostics.with_code("vcarve.depth.limited_by_tool").count(), 1);
}

#[test]
fn relief_edge_input() {
    let img = image::GrayImage::from_fn(7, 3, |x, y| image::Luma([((x * 37 + y * 91) % 256) as u8]));
    for angle in [0.0, 45.0, 90.0, 135.0, 180.0, -30.0, 359.0] {
        for stepover in [0.0, -1.0, f64::NAN, 0.1, 1.8, 100.0] {
            for tool in [Tool::default(), Tool::ball_nose(6.0), Tool::flat(2.0), Tool::ball_nose(0.05)] {
                let job = ReliefJob { angle_deg: angle, stepover, tool, width: 10.0, ..Default::default() };
                match relief(&img, &job) {
                    Ok(out) => check_program(&out.gcode, tool.effective_depth(3.0).0, 1.0),
                    Err(e) => panic!("angle {angle} stepover {stepover}: {e}"),
                }
            }
        }
    }
    let one = image::GrayImage::from_pixel(1, 1, image::Luma([0]));
    let out = relief(&one, &ReliefJob { width: 0.3, ..Default::default() }).unwrap();
    check_program(&out.gcode, 3.0, 1.0);
    for (w, h) in [(0.0, None), (-1.0, None), (f64::NAN, None), (10.0, Some(0.0)), (10.0, Some(f64::INFINITY))] {
        assert!(matches!(
            relief(&img, &ReliefJob { width: w, height: h, ..Default::default() }),
            Err(VCarveError::BadSize { .. })
        ));
    }
    // too much work is refused instead of hanging
    let huge = ReliefJob { width: 1e6, resolution: 0.05, stepover: 0.1, ..Default::default() };
    assert!(matches!(relief(&img, &huge), Err(VCarveError::TooLarge { .. })));
}

fn arb_polygon() -> impl Strategy<Value = Path> {
    (prop::collection::vec((-30.0f64..30.0, -30.0f64..30.0), 0..24), any::<bool>())
        .prop_map(|(pts, closed)| Path::new(pts.into_iter().map(|(x, y)| Point::new(x, y)).collect(), closed))
}

fn arb_tool() -> impl Strategy<Value = Tool> {
    (0u8..3, 0.1f64..12.0, 5.0f64..175.0).prop_map(|(k, d, a)| match k {
        0 => Tool::vbit(d, a),
        1 => Tool::ball_nose(d),
        _ => Tool::flat(d),
    })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 96, ..ProptestConfig::default() })]

    #[test]
    fn random_vcarve_never_panics(
        paths in prop::collection::vec(arb_polygon(), 0..4),
        tool in arb_tool(),
        depth in 0.01f64..10.0,
        res in prop_oneof![Just(0.0), Just(0.01), 0.05f64..2.0],
        line in any::<bool>(),
        odd in any::<bool>(),
        flat_bottom in any::<bool>(),
    ) {
        let job = VCarveJob {
            mode: if line { VCarveMode::Line } else { VCarveMode::MedialAxis },
            region: if odd { CarveRegion::Odd } else { CarveRegion::Even },
            tool, depth, resolution: res, flat_bottom, ..Default::default()
        };
        run_vcarve(&paths, &job);
    }

    #[test]
    fn random_relief_never_panics(
        w in 1u32..12, h in 1u32..12, seed in any::<u32>(),
        width in 0.5f64..30.0, angle in 0.0f64..360.0, stepover in 0.05f64..10.0,
        tool in arb_tool(), relief_mode in any::<bool>(),
    ) {
        let img = image::GrayImage::from_fn(w, h, |x, y| image::Luma([((x.wrapping_mul(2654435761) ^ y.wrapping_mul(40503) ^ seed) % 256) as u8]));
        let job = ReliefJob {
            tool, width, angle_deg: angle, stepover, resolution: 0.25,
            mode: if relief_mode { ReliefMode::Relief } else { ReliefMode::Intaglio }, ..Default::default()
        };
        if let Ok(out) = relief(&img, &job) {
            check_program(&out.gcode, tool.effective_depth(3.0).0, 1.0);
        }
    }
}
