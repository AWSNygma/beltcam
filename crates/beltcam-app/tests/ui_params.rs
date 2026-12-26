//! Feeds & speeds page: drives the calculator, the reference table toggle and the laser filter
//! like a user and checks every shown value against `beltcam_gcode::params`.
//! Snapshots are written to tests/snapshots/params_*.png (skipped when CI is set).

use beltcam_app::pages::params::{ParamsPage, Section, SpeedDisplay, advice_text, lang_code, reference_speed};
use beltcam_app::{BeltcamApp, app::Tab, i18n::Lang};
use beltcam_gcode::params::{self, CutterType, LaserProcess, Material, RouterInput};
use egui::accesskit::Role;
use egui_kittest::{Harness, kittest::Queryable};

fn harness(lang: Lang) -> Harness<'static, BeltcamApp> {
    let mut h = Harness::builder()
        .with_size(egui::vec2(1400.0, 1000.0))
        .build_eframe(move |cc| BeltcamApp::for_test(cc, Tab::Params, lang));
    h.run();
    h
}

/// Pixel snapshots need a GPU, so they are compared on developer machines only (not in CI).
fn snapshot(h: &mut Harness<'static, BeltcamApp>, name: &str) {
    if std::env::var_os("CI").is_none() {
        h.snapshot(name);
    }
}

fn page<'a>(h: &'a mut Harness<'static, BeltcamApp>) -> &'a mut ParamsPage {
    &mut h.state_mut().params
}

/// The four outputs the original shows, from the crate.
fn expected(input: &RouterInput) -> (String, String, String, String) {
    let a = params::recommend(input).unwrap();
    (a.dial.to_string(), a.rpm_text(), a.feed_text(), a.doc_text())
}

fn assert_outputs_shown(h: &Harness<'static, BeltcamApp>, input: &RouterInput) {
    let (dial, rpm, feed, doc) = expected(input);
    h.get_by_label(&dial);
    h.get_by_label(&rpm);
    h.get_by_label(&feed);
    h.get_by_label(&doc);
}

#[test]
fn starts_at_softwood_quarter_inch_two_flute_downcut() {
    let mut h = harness(Lang::En);
    assert_eq!(page(&mut h).input, RouterInput::default());
    h.get_by_label("Softwood / MDF");
    h.get_by_label("6.350 mm");
    h.get_by_label("4");
    h.get_by_label("22,000 RPM");
    h.get_by_label("F1200 ~ F1600");
    h.get_by_label("3.0 ~ 4.0 mm");
    h.get_by_label_contains("Down-cut presses chips down");
    assert!(h.query_by_label("Feed capped at F2000").is_none());
    snapshot(&mut h, "params_cnc_en");
}

#[test]
fn each_material_selects_its_bit_and_shows_the_crate_values() {
    let mut h = harness(Lang::En);
    for m in Material::ALL {
        page(&mut h).set_material(m);
        h.run();
        let input = RouterInput::for_material(m);
        assert_eq!(page(&mut h).input, input);
        h.get_by_label(&format!("{} mm", beltcam_gcode::fmt::js_to_fixed(input.diameter, 3)));
        assert_outputs_shown(&h, &input);
    }
}

#[test]
fn material_combo_box_changes_material_and_bit() {
    let mut h = harness(Lang::En);
    h.get_by_role(Role::ComboBox).click();
    h.run();
    // The option in the open popup (the reference table has a row with the same name).
    h.get_all_by_label("Acrylic / POM").next().unwrap().click();
    h.run();
    assert_eq!(page(&mut h).input, RouterInput::for_material(Material::Acrylic));
    h.get_by_label("F800 ~ F1100");
    h.get_by_label_contains("Up-cut lifts chips out");
}

#[test]
fn flute_buttons_scale_feed_and_show_the_f2000_cap() {
    let mut h = harness(Lang::En);
    for (button, feed) in [("1 Flute", "F1000 ~ F1300"), ("3 Flutes", "F1400 ~ F1900"), ("4 Flutes", "F1700 ~ F2000")] {
        h.get_by_label(button).click();
        h.run();
        h.get_by_label(feed);
    }
    assert_eq!(page(&mut h).input.flutes, 4);
    h.get_by_label("Feed capped at F2000");
    snapshot(&mut h, "params_capped_en");
    h.state_mut().lang = Lang::Ja;
    h.run();
    h.get_by_label("送り速度を上限 F2000 に制限しました");
    snapshot(&mut h, "params_capped_ja");
    h.get_by_label("2枚刃").click();
    h.run();
    assert!(h.query_by_label("送り速度を上限 F2000 に制限しました").is_none());
}

#[test]
fn cutter_buttons_change_feed_doc_and_tip() {
    let mut h = harness(Lang::En);
    h.get_by_label("Straight").click();
    h.run();
    assert_eq!(page(&mut h).input.cutter, CutterType::Straight);
    h.get_by_label("F1100 ~ F1400");
    h.get_by_label("2.7 ~ 3.6 mm");
    h.get_by_label("Straight bits exert no up or down force.");
    h.get_by_label("Up-cut").click();
    h.run();
    h.get_by_label("F1300 ~ F1700");
    h.get_by_label("3.0 ~ 4.0 mm");
}

#[test]
fn diameter_presets_and_slider_values() {
    let mut h = harness(Lang::En);
    h.get_by_label("1/8\" (or 3mm)").click();
    h.run();
    assert_eq!(page(&mut h).input.diameter, 3.175);
    h.get_by_label("3.175 mm");
    h.get_by_label("F800 ~ F1100");
    h.get_by_label("1.5 ~ 2.0 mm");
    h.get_by_label("1/4\" (or 6mm)").click();
    h.run();
    h.get_by_label("6.350 mm");
    // The slider is labelled and steps by 0.025 mm.
    h.get_by_label("Diameter");
    page(&mut h).input.diameter = 6.375;
    h.run();
    h.get_by_label("6.375 mm");
    for d in [1.0, 7.0] {
        page(&mut h).input.diameter = d;
        h.run();
        h.get_by_label(&format!("{d:.3} mm"));
    }
}

#[test]
fn extreme_inputs_match_the_crate() {
    let mut h = harness(Lang::En);
    let cases = [
        RouterInput { material: Material::Hardwood, diameter: 1.0, flutes: 1, cutter: CutterType::Straight },
        RouterInput { material: Material::DoubleColor, diameter: 1.0, flutes: 1, cutter: CutterType::Upcut },
        RouterInput { material: Material::Aluminum, diameter: 1.0, flutes: 1, cutter: CutterType::Upcut },
        RouterInput { material: Material::Aluminum, diameter: 7.0, flutes: 1, cutter: CutterType::Upcut },
        RouterInput { material: Material::Acrylic, diameter: 7.0, flutes: 4, cutter: CutterType::Upcut },
    ];
    for input in cases {
        page(&mut h).input = input.clone();
        h.run();
        assert_outputs_shown(&h, &input);
    }
    h.get_by_label("F1800 ~ F2000");
    // Acrylic with a 7 mm bit: the original showed "4.4 ~ 4.0 mm"; beltcam caps and says so.
    let input = RouterInput { material: Material::Acrylic, diameter: 7.0, flutes: 1, cutter: CutterType::Upcut };
    page(&mut h).input = input.clone();
    h.run();
    h.get_by_label("4.0 mm");
    h.get_by_label("Depth of cut limited to 4.0 mm per pass");
    let a = params::recommend(&input).unwrap();
    let d = a.diagnostics.with_code("params.doc_capped").next().unwrap();
    assert_eq!(advice_text(Lang::Zh, d), "下刀深度已限制為每刀 4.0 mm");
}

/// Every reachable slider position and button combination shows exactly the crate's result.
#[test]
fn whole_input_grid_matches_crate() {
    let mut h = harness(Lang::En);
    for m in Material::ALL {
        for d in [1.0, 2.0, 3.175, 4.5, 6.35, 7.0] {
            for z in 1..=4 {
                for c in [CutterType::Upcut, CutterType::Downcut, CutterType::Straight] {
                    let input = RouterInput { material: m, diameter: d, flutes: z, cutter: c };
                    page(&mut h).input = input.clone();
                    h.run();
                    assert_outputs_shown(&h, &input);
                    let capped = params::recommend(&input).unwrap().feed_capped;
                    assert_eq!(h.query_by_label("Feed capped at F2000").is_some(), capped, "{input:?}");
                }
            }
        }
    }
}

#[test]
fn reference_table_toggles_between_rpm_and_dial() {
    let mut h = harness(Lang::En);
    h.get_by_label("Spindle Speed (RPM)");
    for row in params::reference_table() {
        h.get_by_label(row.name.en);
        h.get_by_label_contains(row.note.en);
        assert!(!h.query_all_by_label(&reference_speed(row, SpeedDisplay::Rpm)).collect::<Vec<_>>().is_empty());
    }
    h.get_by_label("20,000 ~ 24,000");
    h.get_by_label("15,000");
    h.get_by_label("Switch to Makita Dial").click();
    h.run();
    assert_eq!(page(&mut h).speed_display, SpeedDisplay::Dial);
    // Column header and the calculator's output title.
    assert_eq!(h.query_all_by_label("Makita Dial").count(), 2);
    h.get_by_label("Switch to RPM");
    assert!(h.query_by_label("20,000 ~ 24,000").is_none());
    assert!(h.query_all_by_label("4 ~ 5").count() >= 1);
    snapshot(&mut h, "params_dial_en");
    // A language change keeps dial mode.
    h.state_mut().lang = Lang::Zh;
    h.run();
    h.get_by_label("切換為轉速 (RPM)");
    assert!(h.query_all_by_label("4 ~ 5").count() >= 1);
    snapshot(&mut h, "params_dial_zh");
    h.get_by_label("切換為轉速 (RPM)").click();
    h.run();
    h.get_by_label("主軸轉速 (RPM)");
}

#[test]
fn calculator_with_reference_tool_matches_reference_row() {
    let mut h = harness(Lang::En);
    for row in params::reference_table().iter().take(4) {
        page(&mut h).set_material(row.material);
        h.run();
        h.get_by_label(&format!("F{} ~ F{}", row.feed.0, row.feed.1));
    }
}

#[test]
fn laser_table_filters_and_shows_percent_and_s_value() {
    let mut h = harness(Lang::En);
    h.get_by_label("Laser").click();
    h.run();
    assert_eq!(page(&mut h).section, Section::Laser);
    h.get_by_label("10W 450nm Laser");
    for row in params::laser_rows(LaserProcess::Cut) {
        h.get_by_label(row.material.en);
    }
    h.get_by_label("3mm MDF Board");
    assert!(h.query_all_by_label("95%").count() >= 1);
    assert!(h.query_all_by_label("S242").count() >= 1); // 95% of 255
    assert!(h.query_by_label("Anodized Aluminum").is_none());
    snapshot(&mut h, "params_laser_cut_en");

    h.get_by_label("Engraving").click();
    h.run();
    assert_eq!(page(&mut h).laser_filter, LaserProcess::Engrave);
    for row in params::laser_rows(LaserProcess::Engrave) {
        h.get_by_label(row.material.en);
        assert!(h.query_all_by_label(&format!("{}%", row.power_percent)).count() >= 1);
        assert!(h.query_all_by_label(&format!("S{}", row.s_value())).count() >= 1);
    }
    h.get_by_label("Anodized Aluminum");
    assert!(h.query_by_label("3mm MDF Board").is_none());
    h.get_by_label("MDF Board");
    assert!(h.query_all_by_label("S77").count() >= 1); // 30%

    // The filter survives a language change and rows are translated.
    h.state_mut().lang = Lang::Ja;
    h.run();
    h.get_by_label("MDFボード");
    snapshot(&mut h, "params_laser_engrave_ja");
    h.get_by_label("切断").click();
    h.run();
    h.get_by_label("3 mm MDFボード");
    h.state_mut().lang = Lang::Zh;
    h.run();
    h.get_by_label("3mm MDF 密集板");
    snapshot(&mut h, "params_laser_cut_zh");

    // Back to CNC: the calculator state is kept.
    h.get_by_label("CNC").click();
    h.run();
    h.get_by_label("F1200 ~ F1600");
}

#[test]
fn every_language_translates_the_page() {
    let mut results = egui_kittest::SnapshotResults::new();
    for (lang, title, tip) in [
        (Lang::En, "Parameters Guide", "Down-cut"),
        (Lang::Zh, "參數指南", "下旋刀"),
        (Lang::Ja, "加工条件ガイド", "ダウンカット"),
    ] {
        let mut h = harness(lang);
        assert!(h.query_all_by_label(title).count() >= 1); // zh: also the tab name
        h.get_by_label_contains(params::CutterType::Downcut.tip().get(lang_code(lang)));
        assert!(params::CutterType::Downcut.tip().get(lang_code(lang)).starts_with(tip));
        for m in Material::ALL {
            // Reference table names (the drop-down only shows the selected one).
            let row = params::reference_table().iter().find(|r| r.material == m).unwrap();
            h.get_by_label(row.name.get(lang_code(lang)));
        }
        if lang != Lang::En {
            snapshot(&mut h, &format!("params_cnc_{}", lang_code(lang)));
        }
        h.get_by_label(beltcam_app::i18n::t(lang, "params.tab_laser")).click();
        h.run();
        for row in params::laser_rows(LaserProcess::Cut) {
            h.get_by_label(row.material.get(lang_code(lang)));
            assert!(h.query_all_by_label_contains(row.air.get(lang_code(lang))).count() >= 1);
        }
        results.extend_harness(&mut h);
    }
}

/// tools/fonts/subset.py builds the font from this crate's sources only, so the page source
/// must list every character of the crate's Chinese and Japanese text.
#[test]
fn page_source_lists_every_crate_glyph() {
    let source = include_str!("../src/pages/params.rs");
    let mut texts: Vec<&str> = Vec::new();
    let mut add = |l: params::Localized| texts.extend([l.en, l.zh, l.ja]);
    for m in Material::ALL {
        add(m.name());
    }
    for c in [CutterType::Upcut, CutterType::Downcut, CutterType::Straight] {
        add(c.name());
        add(c.tip());
    }
    for r in params::reference_table() {
        add(r.name);
        add(r.bit);
        add(r.note);
    }
    for r in params::laser_table() {
        add(r.material);
        add(r.process_name);
        add(r.air);
    }
    let missing: String = texts
        .iter()
        .flat_map(|s| s.chars())
        .filter(|c| !c.is_ascii() && !source.contains(*c))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    assert!(missing.is_empty(), "add these characters to the list at the end of params.rs: {missing}");
}
