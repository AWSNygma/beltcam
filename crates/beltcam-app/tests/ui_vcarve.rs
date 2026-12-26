//! V-Carve page (vc.html replacement), driven through the app like a user.
//! Snapshots are written to tests/snapshots/vcarve_*.png (set UPDATE_SNAPSHOTS=1 to refresh).

use beltcam_app::pages::vcarve::{Method, VCarvePage};
use beltcam_app::{BeltcamApp, app::Tab, i18n::Lang};
use beltcam_vcarve::{CarveRegion, ToolKind};
use egui_kittest::{Harness, SnapshotResults, kittest::Queryable};

fn harness(lang: Lang) -> Harness<'static, BeltcamApp> {
    let mut h = Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .build_eframe(move |cc| BeltcamApp::for_test(cc, Tab::VCarve, lang));
    h.run();
    h
}

fn fixture(name: &str) -> Vec<u8> {
    let p = format!("{}/../../tools/golden/fixtures/vc/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

fn page<'a>(h: &'a Harness<'static, BeltcamApp>) -> &'a VCarvePage {
    &h.state().vcarve
}

fn load(h: &mut Harness<'static, BeltcamApp>, name: &str) {
    h.state_mut().vcarve.load_bytes(name, fixture(name));
    h.run();
}

fn edit(h: &mut Harness<'static, BeltcamApp>, f: impl FnOnce(&mut VCarvePage)) {
    f(&mut h.state_mut().vcarve);
    h.run();
}

fn update(h: &mut Harness<'static, BeltcamApp>) {
    h.get_by_label("Update Toolpath").click();
    h.run();
    h.run();
}

fn gcode(h: &Harness<'static, BeltcamApp>) -> String {
    page(h).result().gcode.clone()
}

/// Lowest Z in the program.
fn z_min(h: &Harness<'static, BeltcamApp>) -> f64 {
    page(h).result().analysis.as_ref().and_then(|a| a.z_range).map(|(lo, _)| lo).unwrap_or(f64::NAN)
}

fn snapshot(h: &mut Harness<'static, BeltcamApp>, name: &str) {
    if std::env::var_os("CI").is_none() {
        h.snapshot(name);
    }
}

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

#[test]
fn empty_page_has_nothing_to_compute() {
    let mut h = harness(Lang::En);
    assert!(gcode(&h).is_empty());
    assert!(h.get_by_label("Update Toolpath").accesskit_node_is_disabled());
    snapshot(&mut h, "vcarve_empty_en");
}

#[test]
fn slot_vcarve_depth_follows_the_bit_angle() {
    // vc.html's reference case: a 4 mm slot in a 100 mm drawing. A 90° bit reaches the slot
    // walls at half the width (2 mm), 60° at 2/tan(30°) = 3.46 mm and 120° at 2/tan(60°) = 1.155.
    let mut h = harness(Lang::En);
    load(&mut h, "slot.svg");
    edit(&mut h, |p| p.set_group_width(100.0));
    edit(&mut h, |p| p.settings.depth = 5.0);
    update(&mut h);
    let gc = gcode(&h);
    assert!(gc.starts_with("; CNC V6.4"), "{gc}");
    assert!(near(z_min(&h), -2.0, 0.02), "90°: {}", z_min(&h));
    let a = page(&h).result().analysis.as_ref().unwrap();
    assert!(!a.has_errors(), "{:#?}", a.diagnostics);
    assert!(page(&h).estimate_seconds().unwrap() > 0.0);
    assert_eq!(page(&h).file_name(), "slot.gcode");
    snapshot(&mut h, "vcarve_slot_depth_en");

    for (angle, depth) in [(60.0, 3.464), (120.0, 1.155)] {
        edit(&mut h, |p| p.settings.tool.angle_deg = angle);
        update(&mut h);
        assert!(near(z_min(&h), -depth, 0.02), "{angle}°: {}", z_min(&h));
    }
}

#[test]
fn toolpath_only_changes_when_update_is_pressed() {
    let mut h = harness(Lang::En);
    load(&mut h, "slot.svg");
    edit(&mut h, |p| p.set_group_width(100.0));
    update(&mut h);
    let before = gcode(&h);
    edit(&mut h, |p| p.settings.tool.angle_deg = 60.0);
    assert_eq!(gcode(&h), before, "V-carve is slow, so it waits for the button");
    h.get_by_label_contains("Settings changed");
    update(&mut h);
    assert_ne!(gcode(&h), before);
}

#[test]
fn dxf_import_works() {
    // vc.html threw "p.forEach is not a function" on every DXF.
    let mut h = harness(Lang::En);
    load(&mut h, "slot.dxf");
    update(&mut h);
    assert!(!gcode(&h).is_empty(), "{:#?}", page(&h).result().diagnostics());
    assert!(z_min(&h) < 0.0);
}

#[test]
fn ball_nose_and_depth_clamp() {
    let mut h = harness(Lang::En);
    load(&mut h, "slot.svg");
    edit(&mut h, |p| p.set_group_width(100.0));
    edit(&mut h, |p| {
        p.settings.tool.kind = ToolKind::BallNose;
        p.settings.tool.diameter = 6.0;
        p.settings.depth = 5.0;
    });
    update(&mut h);
    // A 6 mm ball touches both 4 mm-apart walls at 3 - sqrt(9 - 4) = 0.764 mm.
    assert!(near(z_min(&h), -0.764, 0.02), "ball: {}", z_min(&h));
    edit(&mut h, |p| {
        p.settings.tool.kind = ToolKind::VBit;
        p.settings.tool.angle_deg = 60.0;
        p.settings.depth = 1.0;
    });
    update(&mut h);
    // 1 mm of a 60° bit is only 1.15 mm wide, so the 4 mm slot is refused as in vc.html ...
    assert_eq!(page(&h).result().error.as_ref().map(|e| e.code.as_str()), Some("vcarve.too_wide"));
    // ... unless flat bottom is on: then nothing goes deeper than the 1 mm limit.
    edit(&mut h, |p| p.settings.flat_bottom = true);
    update(&mut h);
    assert!(near(z_min(&h), -1.0, 1e-6), "depth limit: {}", z_min(&h));
}

#[test]
fn area_too_wide_is_refused_unless_flat_bottom() {
    let mut h = harness(Lang::En);
    load(&mut h, "wide-circle.svg");
    edit(&mut h, |p| p.set_group_width(100.0));
    update(&mut h);
    assert!(gcode(&h).is_empty());
    let err = page(&h).result().error.clone().expect("too-wide error");
    assert_eq!(err.code, "vcarve.too_wide");
    snapshot(&mut h, "vcarve_too_wide_en");

    edit(&mut h, |p| p.settings.flat_bottom = true);
    update(&mut h);
    assert!(!gcode(&h).is_empty());
    let d = page(&h).result().diagnostics();
    assert!(d.iter().any(|d| d.code.starts_with("vcarve.flat_bottom")), "{d:#?}");
}

#[test]
fn inverted_region_carves_the_shape_itself() {
    let mut h = harness(Lang::En);
    load(&mut h, "ring.png");
    // The traced ring is 71 mm across, wider than the bit reaches: carve it flat-bottomed.
    edit(&mut h, |p| p.settings.flat_bottom = true);
    update(&mut h);
    let normal = gcode(&h);
    edit(&mut h, |p| p.settings.region = CarveRegion::Odd);
    update(&mut h);
    let inverted = gcode(&h);
    assert!(!normal.is_empty() && !inverted.is_empty());
    assert_ne!(normal, inverted);
}

#[test]
fn line_vcarve_runs_at_fixed_depth_without_update() {
    let mut h = harness(Lang::En);
    load(&mut h, "square.svg");
    edit(&mut h, |p| {
        p.settings.method = Method::Line;
        p.settings.depth = 0.8;
    });
    h.run();
    let gc = gcode(&h);
    assert!(!gc.is_empty());
    assert!(near(z_min(&h), -0.8, 1e-6));
    let zs: Vec<&str> = gc.lines().filter(|l| l.starts_with("G1") && l.contains(" Z-")).collect();
    assert!(zs.iter().all(|l| l.contains("Z-0.800")), "{zs:?}");
}

#[test]
fn grayscale_relief_depth_follows_brightness() {
    let mut h = harness(Lang::En);
    load(&mut h, "gradient.png");
    edit(&mut h, |p| {
        p.settings.method = Method::Relief;
        p.settings.depth = 3.0;
    });
    update(&mut h);
    let gc = gcode(&h);
    assert!(!gc.is_empty(), "{:#?}", page(&h).result().diagnostics());
    assert!(near(z_min(&h), -3.0, 0.05), "black is full depth: {}", z_min(&h));
    // The first pass runs along the bottom edge; vc.html cut it at Z0 because it read past
    // the image. It must reach the full depth at the black end too.
    let first_pass_min = gc
        .lines()
        .skip_while(|l| !l.starts_with("G1"))
        .take_while(|l| !l.starts_with("G0"))
        .filter_map(|l| l.split_whitespace().find(|w| w.starts_with('Z')).and_then(|w| w[1..].parse::<f64>().ok()))
        .fold(0.0, f64::min);
    assert!(first_pass_min < -2.5, "bottom edge pass reaches depth: {first_pass_min}");
    snapshot(&mut h, "vcarve_relief_en");
}

#[test]
fn feed_cannot_be_zero() {
    // vc.html wrote F0 into the file. The page clamps the feed to at least 1 mm/min and the
    // crate refuses 0 (see beltcam-vcarve's tests), so no F0 program can be produced.
    let mut h = harness(Lang::En);
    load(&mut h, "slot.svg");
    edit(&mut h, |p| p.set_group_width(100.0));
    edit(&mut h, |p| p.settings.feed = 0.0);
    update(&mut h);
    assert!(page(&h).settings.feed >= 1.0);
    let gc = gcode(&h);
    assert!(!gc.is_empty());
    assert!(!gc.lines().any(|l| l.split_whitespace().any(|w| w == "F0" || w.starts_with("F-"))), "{gc}");
}

#[test]
fn every_language_renders() {
    let mut results = SnapshotResults::new();
    for (lang, update_label, tag) in
        [(Lang::En, "Update Toolpath", "en"), (Lang::Zh, "更新計算路徑", "zh"), (Lang::Ja, "加工経路を更新", "ja")]
    {
        let mut h = harness(lang);
        load(&mut h, "slot.svg");
        edit(&mut h, |p| p.set_group_width(100.0));
        h.get_by_label(update_label).click();
        h.run();
        h.run();
        assert!(!gcode(&h).is_empty());
        snapshot(&mut h, &format!("vcarve_slot_{tag}"));
        results.extend_harness(&mut h);
    }
}

/// Small helper trait so the disabled check reads naturally.
trait DisabledExt {
    fn accesskit_node_is_disabled(&self) -> bool;
}

impl DisabledExt for egui_kittest::Node<'_> {
    fn accesskit_node_is_disabled(&self) -> bool {
        use egui_kittest::kittest::NodeT;
        self.accesskit_node().is_disabled()
    }
}
