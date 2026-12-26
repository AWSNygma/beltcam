//! `beltcam adjust` end to end.

mod common;
use common::*;

const RECT: &str = "gcodetrans/rect_300x100.gcode";

#[test]
fn transform_with_the_original_file_name() {
    let dir = tempdir("adj-transform");
    let r = run(&dir, &["adjust", &fixture(RECT), "--scale", "2", "--rotate", "90", "--auto-center"]);
    assert_eq!(r.code, Some(0), "{}", r.all());
    assert!(r.stdout.contains("wrote rect_300x100_re.gcode"), "{}", r.stdout);
    let b = toolpath(&read(dir.join("rect_300x100_re.gcode"))).work_bounds();
    assert!(approx(b.width(), 200.0, 0.01) && approx(b.height(), 600.0, 0.01), "{b:?}");
    assert!(approx(b.center().x, 0.0, 0.01) && approx(b.center().y, 0.0, 0.01), "{b:?}");

    let r = run(
        &dir,
        &["adjust", &fixture(RECT), "--offset-x", "-10", "--offset-y", "-10", "--scale-y", "0.5", "-o", "o.gcode"],
    );
    assert_eq!(r.code, Some(0), "{}", r.all());
    let b = toolpath(&read(dir.join("o.gcode"))).work_bounds();
    assert!(approx(b.min.x, 0.0, 0.01) && approx(b.height(), 50.0, 0.01), "{b:?}");
}

#[test]
fn depth_layers_feeds_retract() {
    let dir = tempdir("adj-depth");
    let r = run(
        &dir,
        &[
            "--json",
            "adjust",
            &fixture(RECT),
            "--depth",
            "9",
            "--layers",
            "3",
            "--feed-xy",
            "1800",
            "--retract",
            "10",
            "-o",
            "d.gcode",
        ],
    );
    assert_eq!(r.code, Some(0), "{}", r.all());
    let codes = r.codes();
    assert!(codes.contains(&"gcode.adjust.clamped".to_string()), "retract 10 is clamped to 5: {codes:?}");
    let j = r.json();
    assert_eq!(j["details"]["adjust"]["detected"]["layers"], 2);
    let g = read(dir.join("d.gcode"));
    let tp = toolpath(&g);
    assert_eq!(tp.z_range(), Some((-9.0, 5.0)));
    for z in [-3.0, -6.0, -9.0] {
        assert!(tp.moves.iter().any(|m| m.is_cutting() && approx(m.to.z, z, 1e-6)), "layer {z}");
    }
    assert!(g.contains("F1800"), "{g}");
    assert!(g.contains("F300"), "plunge feed kept from the file: {g}");

    // Layers alone keep the detected depth.
    let r = run(&dir, &["adjust", &fixture(RECT), "--layers", "6", "-o", "l.gcode"]);
    assert_eq!(r.code, Some(0), "{}", r.all());
    let tp = toolpath(&read(dir.join("l.gcode")));
    assert_eq!(tp.z_range().unwrap().0, -6.0);
    assert!(tp.moves.iter().any(|m| m.is_cutting() && approx(m.to.z, -1.0, 1e-6)));
}

#[test]
fn tabs_and_resolution() {
    let dir = tempdir("adj-tabs");
    let r = run(&dir, &["--json", "adjust", &fixture(RECT), "--tab-width", "6", "-o", "t.gcode"]);
    assert_eq!(r.code, Some(0), "{}", r.all());
    assert_eq!(r.json()["details"]["adjust"]["tabs_added"], 4);
    let r =
        run(&dir, &["--json", "adjust", &fixture("gcodetrans/fine_steps.gcode"), "--resolution", "1", "-o", "r.gcode"]);
    assert_eq!(r.code, Some(0), "{}", r.all());
    let fine = toolpath(&read(fixture("gcodetrans/fine_steps.gcode"))).moves.len();
    assert!(toolpath(&read(dir.join("r.gcode"))).moves.len() < fine);
}

fn has_arcs(g: &str) -> bool {
    g.lines().any(|l| matches!(l.split_whitespace().next(), Some("G2" | "G3" | "G02" | "G03")))
}

#[test]
fn arcs_kept_or_flattened() {
    let dir = tempdir("adj-arcs");
    let c = fixture("gcodetrans/circle_ij.nc");
    let r = run(&dir, &["adjust", &c, "-o", "a.gcode"]);
    assert_eq!(r.code, Some(0), "{}", r.all());
    assert!(has_arcs(&read(dir.join("a.gcode"))));
    let r = run(&dir, &["adjust", &c, "--flatten-arcs", "--arc-tolerance", "0.05", "-o", "b.gcode"]);
    assert_eq!(r.code, Some(0), "{}", r.all());
    assert!(!has_arcs(&read(dir.join("b.gcode"))));
}

#[test]
fn settings_file() {
    let dir = tempdir("adj-settings");
    let s = write(&dir, "a.json", r#"{"scale": 0.5, "depth": {"target_depth": 4, "layers": 2}}"#);
    let r = run(&dir, &["adjust", &fixture(RECT), "--settings", &s, "-o", "s.gcode"]);
    assert_eq!(r.code, Some(0), "{}", r.all());
    let tp = toolpath(&read(dir.join("s.gcode")));
    assert_eq!(tp.z_range().unwrap().0, -4.0);
    assert!(approx(tp.work_bounds().width(), 150.0, 0.01));
    let r = run(&dir, &["adjust", &fixture(RECT), "--settings", &s, "--depth", "2", "--print-settings"]);
    let j: serde_json::Value = serde_json::from_str(&r.stdout).unwrap();
    assert_eq!(j["depth"]["target_depth"], 2.0);
    assert_eq!(j["depth"]["layers"], 2);
    assert_eq!(j["scale"], 0.5);
    let bad = write(&dir, "b.json", r#"{"scael": 2}"#);
    assert_eq!(run(&dir, &["adjust", &fixture(RECT), "--settings", &bad]).code, Some(2));
    let partial = write(&dir, "c.json", r#"{"feed": {"xy": 900}}"#);
    let r = run(&dir, &["adjust", &fixture(RECT), "--settings", &partial]);
    assert_eq!(r.code, Some(2), "FeedAdjust needs both feeds: {}", r.all());
}

#[test]
fn errors_and_refusals() {
    let dir = tempdir("adj-errors");
    let r = run(&dir, &["--json", "adjust", &fixture("gcodetrans/empty.gcode")]);
    assert_eq!(r.code, Some(1), "{}", r.all());
    assert!(r.codes().contains(&"gcode.adjust.empty_input".to_string()));
    let r = run(&dir, &["--json", "adjust", &fixture(RECT), "--scale", "0"]);
    assert_eq!(r.code, Some(1));
    assert!(r.codes().contains(&"gcode.adjust.invalid_option".to_string()));
    assert!(std::fs::read_dir(&dir).unwrap().next().is_none(), "no file written");

    let r = run(&dir, &["--json", "adjust", &fixture(RECT), "--scale", "20"]);
    assert_eq!(r.code, Some(1), "{}", r.all());
    assert!(r.codes().contains(&"machine.outside_work_area".to_string()));
    assert!(!dir.join("rect_300x100_re.gcode").exists());
    let r = run(&dir, &["adjust", &fixture(RECT), "--scale", "20", "--force"]);
    assert_eq!(r.code, Some(1));
    assert!(dir.join("rect_300x100_re.gcode").exists());

    assert_eq!(run(&dir, &["adjust", "/nonexistent/x.gcode"]).code, Some(2));
    assert_eq!(run(&dir, &["adjust", &fixture(RECT), "--layers", "x"]).code, Some(2));
}
