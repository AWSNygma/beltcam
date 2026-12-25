//! Headless UI tests: render each page and check its key text and controls exist.
//! Snapshots are written to tests/snapshots/ (set UPDATE_SNAPSHOTS=1 to refresh them).

use beltcam_app::{BeltcamApp, app::Tab, i18n::Lang};
use egui_kittest::{Harness, kittest::Queryable};

fn harness(tab: Tab, lang: Lang) -> Harness<'static, BeltcamApp> {
    let mut h = Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .build_eframe(move |cc| BeltcamApp::for_test(cc, tab, lang));
    h.run();
    h
}

#[test]
fn table_page_shows_default_work_area() {
    let mut h = harness(Tab::Table, Lang::En);
    h.get_by_label_contains("Working area: X ±1140  Y ±519 mm");
    h.get_by_label("Save table.cfg…");
    snapshot(&mut h, "table_en");
}

#[test]
fn tall_table_fits_and_impossible_table_is_reported() {
    // GORDIX Studio cut off tables whose W/E sides are much longer than N/S.
    let mut h = harness(Tab::Table, Lang::En);
    h.state_mut().table.config.tables[0] = beltcam_core::machine::Table::new(1000.0, 1000.0, 2400.0, 2400.0, 2600.0);
    h.run();
    h.get_by_label_contains("Working area: X ±");
    snapshot(&mut h, "table_tall");

    h.state_mut().table.config.tables[0].d = 100.0;
    h.run();
    h.get_by_label_contains("cannot form a table");
}

/// Pixel snapshots need a GPU, so they are compared on developer machines only (not in CI).
fn snapshot(h: &mut Harness<'static, BeltcamApp>, name: &str) {
    if std::env::var_os("CI").is_none() {
        h.snapshot(name);
    }
}

#[test]
fn tabs_switch_and_translate() {
    let mut h = harness(Tab::Cut, Lang::En);
    h.get_by_label("Table").click();
    h.run();
    h.get_by_label_contains("Table configurator");
    h.get_by_label("日本語").click();
    h.run();
    h.get_by_label_contains("テーブル寸法設定");
}

#[test]
fn every_page_renders_in_every_language() {
    for lang in Lang::ALL {
        for tab in Tab::ALL {
            // Panics on a missing glyph, so this also checks the bundled CJK font subset.
            let mut h = harness(tab, lang);
            h.run();
        }
    }
}
