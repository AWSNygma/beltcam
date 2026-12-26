//! `beltcam vcarve` end to end.

mod common;
use common::*;

fn zmin_of(dir: &std::path::Path, args: &[&str]) -> f64 {
    let mut a = vec!["vcarve"];
    a.extend_from_slice(args);
    a.extend_from_slice(&["-o", "v.gcode"]);
    let r = run(dir, &a);
    assert_eq!(r.code, Some(0), "{args:?}: {}", r.all());
    z_min(&read(dir.join("v.gcode")))
}

#[test]
fn slot_depth_follows_the_tool() {
    // vc.html: a 4 mm slot (slot.svg at 100 mm) is carved half its width / tan(angle / 2) deep.
    let dir = tempdir("vc-slot");
    let slot = fixture("vc/slot.svg");
    let r = run(&dir, &["vcarve", &slot, "--width", "100"]);
    assert_eq!(r.code, Some(0), "{}", r.all());
    let g = read(dir.join("slot.gcode"));
    assert!(g.starts_with("; CNC V6.4"), "{g}");
    assert!(approx(z_min(&g), -2.0, 1e-3));
    assert!(approx(zmin_of(&dir, &[&slot, "--width", "100", "--bit-angle", "120"]), -1.155, 1e-3));
    assert!(approx(zmin_of(&dir, &[&slot, "--width", "100", "--bit-angle", "60", "--depth", "5"]), -3.464, 1e-3));
    assert!(approx(zmin_of(&dir, &[&slot, "--width", "100", "--tool", "ball", "--diameter", "6"]), -0.764, 1e-3));
}

#[test]
fn line_mode_feed_resolution_safe_z() {
    let dir = tempdir("vc-line");
    let sq = fixture("vc/square.svg");
    let r = run(
        &dir,
        &[
            "vcarve", &sq, "--width", "100", "--mode", "line", "--depth", "1.5", "--feed", "800", "--safe-z", "4",
            "-o", "l.gcode",
        ],
    );
    assert_eq!(r.code, Some(0), "{}", r.all());
    let g = read(dir.join("l.gcode"));
    assert_eq!(toolpath(&g).z_range(), Some((-1.5, 4.0)));
    assert!(g.contains("F800"), "{g}");
    let b = toolpath(&g).work_bounds();
    assert!(approx(b.width(), 100.0, 0.01), "{b:?}");
}

#[test]
fn too_wide_is_refused_unless_flat_bottom() {
    let dir = tempdir("vc-wide");
    let wide = fixture("vc/wide-circle.svg");
    let r = run(&dir, &["--json", "vcarve", &wide, "--width", "100"]);
    assert_eq!(r.code, Some(1), "{}", r.all());
    assert!(r.codes().contains(&"vcarve.too_wide".to_string()));
    assert!(!dir.join("wide-circle.gcode").exists());
    let r = run(&dir, &["--json", "vcarve", &wide, "--width", "100", "--flat-bottom"]);
    assert_eq!(r.code, Some(0), "{}", r.all());
    assert!(r.codes().contains(&"vcarve.flat_bottom".to_string()));
    assert!(dir.join("wide-circle.gcode").exists());
    // Inverted: the slot's 100 mm frame is far too wide.
    let r = run(&dir, &["--json", "vcarve", &fixture("vc/slot.svg"), "--width", "100", "--mode", "inverted"]);
    assert_eq!(r.code, Some(1), "{}", r.all());
    assert!(r.codes().contains(&"vcarve.too_wide".to_string()));
}

#[test]
fn bitmap_is_traced_for_vcarve() {
    let dir = tempdir("vc-trace");
    let r = run(&dir, &["--json", "vcarve", &fixture("vc/ring.png"), "--mode", "inverted", "--width", "100"]);
    assert_eq!(r.code, Some(0), "{}", r.all());
    let j = r.json();
    assert_eq!(j["import"]["format"], "Raster");
    assert!(j["summary"]["z_min"].as_f64().unwrap() < -1.0);
    assert!(dir.join("ring.gcode").exists());
}

#[test]
fn relief_modes_angle_and_size() {
    let dir = tempdir("vc-relief");
    let grad = fixture("vc/gradient.png");
    let r = run(&dir, &["--json", "vcarve", &grad, "--relief", "--width", "40", "-o", "a.gcode"]);
    assert_eq!(r.code, Some(0), "{}", r.all());
    let s = &r.json()["summary"];
    assert!(approx(s["width_mm"].as_f64().unwrap(), 40.0, 0.25), "{s}");
    assert!(s["z_min"].as_f64().unwrap() < -2.9);
    let r = run(
        &dir,
        &[
            "--json",
            "vcarve",
            &grad,
            "--relief",
            "--width",
            "40",
            "--height",
            "10",
            "--pass-angle",
            "90",
            "--relief-mode",
            "relief",
            "--stepover",
            "0.5",
            "-o",
            "b.gcode",
        ],
    );
    assert_eq!(r.code, Some(0), "{}", r.all());
    let s = &r.json()["summary"];
    assert!(approx(s["height_mm"].as_f64().unwrap(), 10.0, 0.25), "{s}");
    assert_ne!(read(dir.join("a.gcode")), read(dir.join("b.gcode")));
    let r = run(&dir, &["vcarve", &fixture("vc/slot.svg"), "--relief"]);
    assert_eq!(r.code, Some(2), "relief needs a bitmap: {}", r.all());
    let r = run(&dir, &["--json", "vcarve", &fixture("vc/corrupt.png"), "--relief"]);
    assert_eq!(r.code, Some(1));
    assert!(r.codes().contains(&"import.raster.invalid".to_string()));
}

#[test]
fn settings_partial_and_bare() {
    let dir = tempdir("vc-settings");
    let sq = fixture("vc/square.svg");
    let s = write(&dir, "a.json", r#"{"width": 100, "vcarve": {"mode": "Line", "depth": 1}}"#);
    assert_eq!(zmin_of(&dir, &[&sq, "--settings", &s]), -1.0);
    let bare = write(&dir, "b.json", r#"{"mode": "Line", "depth": 0.5}"#);
    assert_eq!(zmin_of(&dir, &[&sq, "--settings", &bare, "--width", "100"]), -0.5);
    // Flags win over the file.
    assert_eq!(zmin_of(&dir, &[&sq, "--settings", &bare, "--width", "100", "--depth", "0.7"]), -0.7);
    let r = run(&dir, &["vcarve", &sq, "--settings", &s, "--tool", "flat", "--print-settings"]);
    assert_eq!(r.code, Some(0));
    let j: serde_json::Value = serde_json::from_str(&r.stdout).unwrap();
    assert_eq!(j["vcarve"]["tool"]["kind"], "Flat");
    assert_eq!(j["relief"]["tool"]["kind"], "Flat");
    assert_eq!(j["width"], 100.0);
    let bad = write(&dir, "c.json", r#"{"vcarve": {"mode": "Spiral"}}"#);
    assert_eq!(run(&dir, &["vcarve", &sq, "--settings", &bad]).code, Some(2));
}

#[test]
fn bad_inputs_and_settings() {
    let dir = tempdir("vc-bad");
    for (f, code) in [
        ("vc/not-xml.svg", "import.svg.invalid"),
        ("vc/garbage.dxf", "import.dxf.not_dxf"),
        ("vc/empty.svg", "vcarve.no_paths"),
        ("vc/blank.png", "vcarve.no_paths"),
    ] {
        let r = run(&dir, &["--json", "vcarve", &fixture(f)]);
        assert_eq!(r.code, Some(1), "{f}: {}", r.all());
        assert!(r.codes().contains(&code.to_string()), "{f}: {}", r.stdout);
    }
    let sq = fixture("vc/square.svg");
    for args in [["--feed", "0"], ["--depth", "-1"], ["--bit-angle", "180"]] {
        let mut a = vec!["--json", "vcarve", sq.as_str()];
        a.extend_from_slice(&args);
        let r = run(&dir, &a);
        assert_eq!(r.code, Some(1), "{args:?}: {}", r.all());
    }
    assert!(std::fs::read_dir(&dir).unwrap().next().is_none(), "no file written");
}

#[test]
fn out_of_area_refused() {
    let dir = tempdir("vc-area");
    let r = run(&dir, &["--json", "vcarve", &fixture("vc/square.svg"), "--mode", "line", "--width", "3000"]);
    assert_eq!(r.code, Some(1), "{}", r.all());
    assert!(r.codes().contains(&"machine.outside_work_area".to_string()));
    assert!(!dir.join("square.gcode").exists());
}
