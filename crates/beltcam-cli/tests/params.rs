//! `beltcam params` end to end.

mod common;
use common::*;

#[test]
fn router_defaults_to_softwood() {
    let dir = tempdir("params-router");
    let r = run(&dir, &["params", "router"]);
    assert_eq!(r.code, Some(0), "{}", r.all());
    assert!(r.stdout.contains("Makita dial: 4 (22,000 RPM)"), "{}", r.stdout);
    assert!(r.stdout.contains("feed: F1200 ~ F1600"), "{}", r.stdout);
    assert!(r.stdout.contains("depth per pass: 3.0 ~ 4.0 mm"), "{}", r.stdout);
    assert!(r.stdout.contains("bit: 6.350 mm, 2 flutes, Down-cut"), "{}", r.stdout);
}

#[test]
fn router_material_bit_flutes_cutter_and_json() {
    let dir = tempdir("params-json");
    let r = run(&dir, &["--json", "params", "router", "--material", "acrylic"]);
    let j = r.json();
    assert_eq!(j["input"]["diameter"], 3.175, "{j}");
    assert_eq!(j["input"]["cutter"], "upcut");
    let r = run(&dir, &["--json", "params", "router", "--material", "softwood", "--flutes", "4"]);
    let j = r.json();
    assert_eq!(j["advice"]["feed_max"], 2000.0);
    assert_eq!(j["advice"]["feed_capped"], true);
    let r = run(
        &dir,
        &["params", "router", "--material", "plywood", "--bit", "3.175", "--cutter", "straight", "--lang", "ja"],
    );
    assert_eq!(r.code, Some(0), "{}", r.all());
    assert!(r.stdout.contains("ストレート"), "{}", r.stdout);
    assert_eq!(run(&dir, &["params", "router", "--flutes", "9"]).code, Some(2));
    assert_eq!(run(&dir, &["params", "router", "--bit", "-1"]).code, Some(2));
    assert_eq!(run(&dir, &["params", "router", "--material", "steel"]).code, Some(2));
}

#[test]
fn laser_and_reference_tables() {
    let dir = tempdir("params-laser");
    let all = run(&dir, &["--json", "params", "laser"]).json().as_array().unwrap().len();
    let cut = run(&dir, &["--json", "params", "laser", "--cut"]).json();
    let engrave = run(&dir, &["--json", "params", "laser", "--engrave"]).json();
    let (c, e) = (cut.as_array().unwrap(), engrave.as_array().unwrap());
    assert!(!c.is_empty() && !e.is_empty());
    assert_eq!(c.len() + e.len(), all);
    assert!(c.iter().all(|r| r["row"]["process"] == "cut"));
    let r = run(&dir, &["params", "laser", "--cut"]);
    assert!(r.stdout.lines().all(|l| l.contains("Cutting")), "{}", r.stdout);
    assert!(r.stdout.contains("(S242)"), "95 % is S242: {}", r.stdout);
    let r = run(&dir, &["params", "reference", "--lang", "zh"]);
    assert_eq!(r.code, Some(0));
    assert!(r.stdout.lines().count() >= 7, "{}", r.stdout);
    assert_eq!(run(&dir, &["params", "laser", "--cut", "--engrave"]).code, Some(2));
}
