//! `beltcam cut` end to end.

mod common;
use common::*;

/// A 40 × 20 mm rectangle drawn as four separate LINEs.
const FOUR_LINES: &str = "0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n\
0\nLINE\n8\n0\n10\n0\n20\n0\n11\n40\n21\n0\n\
0\nLINE\n8\n0\n10\n40\n20\n0\n11\n40\n21\n20\n\
0\nLINE\n8\n0\n10\n40\n20\n20\n11\n0\n21\n20\n\
0\nLINE\n8\n0\n10\n0\n20\n20\n11\n0\n21\n0\n\
0\nENDSEC\n0\nEOF\n";

#[test]
fn auto_cuts_outlines_outside_and_holes_inside() {
    let dir = tempdir("cut-auto");
    let r = run(&dir, &["--json", "cut", &fixture("cnc/cut-nested.dxf"), "--list-parts"]);
    assert_eq!(r.code, Some(0), "{}", r.all());
    let parts = r.json()["details"]["parts"].as_array().unwrap().clone();
    let ops: Vec<(&str, &str)> =
        parts.iter().map(|p| (p["kind"].as_str().unwrap(), p["operation"].as_str().unwrap())).collect();
    assert_eq!(
        ops,
        [("outer", "outside"), ("hole", "inside"), ("outer", "outside"), ("hole", "inside"), ("outer", "outside")]
    );

    let r = run(&dir, &["cut", &fixture("cnc/cut-nested.dxf")]);
    assert_eq!(r.code, Some(0), "{}", r.all());
    assert!(r.stdout.contains("wrote cut-nested.gcode"), "{}", r.stdout);
    let g = read(dir.join("cut-nested.gcode"));
    assert!(g.starts_with("; CNC V4.0"), "{g}");
    assert_eq!(z_min(&g), -3.0);
    // Outside cut of the 150 × 60 mm drawing with a 6.35 mm bit, centred on the table.
    let b = toolpath(&g).work_bounds();
    assert!(approx(b.width(), 156.35, 0.05) && approx(b.height(), 66.35, 0.05), "{b:?}");
    assert!(approx(b.center().x, 0.0, 0.01) && approx(b.center().y, 0.0, 0.01), "{b:?}");
}

#[test]
fn laser_op_power_and_no_z_while_burning() {
    let dir = tempdir("cut-laser");
    let r = run(
        &dir,
        &["cut", &fixture("cnc/rect.dxf"), "--op", "laser", "--power", "200", "--feed", "800", "-o", "l.gcode"],
    );
    assert_eq!(r.code, Some(0), "{}", r.all());
    let g = read(dir.join("l.gcode"));
    assert!(g.contains("M03 S200"), "{g}");
    assert!(g.contains("F800"), "{g}");
    let tp = toolpath(&g);
    assert!(tp.moves.iter().all(|m| m.to.z >= 0.0));
    let b = tp.work_bounds();
    assert!(approx(b.width(), 100.0, 0.01) && approx(b.height(), 50.0, 0.01), "{b:?}");
}

#[test]
fn layer_and_part_operations() {
    let dir = tempdir("cut-layers");
    let svg = fixture("cnc/shapes.svg");
    // Only the Engrave layer, with the laser.
    let r = run(&dir, &["--json", "cut", &svg, "--op", "none", "--layer-op", "Engrave=laser", "-o", "a.gcode"]);
    assert_eq!(r.code, Some(0), "{}", r.all());
    let parts = r.json()["details"]["parts"].as_array().unwrap().clone();
    for p in &parts {
        let want = if p["layer"] == "Engrave" { "laser" } else { "none" };
        assert_eq!(p["operation"], want, "{p}");
    }
    let g = read(dir.join("a.gcode"));
    assert!(g.contains("M03") && !toolpath(&g).moves.iter().any(|m| m.is_cutting()));

    // One part pocketed, everything else left alone.
    let r = run(&dir, &["--json", "cut", &svg, "--op", "none", "--part", "1=pocket", "-o", "b.gcode"]);
    assert_eq!(r.code, Some(0), "{}", r.all());
    let parts = r.json()["details"]["parts"].as_array().unwrap().clone();
    assert_eq!(parts.iter().filter(|p| p["operation"] != "none").count(), 1);
    assert_eq!(parts[0]["operation"], "pocket");
    let b = toolpath(&read(dir.join("b.gcode"))).work_bounds();
    assert!(b.width() < 20.0 && b.height() < 10.0, "pocket stays inside the 20 x 10 rect: {b:?}");

    let r = run(&dir, &["cut", &svg, "--layer-op", "Engrave"]);
    assert_eq!(r.code, Some(2));
    let r = run(&dir, &["cut", &svg, "--part", "x=laser"]);
    assert_eq!(r.code, Some(2));
}

#[test]
fn tool_depth_steps_tabs_and_safe_z() {
    let dir = tempdir("cut-tool");
    let r = run(
        &dir,
        &[
            "cut",
            &fixture("cnc/rect.dxf"),
            "--tool-diameter",
            "3.175",
            "--depth",
            "6",
            "--step-down",
            "2",
            "--tabs",
            "--tab-height",
            "2",
            "--tab-width",
            "6",
            "--safe-z",
            "5",
            "--plunge-feed",
            "200",
            "-o",
            "t.gcode",
        ],
    );
    assert_eq!(r.code, Some(0), "{}", r.all());
    let g = read(dir.join("t.gcode"));
    let tp = toolpath(&g);
    assert_eq!(tp.z_range(), Some((-6.0, 5.0)));
    let zs: Vec<f64> = tp.moves.iter().filter(|m| m.is_cutting()).map(|m| m.to.z).collect();
    for z in [-2.0, -4.0, -6.0] {
        assert!(zs.iter().any(|v| approx(*v, z, 1e-9)), "pass at {z}: {zs:?}");
    }
    assert!(g.contains("F200"), "plunge feed");
    let b = tp.work_bounds();
    assert!(approx(b.width(), 103.175, 0.05), "{b:?}");
}

#[test]
fn pocket_overlap_and_stay_down_links() {
    let dir = tempdir("cut-pocket");
    let p = fixture("cnc/pocket.dxf");
    let r1 = run(&dir, &["--json", "cut", &p, "--op", "pocket", "-o", "a.gcode"]);
    let r2 =
        run(&dir, &["--json", "cut", &p, "--op", "pocket", "--stay-down-links", "--overlap", "0.5", "-o", "b.gcode"]);
    assert_eq!((r1.code, r2.code), (Some(0), Some(0)), "{}{}", r1.all(), r2.all());
    let ups = |f: &str| toolpath(&read(dir.join(f))).moves.iter().filter(|m| m.to.z > m.from.z).count();
    assert!(ups("b.gcode") < ups("a.gcode"), "fewer retracts with stay-down links");
}

#[test]
fn placement_width_scale_rotate_mirror_center() {
    let dir = tempdir("cut-place");
    let dxf = fixture("cnc/rect.dxf");
    let bounds = |args: &[&str]| {
        let mut a = vec!["cut", dxf.as_str(), "--op", "laser", "-o", "p.gcode"];
        a.extend_from_slice(args);
        let r = run(&dir, &a);
        assert_eq!(r.code, Some(0), "{}", r.all());
        toolpath(&read(dir.join("p.gcode"))).work_bounds()
    };
    let b = bounds(&["--width", "200"]);
    assert!(approx(b.width(), 200.0, 0.01) && approx(b.height(), 100.0, 0.01), "{b:?}");
    let b = bounds(&["--scale", "0.5"]);
    assert!(approx(b.width(), 50.0, 0.01), "{b:?}");
    let b = bounds(&["--rotate", "90"]);
    assert!(approx(b.width(), 50.0, 0.01) && approx(b.height(), 100.0, 0.01), "{b:?}");
    let b = bounds(&["--mirror", "--center", "100,-20"]);
    assert!(approx(b.center().x, 100.0, 0.01) && approx(b.center().y, -20.0, 0.01), "{b:?}");
    let r = run(&dir, &["cut", &dxf, "--scale", "0"]);
    assert_eq!(r.code, Some(2), "{}", r.all());
    let r = run(&dir, &["cut", &dxf, "--width", "10", "--scale", "2"]);
    assert_eq!(r.code, Some(2), "{}", r.all());
}

#[test]
fn joins_open_lines_unless_no_join() {
    let dir = tempdir("cut-join");
    let f = write(&dir, "lines.dxf", FOUR_LINES);
    let r = run(&dir, &["--json", "cut", &f, "--list-parts"]);
    assert_eq!(r.code, Some(0), "{}", r.all());
    let j = r.json();
    assert_eq!(j["import"]["joined"], 3);
    let parts = j["details"]["parts"].as_array().unwrap();
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0]["kind"], "outer");
    let r = run(&dir, &["--json", "cut", &f, "--list-parts", "--no-join"]);
    let parts = r.json()["details"]["parts"].as_array().unwrap().clone();
    assert_eq!(parts.len(), 4);
    assert!(parts.iter().all(|p| p["kind"] == "open"));
}

#[test]
fn bitmap_threshold_and_width() {
    let dir = tempdir("cut-bitmap");
    let png = fixture("cnc/rect-hole.png");
    let r =
        run(&dir, &["--json", "cut", &png, "--width", "50", "--threshold", "128", "--op", "laser", "-o", "b.gcode"]);
    assert_eq!(r.code, Some(0), "{}", r.all());
    let j = r.json();
    assert_eq!(j["import"]["format"], "Raster");
    let parts = j["details"]["parts"].as_array().unwrap();
    assert_eq!(parts.len(), 2);
    let b = toolpath(&read(dir.join("b.gcode"))).work_bounds();
    assert!(b.width() > 30.0 && b.width() <= 50.0 + 1e-6, "{b:?}");
    // Threshold 0: no pixel is darker than 0, nothing to cut.
    let r = run(&dir, &["--json", "cut", &png, "--threshold", "0", "-o", "c.gcode"]);
    assert_eq!(r.code, Some(1), "{}", r.all());
    assert!(r.codes().contains(&"cut.nothing_to_cut".to_string()), "{}", r.stdout);
}

#[test]
fn out_of_area_job_is_refused_without_force() {
    let dir = tempdir("cut-area");
    let dxf = fixture("cnc/rect.dxf");
    let r = run(&dir, &["--json", "cut", &dxf, "--width", "3000"]);
    assert_eq!(r.code, Some(1), "{}", r.all());
    assert!(r.codes().contains(&"machine.outside_work_area".to_string()));
    assert!(r.json()["written"].as_array().unwrap().is_empty());
    assert!(!dir.join("rect.gcode").exists());

    let r = run(&dir, &["cut", &dxf, "--width", "3000", "--force"]);
    assert_eq!(r.code, Some(1), "{}", r.all());
    assert!(dir.join("rect.gcode").exists());
    assert!(r.stderr.contains("error[machine.outside_work_area]"), "{}", r.stderr);
}

#[test]
fn smaller_table_from_table_cfg() {
    let dir = tempdir("cut-table");
    let cfg = fixture("table_conf/full.cfg");
    let r = run(&dir, &["cut", &fixture("cnc/rect.dxf"), "--width", "700", "--table-cfg", &cfg, "--table", "3"]);
    assert_eq!(r.code, Some(1), "700 mm is wider than TABLE3's ±311 mm: {}", r.all());
    let r = run(&dir, &["cut", &fixture("cnc/rect.dxf"), "--width", "700"]);
    assert_eq!(r.code, Some(0), "{}", r.all());
}

#[test]
fn settings_file_partial_bare_and_flags_override() {
    let dir = tempdir("cut-settings");
    let dxf = fixture("cnc/rect.dxf");
    let s = write(&dir, "s.json", r#"{"settings": {"tool_diameter": 3.175, "depth": 6}, "operation": "outside"}"#);
    let r = run(&dir, &["cut", &dxf, "--settings", &s, "-o", "a.gcode"]);
    assert_eq!(r.code, Some(0), "{}", r.all());
    assert_eq!(z_min(&read(dir.join("a.gcode"))), -6.0);
    let r = run(&dir, &["cut", &dxf, "--settings", &s, "--depth", "4", "-o", "b.gcode"]);
    assert_eq!(r.code, Some(0), "{}", r.all());
    assert_eq!(z_min(&read(dir.join("b.gcode"))), -4.0);

    // A bare CutJob, with its own part list.
    let s =
        write(&dir, "job.json", r#"{"safe_z": 7, "parts": [{"operation": "Laser", "settings": {"laser_power": 99}}]}"#);
    let r = run(&dir, &["cut", &dxf, "--settings", &s, "-o", "c.gcode"]);
    assert_eq!(r.code, Some(0), "{}", r.all());
    let g = read(dir.join("c.gcode"));
    assert!(g.contains("M03 S99"), "{g}");
}

#[test]
fn print_settings_round_trips() {
    let dir = tempdir("cut-print");
    let dxf = fixture("cnc/rect.dxf");
    let r = run(&dir, &["cut", &dxf, "--op", "pocket", "--depth", "5", "--layer-op", "0=laser", "--print-settings"]);
    assert_eq!(r.code, Some(0), "{}", r.all());
    let j: serde_json::Value = serde_json::from_str(&r.stdout).unwrap();
    assert_eq!(j["operation"], "pocket");
    assert_eq!(j["settings"]["depth"], 5.0);
    assert_eq!(j["layer_operations"]["0"], "laser");
    assert_eq!(j["job"]["safe_z"], 2.0);
    let f = write(&dir, "p.json", &r.stdout);
    let r2 = run(&dir, &["cut", &dxf, "--settings", &f, "--print-settings"]);
    assert_eq!(r2.stdout, r.stdout);
    assert!(!dir.join("rect.gcode").exists(), "--print-settings generates nothing");
}

#[test]
fn invalid_settings() {
    let dir = tempdir("cut-badsettings");
    let dxf = fixture("cnc/rect.dxf");
    for (name, text) in [
        ("typo.json", r#"{"settings": {"tool_diamter": 3}}"#),
        ("notjson.json", "tool_diameter = 3"),
        ("array.json", "[1, 2]"),
        ("type.json", r#"{"settings": {"depth": "deep"}}"#),
        ("op.json", r#"{"operation": "drill"}"#),
    ] {
        let s = write(&dir, name, text);
        let r = run(&dir, &["cut", &dxf, "--settings", &s]);
        assert_eq!(r.code, Some(2), "{name}: {}", r.all());
        assert!(r.stderr.contains("invalid settings file"), "{name}: {}", r.stderr);
    }
    let r = run(&dir, &["cut", &dxf, "--settings", "/nonexistent/s.json"]);
    assert_eq!(r.code, Some(2));
    // Values the cutter rejects.
    let r = run(&dir, &["--json", "cut", &dxf, "--step-down", "0"]);
    assert_eq!(r.code, Some(1), "{}", r.all());
    assert!(r.codes().contains(&"cut.invalid_setting".to_string()));
    let r = run(&dir, &["--json", "cut", &dxf, "--op", "laser", "--power", "200", "--laser-max-s", "150"]);
    assert_eq!(r.code, Some(1), "{}", r.all());
    assert!(r.codes().contains(&"cut.invalid_setting".to_string()));
    assert!(!dir.join("rect.gcode").exists());
}

#[test]
fn bad_files() {
    let dir = tempdir("cut-badfiles");
    for (f, code) in [
        ("cnc/garbage.dxf", "import.dxf.not_dxf"),
        ("cnc/notes.txt", "import.unknown_format"),
        ("cnc/broken.svg", "import.svg.invalid"),
        ("cnc/empty.dxf", "cut.nothing_to_cut"),
        ("cnc/blank.png", "cut.nothing_to_cut"),
    ] {
        let r = run(&dir, &["--json", "cut", &fixture(f)]);
        assert_eq!(r.code, Some(1), "{f}: {}", r.all());
        assert!(r.codes().contains(&code.to_string()), "{f}: {}", r.stdout);
    }
    assert_eq!(run(&dir, &["cut", "/nonexistent/a.dxf"]).code, Some(2));
    assert!(std::fs::read_dir(&dir).unwrap().next().is_none(), "no file written");
}

#[test]
fn stdout_output_and_json_conflict() {
    let dir = tempdir("cut-stdout");
    let r = run(&dir, &["cut", &fixture("cnc/rect.dxf"), "-o", "-"]);
    assert_eq!(r.code, Some(0), "{}", r.all());
    assert!(r.stdout.starts_with("; CNC V4.0"), "{}", r.stdout);
    assert!(r.stderr.contains("size:"), "summary goes to stderr: {}", r.stderr);
    let r = run(&dir, &["--json", "cut", &fixture("cnc/rect.dxf"), "-o", "-"]);
    assert_eq!(r.code, Some(2));
}

#[test]
fn import_units_and_tolerance() {
    let dir = tempdir("cut-units");
    let dxf = fixture("cnc/rect.dxf");
    let r = run(&dir, &["--json", "cut", &dxf, "--units", "in", "--list-parts"]);
    assert_eq!(r.code, Some(0), "{}", r.all());
    let w = r.json()["import"]["width_mm"].as_f64().unwrap();
    assert!(approx(w, 2540.0, 0.01), "{w}");
    let pts = |tol: &str| {
        let r = run(&dir, &["cut", &fixture("cnc/curves.dxf"), "--op", "laser", "--tolerance", tol, "-o", "-"]);
        assert_eq!(r.code, Some(0), "{}", r.all());
        toolpath(&r.stdout).moves.len()
    };
    assert!(pts("0.5") < pts("0.01"));
}
