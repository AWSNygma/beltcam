//! Adjust G-code page (Gcodetrans.html replacement), driven through the app like a user.
//! Snapshots are written to tests/snapshots/adjust_*.png (set UPDATE_SNAPSHOTS=1 to refresh).

use beltcam_app::pages::adjust::AdjustPage;
use beltcam_app::{BeltcamApp, app::Tab, i18n::Lang};
use beltcam_gcode::{Motion, parse};
use egui_kittest::{Harness, SnapshotResults, kittest::Queryable};

fn harness(lang: Lang) -> Harness<'static, BeltcamApp> {
    let mut h = Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .build_eframe(move |cc| BeltcamApp::for_test(cc, Tab::Adjust, lang));
    h.run();
    h.state_mut().adjust.record_saves_only = true;
    h
}

fn fixture(name: &str) -> Vec<u8> {
    let p = format!("{}/../../tools/golden/fixtures/gcodetrans/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

fn page<'a>(h: &'a Harness<'static, BeltcamApp>) -> &'a AdjustPage {
    &h.state().adjust
}

fn load(h: &mut Harness<'static, BeltcamApp>, name: &str) {
    h.state_mut().adjust.load_bytes(name, &fixture(name));
    h.run();
}

fn edit(h: &mut Harness<'static, BeltcamApp>, f: impl FnOnce(&mut AdjustPage)) {
    f(&mut h.state_mut().adjust);
    h.run();
}

fn out(h: &Harness<'static, BeltcamApp>) -> String {
    page(h).result().gcode.clone()
}

/// XY bounds of cutting moves (below Z0) in the adjusted program.
fn cut_bounds(h: &Harness<'static, BeltcamApp>) -> beltcam_core::Bounds {
    let p = parse(&out(h));
    let mut b = beltcam_core::Bounds::EMPTY;
    for m in p.toolpath.moves.iter().filter(|m| m.is_cutting()) {
        b.include(m.from.xy());
        b.include(m.to.xy());
    }
    b
}

fn snapshot(h: &mut Harness<'static, BeltcamApp>, name: &str) {
    if std::env::var_os("CI").is_none() {
        h.snapshot(name);
    }
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.01
}

#[test]
fn loading_a_file_detects_its_settings_and_checks_it() {
    let mut h = harness(Lang::En);
    load(&mut h, "square.gcode");
    let f = page(&h).file().expect("loaded");
    assert!(near(f.detected.depth, 3.0) && f.detected.layers == 2, "{:?}", f.detected);
    assert!(near(f.detected.xy_feed, 1000.0) && near(f.detected.plunge_feed, 300.0));
    let check = f.analysis.as_ref().expect("file is checked as loaded");
    assert!(!check.has_errors(), "{:#?}", check.diagnostics);
    // With no adjustments the cutting moves are unchanged.
    let b = cut_bounds(&h);
    assert!(near(b.min.x, 10.0) && near(b.max.x, 60.0) && near(b.min.y, 10.0) && near(b.max.y, 60.0), "{b:?}");
    assert_eq!(page(&h).save_name().as_deref(), Some("square_re.gcode"));
    snapshot(&mut h, "adjust_square_en");
}

#[test]
fn retract_height_is_kept_unless_changed() {
    // Gcodetrans.html rewrote every Z5 to Z3 even with "Change Retract Height" off.
    let mut h = harness(Lang::En);
    load(&mut h, "square.gcode");
    assert!(out(&h).lines().any(|l| l.contains("Z5")), "{}", out(&h));
    assert!(!out(&h).lines().any(|l| l.starts_with("G0") && l.contains("Z3")));
    edit(&mut h, |p| {
        p.settings.retract_on = true;
        p.settings.retract_height = 2.0;
    });
    let gc = out(&h);
    assert!(gc.lines().filter(|l| l.starts_with("G0") && l.contains(" Z")).all(|l| l.contains("Z2")), "{gc}");
}

#[test]
fn scale_rotate_and_auto_center() {
    let mut h = harness(Lang::En);
    load(&mut h, "square.gcode");
    edit(&mut h, |p| {
        p.settings.scale = 2.0;
        p.settings.rotation_deg = 90.0;
        p.settings.auto_center = true;
    });
    // 50 mm square doubled to 100 mm and centred on the table origin, rotation included
    // (Gcodetrans.html centred the unrotated shape and left the cut off-centre).
    let b = cut_bounds(&h);
    assert!(near(b.width(), 100.0) && near(b.height(), 100.0), "{b:?}");
    assert!(near(b.center().x, 0.0) && near(b.center().y, 0.0), "{b:?}");
}

#[test]
fn depth_and_feed_overrides() {
    let mut h = harness(Lang::En);
    load(&mut h, "square.gcode");
    edit(&mut h, |p| {
        p.settings.depth_on = true;
        p.settings.depth.target_depth = 6.0;
        p.settings.depth.layers = 3;
        p.settings.feed_on = true;
        p.settings.feed.xy = 1500.0;
        p.settings.feed.z = 200.0;
    });
    let p = parse(&out(&h));
    let mut zs: Vec<i64> =
        p.toolpath.moves.iter().filter(|m| m.is_cutting()).map(|m| (m.to.z * 1000.0).round() as i64).collect();
    zs.sort();
    zs.dedup();
    assert_eq!(zs, vec![-6000, -4000, -2000], "three layers to 6 mm");
    let feeds: Vec<f64> = p.toolpath.moves.iter().filter(|m| m.is_cutting()).filter_map(|m| m.feed).collect();
    assert!(feeds.iter().all(|f| near(*f, 1500.0) || near(*f, 200.0)), "{feeds:?}");
}

#[test]
fn tab_warnings_need_confirmation_before_saving() {
    let mut h = harness(Lang::En);
    load(&mut h, "small_4mm.gcode");
    edit(&mut h, |p| p.settings.tabs_on = true);
    assert!(!page(&h).tab_warnings().is_empty(), "a 4 mm part is too small for tabs");
    h.get_by_label("Download Processed G-code").click();
    h.run();
    assert!(page(&h).confirm_open());
    snapshot(&mut h, "adjust_confirm_en");
    h.get_by_label("Cancel").click();
    h.run();
    assert!(!page(&h).confirm_open() && page(&h).saves.is_empty());

    h.get_by_label("Download Processed G-code").click();
    h.run();
    h.get_by_label("Download anyway").click();
    h.run();
    assert_eq!(page(&h).saves.len(), 1);
    assert_eq!(page(&h).saves[0].0, "small_4mm_re.gcode");
}

#[test]
fn saves_directly_without_warnings() {
    let mut h = harness(Lang::En);
    load(&mut h, "square.gcode");
    h.get_by_label("Download Processed G-code").click();
    h.run();
    assert!(!page(&h).confirm_open());
    assert_eq!(page(&h).saves.len(), 1);
    assert_eq!(page(&h).saves[0].1, out(&h));
}

#[test]
fn inch_files_are_converted_to_millimetres() {
    let mut h = harness(Lang::En);
    load(&mut h, "inch.txt");
    let gc = out(&h);
    assert!(gc.contains("G21") && !gc.contains("G20"), "{gc}");
    let b = cut_bounds(&h);
    assert!(near(b.width(), 50.8) && near(b.min.x, 12.7), "2 in square: {b:?}");
    // Shown as a notice on the page and as a check in the job panel.
    assert!(h.query_all_by_label_contains("converted to metric").next().is_some());
}

#[test]
fn relative_moves_are_kept_in_shape() {
    // Gcodetrans.html dropped G91, so relative moves came out as absolute coordinates.
    let mut h = harness(Lang::En);
    load(&mut h, "relative_g91.gcode");
    let b = cut_bounds(&h);
    assert!(near(b.min.x, 10.0) && near(b.max.x, 60.0) && near(b.max.y, 60.0), "{b:?}");
}

#[test]
fn full_circle_feed_is_detected() {
    let mut h = harness(Lang::En);
    load(&mut h, "circle_ij.nc");
    assert!(near(page(&h).file().unwrap().detected.xy_feed, 800.0));
    // Arcs are kept as arcs by default.
    let p = parse(&out(&h));
    assert!(p.segments.iter().any(|s| matches!(s.motion, Motion::ArcCw | Motion::ArcCcw)), "{}", out(&h));
}

#[test]
fn empty_and_garbage_files_do_not_produce_programs() {
    let mut h = harness(Lang::En);
    for name in ["empty.gcode", "garbage.gcode"] {
        load(&mut h, name);
        let r = page(&h).result();
        let usable = !r.gcode.is_empty() && r.analysis.as_ref().is_some_and(|a| !a.parsed.toolpath.moves.is_empty());
        assert!(!usable, "{name}: {}", r.gcode);
    }
    // A good file afterwards still works.
    load(&mut h, "square.gcode");
    assert!(!out(&h).is_empty());
}

#[test]
fn reference_image_loads() {
    let mut h = harness(Lang::En);
    load(&mut h, "square.gcode");
    edit(&mut h, |p| p.load_image_bytes("ref_40x20.png", &fixture("ref_40x20.png")));
    assert!(page(&h).image().is_some());
    snapshot(&mut h, "adjust_reference_en");
}

#[test]
fn every_language_renders() {
    let mut results = SnapshotResults::new();
    for (lang, save, tag) in [
        (Lang::En, "Download Processed G-code", "en"),
        (Lang::Zh, "下載修改後G-code", "zh"),
        (Lang::Ja, "編集後のGコードをダウンロード", "ja"),
    ] {
        let mut h = harness(lang);
        load(&mut h, "square.gcode");
        h.get_by_label(save);
        snapshot(&mut h, &format!("adjust_square_{tag}"));
        results.extend_harness(&mut h);
    }
}
