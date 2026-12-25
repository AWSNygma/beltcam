//! Malformed input never panics or hangs, and large files take time linear in their size.

use beltcam_gcode::{
    AdjustOptions, DepthAdjust, FeedAdjust, LintContext, TabOptions, adjust_report, estimate, estimate_parsed, lint,
    parse,
};
use proptest::prelude::*;
use std::time::Instant;

fn gcode_line() -> impl Strategy<Value = String> {
    let word = (
        prop::sample::select(vec!['G', 'M', 'X', 'Y', 'Z', 'I', 'J', 'R', 'F', 'S', 'N', 'E', 'g', 'x', 'P', 'K']),
        prop_oneof![
            (-500.0f64..500.0).prop_map(|v| format!("{v:.3}")),
            prop::sample::select(vec![
                "0", "1", "2", "3", "4", "17", "18", "20", "21", "28", "90", "91", "92", "90.1", "92.1", "30", "5", ""
            ])
            .prop_map(String::from),
            Just("1e999".to_string()),
            Just("-0".to_string()),
            Just("99999999999999999999".to_string()),
        ],
    )
        .prop_map(|(l, v)| format!("{l}{v}"));
    prop_oneof![
        8 => prop::collection::vec(word, 0..6).prop_map(|w| w.join(" ")),
        1 => Just("(unclosed comment".to_string()),
        1 => Just("; comment".to_string()),
        1 => "[ -~é]{0,20}".prop_map(|s| s),
        1 => Just("G2 X10 Y0 R0.001".to_string()),
        1 => Just("G3 I0 J0".to_string()),
    ]
}

fn options() -> impl Strategy<Value = AdjustOptions> {
    (
        prop_oneof![Just(1.0), -3.0f64..3.0],
        prop::option::of(0.1f64..3.0),
        -100.0f64..100.0,
        -720.0f64..720.0,
        any::<bool>(),
        prop_oneof![Just(0.1), 0.0f64..50.0],
        prop::option::of((0.0f64..40.0, 0u32..12)),
        prop::option::of((1.0f64..3000.0, 1.0f64..1000.0)),
        prop::option::of(-10.0f64..20.0),
        prop::option::of((0.0f64..30.0, 0.0f64..10.0)),
        any::<bool>(),
    )
        .prop_map(|(scale, sy, off, rot, center, res, depth, feed, retract, tabs, flatten)| AdjustOptions {
            scale: if scale == 0.0 { 1.0 } else { scale },
            scale_y: sy,
            offset_x: off,
            offset_y: -off,
            rotation_deg: rot,
            auto_center: center,
            resolution: res,
            depth: depth.map(|(target_depth, layers)| DepthAdjust { target_depth, layers }),
            feed: feed.map(|(xy, z)| FeedAdjust { xy, z }),
            retract_height: retract,
            tabs: tabs.map(|(width, height)| TabOptions { width, height }),
            flatten_arcs: flatten,
            ..Default::default()
        })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 200, max_shrink_iters: 200, ..ProptestConfig::default() })]

    #[test]
    fn nothing_panics(lines in prop::collection::vec(gcode_line(), 0..40), opts in options()) {
        let text = lines.join("\n");
        let p = parse(&text);
        let _ = lint(&p, &LintContext::default());
        let _ = estimate(&p.toolpath, &Default::default());
        let _ = estimate_parsed(&p, &Default::default());
        if let Ok(a) = adjust_report(&text, &opts) {
            // Whatever comes out reads back without errors from bad numbers.
            let back = parse(&a.output.gcode);
            prop_assert!(back.toolpath.moves.iter().all(|m| m.to.x.is_finite() && m.to.y.is_finite() && m.to.z.is_finite()));
            prop_assert!(!a.output.gcode.contains("NaN") && !a.output.gcode.contains("inf"));
        }
    }

    #[test]
    fn plausible_programs_round_trip(n in 1usize..30, depth in 0.5f64..10.0, layers in 1u32..6) {
        let mut t = String::from("G21\nG90\nG0 Z5\nG0 X0 Y0\nG1 Z-1 F300\n");
        for k in 0..n {
            t += &format!("G1 X{} Y{} F1000\n", (k as f64 * 7.3).sin() * 50.0, (k as f64 * 3.1).cos() * 50.0);
        }
        t += "G0 Z5\nM30\n";
        let o = AdjustOptions { depth: Some(DepthAdjust { target_depth: depth, layers }), ..Default::default() };
        let a = adjust_report(&t, &o).unwrap();
        let z = parse(&a.output.gcode).toolpath.z_range().unwrap();
        prop_assert!((z.0 + depth).abs() < 1e-3, "deepest {} for depth {}", z.0, depth);
    }
}

fn big_file(lines: usize) -> String {
    let mut t = String::with_capacity(lines * 24);
    t += "G21\nG90\nG0 Z5\nG0 X0 Y0\nG1 Z-1 F300\n";
    for k in 0..lines {
        match k % 4 {
            0 => t += &format!("G1 X{:.3} Y{:.3} F1200 E1\n", k as f64 * 0.01, (k % 100) as f64),
            1 => t += &format!("G2 X{:.3} Y{:.3} I1 J0\n", k as f64 * 0.01 + 2.0, (k % 100) as f64),
            2 => t += "; comment\n",
            _ => t += &format!("Y{:.3}\n", (k % 37) as f64),
        }
    }
    t += "G0 Z5\nM30\n";
    t
}

#[test]
fn large_files_are_linear() {
    let time = |n: usize| {
        let t = big_file(n);
        let start = Instant::now();
        let p = parse(&t);
        let _ = lint(&p, &LintContext::default());
        let a = adjust_report(&t, &AdjustOptions { tabs: Some(TabOptions::default()), ..Default::default() }).unwrap();
        // Repeated problems are reported once with a count.
        assert!(p.diagnostics.len() < 10, "{:?}", p.diagnostics);
        assert!(!a.output.gcode.is_empty());
        start.elapsed().as_secs_f64()
    };
    let small = time(20_000).max(1e-3);
    let large = time(80_000);
    // Linear growth gives a ratio near 4; quadratic would be near 16.
    assert!(large / small < 9.0, "20k lines {small:.3}s, 80k lines {large:.3}s");
}

#[test]
fn zero_and_huge_layer_counts_terminate() {
    let t = "G0 Z5\nG0 X0 Y0\nG1 Z-1 F300\nG1 X10 F1000\nG0 Z5\n";
    for layers in [0, 1, u32::MAX] {
        let o = AdjustOptions { depth: Some(DepthAdjust { target_depth: 3.0, layers }), ..Default::default() };
        let a = adjust_report(t, &o).unwrap();
        assert!(parse(&a.output.gcode).toolpath.moves.len() <= 4 * 1000 + 10);
    }
}
