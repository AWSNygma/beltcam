//! `beltcam check` end to end.

mod common;
use common::*;

#[test]
fn prints_size_depth_time_and_lines() {
    let dir = tempdir("check-text");
    let r = run(&dir, &["check", &fixture("gcodetrans/rect_300x100.gcode")]);
    assert_eq!(r.code, Some(0), "{}", r.all());
    assert!(r.stdout.contains("size: 300.0 x 100.0 mm (X 10.0 .. 310.0, Y 10.0 .. 110.0)"), "{}", r.stdout);
    assert!(r.stdout.contains("Z: -6.000 .. 5.000 mm"), "{}", r.stdout);
    assert!(r.stdout.contains("(GORDIX Studio estimate)") && r.stdout.contains("with acceleration"), "{}", r.stdout);
    assert!(r.stdout.contains("lines: 17"), "{}", r.stdout);
    assert!(r.stdout.contains("checked against table 1"), "{}", r.stdout);
}

#[test]
fn json_has_summary_estimates_and_codes() {
    let dir = tempdir("check-json");
    let r = run(&dir, &["--json", "check", &fixture("gcodetrans/rect_300x100.gcode")]);
    assert_eq!(r.code, Some(0), "{}", r.all());
    let j = r.json();
    assert_eq!(j["command"], "check");
    let s = &j["summary"];
    assert!(approx(s["width_mm"].as_f64().unwrap(), 300.0, 1e-9));
    assert!(approx(s["height_mm"].as_f64().unwrap(), 100.0, 1e-9));
    assert_eq!(s["z_min"].as_f64(), Some(-6.0));
    assert!(s["time_seconds"].as_f64().unwrap() > 0.0);
    assert!(s["time_realistic_seconds"].as_f64().unwrap() > 0.0);
    assert_eq!(s["lines"].as_u64(), Some(17));
    assert!(j["details"]["codes_seen"]["M30"].is_number());
    assert!(j["diagnostics"].as_array().unwrap().is_empty(), "{}", r.stdout);
}

#[test]
fn small_table_from_table_cfg_and_tool_diameter() {
    // TABLE3 of full.cfg is X ±311 wide; the rectangle reaches X 310, the bit 3.2 mm more.
    let dir = tempdir("check-table");
    let cfg = fixture("table_conf/full.cfg");
    let g = fixture("gcodetrans/rect_300x100.gcode");
    let r = run(&dir, &["--json", "check", &g, "--table-cfg", &cfg, "--table", "3"]);
    assert_eq!(r.code, Some(1), "{}", r.all());
    assert!(r.codes().contains(&"machine.outside_work_area".to_string()));
    assert_eq!(r.json()["summary"]["table"], 3);
    let r = run(&dir, &["check", &g, "--table-cfg", &cfg, "--table", "3", "--tool-diameter", "0"]);
    assert_eq!(r.code, Some(0), "{}", r.all());
}

#[test]
fn material_thickness_and_lint_warnings() {
    let dir = tempdir("check-lint");
    let g = fixture("gcodetrans/rect_300x100.gcode");
    let r = run(&dir, &["--json", "check", &g, "--material-thickness", "4"]);
    assert!(r.codes().contains(&"gcode.below_material".to_string()), "{}", r.stdout);
    let r = run(&dir, &["check", &fixture("gcodetrans/relative_g91.gcode")]);
    assert_eq!(r.code, Some(0));
    assert!(r.stderr.contains("warning[gcode.relative_mode]"), "{}", r.stderr);
    let r = run(&dir, &["--json", "check", &fixture("gcodetrans/empty.gcode")]);
    assert_eq!(r.code, Some(0));
    assert!(r.codes().contains(&"gcode.empty".to_string()));
}

#[test]
fn errors_in_the_file_exit_1() {
    let dir = tempdir("check-errors");
    let g = write(&dir, "laser.gcode", "G21\nG90\nM03 S1000\nG1 X10 Y0 F1000\nM05\n");
    let r = run(&dir, &["--json", "check", &g]);
    assert_eq!(r.code, Some(1), "{}", r.all());
    assert!(r.codes().contains(&"gcode.power_too_high".to_string()), "{}", r.stdout);
}

#[test]
fn bad_arguments_exit_2() {
    let dir = tempdir("check-args");
    assert_eq!(run(&dir, &["check", "/nonexistent/a.gcode"]).code, Some(2));
    let g = fixture("gcodetrans/square.gcode");
    assert_eq!(run(&dir, &["check", &g, "--table", "9"]).code, Some(2));
    assert_eq!(run(&dir, &["check", &g, "--tool-diameter", "-1"]).code, Some(2));
    assert_eq!(run(&dir, &["check", &g, "--table-cfg", "/nonexistent/table.cfg"]).code, Some(2));
}

#[test]
fn garbage_table_cfg_is_an_error() {
    let dir = tempdir("check-badcfg");
    let g = fixture("gcodetrans/square.gcode");
    let r = run(&dir, &["--json", "check", &g, "--table-cfg", &fixture("table_conf/garbage.cfg")]);
    assert_eq!(r.code, Some(1), "{}", r.all());
    assert!(r.codes().contains(&"table.cfg.empty".to_string()));
}
