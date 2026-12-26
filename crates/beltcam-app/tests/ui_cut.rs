//! Cut page: driven like a user (fixtures from tools/golden/fixtures/cnc, the same files the
//! GORDIX Studio web tests use), checked on the resulting G-code and on visible labels.
//! Snapshots go to tests/snapshots/cut_*.png (skipped when CI is set).

use beltcam_app::{BeltcamApp, app::Tab, i18n::Lang};
use beltcam_core::Point;
use beltcam_cut::Operation;
use egui_kittest::{Harness, kittest::Queryable};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/golden/fixtures/cnc/");

fn harness(lang: Lang) -> Harness<'static, BeltcamApp> {
    let mut h = Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .build_eframe(move |cc| BeltcamApp::for_test(cc, Tab::Cut, lang));
    h.run();
    h
}

fn load(h: &mut Harness<'static, BeltcamApp>, name: &str) {
    let bytes = std::fs::read(format!("{FIXTURES}{name}")).unwrap_or_else(|e| panic!("{name}: {e}"));
    h.state_mut().cut.load_bytes(name, bytes);
    h.run();
}

fn snapshot(h: &mut Harness<'static, BeltcamApp>, name: &str) {
    if std::env::var_os("CI").is_none() {
        h.snapshot(name);
    }
}

fn gcode(h: &Harness<'static, BeltcamApp>) -> String {
    h.state().cut.gcode().to_string()
}

fn count(gc: &str, line: &str) -> usize {
    gc.lines().filter(|l| l.trim() == line).count()
}

/// Picks `option` in the combo box labelled `label`.
fn choose(h: &mut Harness<'static, BeltcamApp>, label: &str, option: &str) {
    h.get_by_label(label).click();
    h.run();
    h.get_by_label(option).click();
    h.run();
}

/// Asserts at least one widget is named `label`. A slider and its number box, or a warning
/// shown both on the page and in the job panel, legitimately share a name.
fn has(h: &Harness<'static, BeltcamApp>, label: &str) {
    assert!(h.query_all_by_label(label).next().is_some(), "no widget named {label:?}");
}

/// Like [`has`] with a substring match.
fn has_contains(h: &Harness<'static, BeltcamApp>, label: &str) {
    assert!(h.query_all_by_label_contains(label).next().is_some(), "no widget containing {label:?}");
}

/// Sets the DragValue labelled `label`.
fn set_value(h: &mut Harness<'static, BeltcamApp>, label: &str, v: f64) {
    // A slider and its number box share the label; setting either sets the value.
    h.get_all_by_label(label).next().expect("value widget").set_value_accesskit(v);
    h.run();
}

/// Cutting moves (G1 with X or Y) as (x, y, z) after modal carry-over.
fn cut_points(gc: &str) -> Vec<(f64, f64, f64)> {
    let (mut x, mut y, mut z) = (0.0, 0.0, 0.0);
    let mut out = Vec::new();
    for l in gc.lines() {
        let mut has_xy = false;
        let words: Vec<&str> = l.split_whitespace().collect();
        for w in &words[1.min(words.len())..] {
            let v = w[1..].parse::<f64>().unwrap_or(f64::NAN);
            match w.as_bytes()[0] {
                b'X' => {
                    x = v;
                    has_xy = true
                }
                b'Y' => {
                    y = v;
                    has_xy = true
                }
                b'Z' => z = v,
                _ => {}
            }
        }
        if words.first() == Some(&"G1") && has_xy {
            out.push((x, y, z));
        }
    }
    out
}

/// Y of every G1 that moves only along X, tracking the position through G0 moves too.
fn horizontal_cuts(gc: &str) -> Vec<f64> {
    let (mut x, mut y) = (0.0, 0.0);
    let mut out = Vec::new();
    for l in gc.lines() {
        let words: Vec<&str> = l.split_whitespace().collect();
        let (mut nx, mut ny) = (x, y);
        for w in words.iter().skip(1) {
            let v = w[1..].parse::<f64>().unwrap_or(f64::NAN);
            match w.as_bytes()[0] {
                b'X' => nx = v,
                b'Y' => ny = v,
                _ => {}
            }
        }
        if words.first() == Some(&"G1") && ny == y && nx != x {
            out.push(y);
        }
        (x, y) = (nx, ny);
    }
    out
}

#[test]
fn dxf_opens_at_true_size_with_parts_grouped_by_containment() {
    let mut h = harness(Lang::En);
    h.get_by_label("No file chosen");
    h.get_by_label_contains("Please select a part");
    load(&mut h, "shapes.dxf");
    h.get_by_label("shapes.dxf");
    h.get_by_label("DXF drawing");
    h.get_by_label("100.00 × 50.00 mm");
    h.get_by_label("mm (declared by the file)");
    // The threshold is for bitmaps only.
    assert!(h.query_by_label("B/W Threshold").is_none());
    let parts = h.state().cut.parts();
    assert_eq!(parts.len(), 3);
    assert_eq!(parts.iter().map(|p| p.nesting_depth).collect::<Vec<_>>(), vec![0, 1, 1]);
    assert_eq!(parts.iter().map(|p| p.layer.as_str()).collect::<Vec<_>>(), vec!["Outline", "Holes", "Holes"]);
    assert!((parts[0].bounds.width() - 100.0).abs() < 1e-6 && parts[0].bounds.center().distance(Point::ZERO) < 1e-6);
    // Default grouping is by containment, collapsed.
    h.get_by_label("Nesting Depth #1");
    h.get_by_label("Nesting Depth #2");
    assert!(h.query_by_label_contains("Part 1").is_none());
    // Nothing cut yet: no program, nothing to save.
    assert!(gcode(&h).is_empty());
    h.get_by_label("Load a file and choose what to do with it.");
    snapshot(&mut h, "cut_loaded_en");

    h.get_by_label("Expand Nesting Depth #2").click();
    h.run();
    h.get_by_label("Part 2 (Nesting Depth #2)");
    h.get_by_label("Part 3 (Nesting Depth #2)");
    assert!(h.query_by_label_contains("Part 1").is_none());

    choose(&mut h, "Group By:", "Group by Layer");
    h.get_by_label("Layer: Holes");
    h.get_by_label("Layer: Outline");
    choose(&mut h, "Group By:", "No Grouping");
    h.get_by_label("Part 1 (Outline)");
    h.get_by_label("Part 2 (Holes)");
    h.get_by_label("100.0 × 50.0 mm");
}

#[test]
fn laser_job_gcode_name_and_original_estimate() {
    let mut h = harness(Lang::En);
    load(&mut h, "rect.dxf");
    h.get_by_label("All").click();
    h.run();
    h.get_by_label_contains("Selected parts (1)");
    choose(&mut h, "Process Mode", "Laser Cutting");
    set_value(&mut h, "Feed Rate (F)", 1000.0);
    let gc = gcode(&h);
    assert_eq!(gc.lines().take(4).collect::<Vec<_>>(), vec!["; CNC V4.0", "G21", "G90", "G0 X0 Y0 F2000"]);
    assert_eq!(gc.lines().last(), Some("G0 X0 Y0"));
    assert_eq!(count(&gc, "M03 S255"), 1);
    assert!(gc.lines().any(|l| l.starts_with("G1 X50.000 Y25.000")));
    assert_eq!(h.state().cut.file_name(), "rect.gcode");
    // GORDIX Studio shows 00:00:21 for this job (cnc.spec.js:586).
    h.get_by_label("Cut Converter estimate");
    h.get_by_label("00:00:21");
    // Feed edits apply at once (no Update click): 00:00:39 at F500.
    set_value(&mut h, "Feed Rate (F)", 500.0);
    h.get_by_label("00:00:39");
    assert!(gcode(&h).lines().find(|l| l.starts_with("G1")).unwrap().ends_with(" F500"));
    h.get_by_label("Save G-code…");

    // Laser max S limits the power.
    h.get_by_label("Whole job").click();
    h.run();
    set_value(&mut h, "Laser max S", 100.0);
    assert_eq!(count(&gcode(&h), "M03 S100"), 1);
    snapshot(&mut h, "cut_laser_en");
}

#[test]
fn outside_milling_offsets_steps_down_and_matches_the_original_time() {
    let mut h = harness(Lang::En);
    load(&mut h, "rect.dxf");
    h.get_by_label("All").click();
    h.run();
    choose(&mut h, "Process Mode", "Mill Outside");
    let gc = gcode(&h);
    let c = cut_points(&gc);
    let mut zs: Vec<f64> = c.iter().map(|p| p.2).collect();
    zs.sort_by(f64::total_cmp);
    zs.dedup();
    assert_eq!(zs, vec![-3.0, -2.0, -1.0]);
    let r = 6.35 / 2.0;
    let max_x = c.iter().map(|p| p.0).fold(f64::MIN, f64::max);
    assert!((max_x - (50.0 + r)).abs() < 0.01, "{max_x}");
    assert!(gc.lines().any(|l| l == "G0 Z2.000"));
    h.get_by_label("00:01:02");

    // Job-wide safe Z.
    h.get_by_label("Whole job").click();
    h.run();
    set_value(&mut h, "Safe Z", 5.0);
    assert!(gcode(&h).lines().any(|l| l == "G0 Z5.000"));
    assert!(!gcode(&h).lines().any(|l| l == "G0 Z2.000"));
    snapshot(&mut h, "cut_outside_en");
}

#[test]
fn total_width_rotation_mirror_and_position() {
    let mut h = harness(Lang::En);
    load(&mut h, "rect.dxf");
    h.get_by_label("Scale to Total Width").click();
    h.run();
    set_value(&mut h, "Total Width", 250.0);
    let b = h.state().cut.parts()[0].bounds;
    assert!((b.width() - 250.0).abs() < 1e-6 && (b.height() - 125.0).abs() < 1e-6);
    // The height field is aspect-locked to the width.
    set_value(&mut h, "Height", 50.0);
    let b = h.state().cut.parts()[0].bounds;
    assert!((b.width() - 100.0).abs() < 1e-6 && (b.height() - 50.0).abs() < 1e-6);
    // Total Width is the width on the table, after rotation.
    set_value(&mut h, "Rotation", 90.0);
    let b = h.state().cut.parts()[0].bounds;
    assert!((b.width() - 100.0).abs() < 1e-6 && (b.height() - 200.0).abs() < 1e-6, "{b:?}");
    h.get_by_label("True size (as in the file)").click();
    h.run();
    let b = h.state().cut.parts()[0].bounds;
    assert!((b.width() - 50.0).abs() < 1e-6 && (b.height() - 100.0).abs() < 1e-6);
    h.get_by_label("Centre at X / Y").click();
    h.run();
    set_value(&mut h, "X", 30.0);
    set_value(&mut h, "Y", -20.0);
    let b = h.state().cut.parts()[0].bounds;
    assert!(b.center().distance(Point::new(30.0, -20.0)) < 1e-6);
    h.get_by_label("Mirror (flip left-right)").click();
    h.run();
    assert!(h.state().cut.parts()[0].bounds.center().distance(Point::new(30.0, -20.0)) < 1e-6);
    snapshot(&mut h, "cut_placement_en");
}

#[test]
fn selection_resize_keeps_aspect_and_accepts_a_height() {
    let mut h = harness(Lang::En);
    load(&mut h, "rect.dxf");
    h.get_by_label("All").click();
    h.run();
    set_value(&mut h, "Width", 200.0);
    let b = h.state().cut.parts()[0].bounds;
    assert!((b.width() - 200.0).abs() < 1e-6 && (b.height() - 100.0).abs() < 1e-6);
    // GORDIX Studio ignored a typed height (cnc.spec.js:811); here it resizes.
    set_value(&mut h, "Height", 25.0);
    let b = h.state().cut.parts()[0].bounds;
    assert!((b.width() - 50.0).abs() < 1e-6 && (b.height() - 25.0).abs() < 1e-6);
    assert!(b.center().distance(Point::ZERO) < 1e-6);
    choose(&mut h, "Process Mode", "Mill Outside");
    let max_x = cut_points(&gcode(&h)).iter().map(|p| p.0).fold(f64::MIN, f64::max);
    assert!((max_x - (25.0 + 6.35 / 2.0)).abs() < 0.01);
    h.get_by_label("Reset part sizes").click();
    h.run();
    assert!((h.state().cut.parts()[0].bounds.width() - 100.0).abs() < 1e-6);
}

#[test]
fn hidden_parts_are_skipped_and_not_cut() {
    let mut h = harness(Lang::En);
    load(&mut h, "shapes.dxf");
    choose(&mut h, "Group By:", "No Grouping");
    h.get_by_label("Hide (not cut): Part 2 (Holes)").click();
    h.run();
    h.get_by_label("Show: Part 2 (Holes)");
    h.get_by_label("All").click();
    h.run();
    assert_eq!(h.state().cut.selection(), vec![0, 2]);
    choose(&mut h, "Process Mode", "Laser Cutting");
    let gc = gcode(&h);
    assert_eq!(count(&gc, "M03 S255"), 2);
    // The hidden circle (centre -25,0, r10) is not cut.
    assert!(!cut_points(&gc).iter().any(|p| ((p.0 + 25.0).hypot(p.1) - 10.0).abs() < 0.05));
    h.get_by_label("Invert").click();
    h.run();
    assert_eq!(h.state().cut.selection(), Vec::<usize>::new());
    h.get_by_label("Show: Part 2 (Holes)").click();
    h.run();
    h.get_by_label("Invert").click();
    h.run();
    assert_eq!(h.state().cut.selection(), vec![0, 1, 2]);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "None").click();
    h.run();
    assert!(h.state().cut.selection().is_empty());
}

#[test]
fn group_selection_quick_apply_and_method_grouping_set_machining_order() {
    let mut h = harness(Lang::En);
    load(&mut h, "shapes.dxf");
    // Group checkbox selects the group; the size shown is the combined box of the holes.
    h.get_by_label("Select Nesting Depth #2").click();
    h.run();
    assert_eq!(h.state().cut.selection(), vec![1, 2]);
    let w: f64 = h.get_by_label("Width").value().unwrap().parse().unwrap();
    assert!((w - 70.0).abs() < 0.05, "{w}");
    // Clicking the group name toggles it off again.
    h.get_by_label("Nesting Depth #2").click();
    h.run();
    assert!(h.state().cut.selection().is_empty());

    // Quick apply per group.
    let quick = h.query_all_by_label("Quick Apply").collect::<Vec<_>>().len();
    assert_eq!(quick, 2);
    h.query_all_by_label("Quick Apply").nth(1).unwrap().click();
    h.run();
    h.get_by_label("Mill Inside").click();
    h.run();
    h.query_all_by_label("Quick Apply").next().unwrap().click();
    h.run();
    h.get_by_label("Mill Outside").click();
    h.run();
    let ops: Vec<Operation> = h.state().cut.part_jobs().iter().map(|j| j.operation).collect();
    assert_eq!(ops, vec![Operation::Outside, Operation::Inside, Operation::Inside]);

    // The slot alone to laser through the job panel.
    choose(&mut h, "Group By:", "No Grouping");
    h.get_by_label("Part 3 (Holes)").click();
    h.run();
    has(&h, "Mill Inside");
    choose(&mut h, "Process Mode", "Laser Cutting");
    choose(&mut h, "Group By:", "Group by Method");
    has(&h, "Laser Cutting");
    has(&h, "Mill Outside");
    let gc = gcode(&h);
    let c = cut_points(&gc);
    let r = 6.35 / 2.0;
    let first_laser = c.iter().position(|p| p.2 == 0.0).unwrap();
    let first_hole = c.iter().position(|p| (((p.0 + 25.0).hypot(p.1)) - (10.0 - r)).abs() < 0.02).unwrap();
    let first_plate = c.iter().position(|p| p.0.abs() > 53.0 || p.1.abs() > 28.0).unwrap();
    assert!(first_laser < first_hole && first_hole < first_plate);
    assert_eq!(count(&gc, "M03 S255"), 1);
    snapshot(&mut h, "cut_methods_en");
}

#[test]
fn suggest_operations_cuts_outlines_outside_and_holes_inside() {
    let mut h = harness(Lang::En);
    load(&mut h, "shapes.dxf");
    h.get_by_label("Suggest operations").click();
    h.run();
    let ops: Vec<Operation> = h.state().cut.part_jobs().iter().map(|j| j.operation).collect();
    assert_eq!(ops, vec![Operation::Outside, Operation::Inside, Operation::Inside]);
    assert!(!gcode(&h).is_empty());
}

#[test]
fn tab_warnings_are_shown_for_the_selection_and_clear_live() {
    let mut h = harness(Lang::En);
    load(&mut h, "rect.dxf");
    h.get_by_label("All").click();
    h.run();
    choose(&mut h, "Process Mode", "Mill Outside");
    assert!(h.query_by_label("Tab Width (3~8mm)").is_none());
    h.get_by_label("Enable Tabs (Bridge)").click();
    h.run();
    h.get_by_label("Tab Width (3~8mm)");
    // Default depth 3 and tab height 3: the tab reaches the surface.
    h.get_by_label("⚠ Tab warnings");
    has_contains(&h, "tab height 3 mm >= cutting depth 3 mm");
    snapshot(&mut h, "cut_tabs_en");
    set_value(&mut h, "Total Depth", 6.0);
    assert!(h.query_by_label("⚠ Tab warnings").is_none());
    // Depth 6, step 2, tab height 2: three tabs on the Z-6 pass only.
    set_value(&mut h, "Step Down", 2.0);
    set_value(&mut h, "Tab Height (2~6mm)", 2.0);
    let gc = gcode(&h);
    let rises = gc.lines().filter(|l| l.starts_with("G1 X") && l.contains("Z-4.000")).count();
    assert!(rises >= 3, "{gc}");

    h.get_by_label("日本語").click();
    h.run();
    // Tab height is 2 mm now, so a 2 mm depth makes the tab reach the surface again.
    set_value(&mut h, "加工深さ", 2.0);
    h.get_by_label("⚠ タブに関する警告");
    snapshot(&mut h, "cut_tabs_ja");
}

#[test]
fn pocket_settings_and_stay_down_links() {
    let mut h = harness(Lang::En);
    load(&mut h, "pocket.dxf");
    h.get_by_label("All").click();
    h.run();
    choose(&mut h, "Process Mode", "Mill Pocket");
    set_value(&mut h, "Tool Diameter", 6.0);
    set_value(&mut h, "Total Depth", 2.0);
    let gc = gcode(&h);
    let c = cut_points(&gc);
    let max_x = c.iter().map(|p| p.0).fold(f64::MIN, f64::max);
    assert!((max_x - 17.0).abs() < 0.01, "{max_x}");
    // Pocket scan rows: horizontal cutting moves, measured from wherever the tool was (the
    // tool lifts between rows by default, so rows start after a G0, not another G1).
    let mut ys: Vec<i64> =
        horizontal_cuts(&gc).into_iter().filter(|y| y.abs() < 11.9).map(|y| (y * 100.0) as i64).collect();
    ys.sort();
    ys.dedup();
    assert_eq!(ys, vec![-1050, -750, -450, -150, 150, 450, 750, 1050]);
    // At overlap 0.5 each link to the next row stays on cleared material, so stay-down can
    // skip the lift. (At 0.25 the rows are 4.5 mm apart with a 6 mm bit, the link would end in
    // uncut material, and beltcam lifts either way.)
    let retracts_off = count(&gcode(&h), "G0 Z2.000");
    h.get_by_label("Whole job").click();
    h.run();
    h.get_by_label("Stay down inside cleared pockets").click();
    h.run();
    let retracts_on = count(&gcode(&h), "G0 Z2.000");
    assert!(retracts_on < retracts_off, "{retracts_on} vs {retracts_off}");
    set_value(&mut h, "Overlap Ratio", 0.25);
    // Two passes (depth 2, step 1) repeat the same rows; check the distinct rows are 4.5 mm apart.
    let mut ys: Vec<i64> = horizontal_cuts(&gcode(&h))
        .into_iter()
        .filter(|y| y.abs() < 11.9)
        .map(|y| (y * 100.0).round() as i64)
        .collect();
    ys.sort();
    ys.dedup();
    assert_eq!(ys, vec![-975, -525, -75, 375, 825]);
}

#[test]
fn bitmaps_are_traced_with_threshold_and_image_width() {
    let mut h = harness(Lang::En);
    load(&mut h, "rect-hole.png");
    h.get_by_label("Bitmap, traced");
    h.get_by_label("200 × 100 px");
    has(&h, "B/W Threshold");
    set_value(&mut h, "Image width", 100.0);
    let parts = h.state().cut.parts();
    assert_eq!(parts.len(), 2);
    assert!((parts[0].bounds.width() - 80.0).abs() < 1.0 && (parts[0].bounds.height() - 30.0).abs() < 1.0);
    assert!((parts[1].bounds.width() - 20.0).abs() < 1.0);
    assert_eq!(parts.iter().map(|p| p.nesting_depth).collect::<Vec<_>>(), vec![0, 1]);
    h.get_by_label("All").click();
    h.run();
    choose(&mut h, "Process Mode", "Laser Cutting");
    assert_eq!(count(&gcode(&h), "M03 S255"), 2);
    assert_eq!(h.state().cut.file_name(), "rect-hole.gcode");
    snapshot(&mut h, "cut_bitmap_en");

    load(&mut h, "two-gray.png");
    assert_eq!(h.state().cut.parts().len(), 1);
    set_value(&mut h, "B/W Threshold", 200.0);
    assert_eq!(h.state().cut.parts().len(), 2);
    set_value(&mut h, "B/W Threshold", 100.0);
    assert_eq!(h.state().cut.parts().len(), 1);

    for f in ["rect.jpg", "rect.bmp", "rect.webp"] {
        load(&mut h, f);
        set_value(&mut h, "Image width", 50.0);
        let p = h.state().cut.parts();
        assert_eq!(p.len(), 1, "{f}");
        assert!((p[0].bounds.width() - 40.0).abs() < 1.0 && (p[0].bounds.height() - 15.0).abs() < 1.0, "{f}");
    }
    load(&mut h, "blank.png");
    assert!(h.state().cut.parts().is_empty());
    h.get_by_label("The file has no paths to cut.");
}

#[test]
fn svg_physical_size_and_unreadable_files() {
    let mut h = harness(Lang::En);
    load(&mut h, "units-in.svg");
    h.get_by_label("SVG drawing");
    h.get_by_label("50.80 × 25.40 mm");
    load(&mut h, "broken.svg");
    h.get_by_label_contains("Could not read the file");
    assert!(h.state().cut.parts().is_empty());
    load(&mut h, "notes.txt");
    h.get_by_label_contains("unsupported file type");
    load(&mut h, "empty.dxf");
    assert!(h.state().cut.parts().is_empty());
    assert!(h.state().cut.import_diagnostics().iter().any(|d| d.code == "import.empty"));
    // Loading an empty file after a real one clears the old parts (the page kept them).
    load(&mut h, "rect.dxf");
    assert_eq!(h.state().cut.parts().len(), 1);
    load(&mut h, "empty.dxf");
    assert!(h.state().cut.parts().is_empty());
    assert!(gcode(&h).is_empty());
}

/// Four separate LINEs forming a 40 × 20 rectangle, as CAD programs often export it.
fn four_lines_dxf() -> Vec<u8> {
    let line = |x1: f64, y1: f64, x2: f64, y2: f64| format!("0\nLINE\n8\n0\n10\n{x1}\n20\n{y1}\n11\n{x2}\n21\n{y2}\n");
    let body =
        [line(0., 0., 40., 0.), line(40., 0., 40., 20.), line(0., 20., 40., 20.), line(0., 0., 0., 20.)].concat();
    format!("0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n{body}0\nENDSEC\n0\nEOF\n")
        .into_bytes()
}

#[test]
fn join_open_paths_makes_one_closed_part() {
    let mut h = harness(Lang::En);
    h.state_mut().cut.load_bytes("lines.dxf", four_lines_dxf());
    h.run();
    let p = h.state().cut.parts();
    assert_eq!(p.len(), 1);
    assert!(p[0].is_closed());
    h.get_by_label("Joins made");
    h.get_by_label("Join open paths").click();
    h.run();
    let p = h.state().cut.parts();
    assert_eq!(p.len(), 4);
    assert!(p.iter().all(|p| !p.is_closed()));
}

#[test]
fn clicking_a_part_in_the_preview_selects_it() {
    let mut h = harness(Lang::En);
    load(&mut h, "shapes.dxf");
    let click = |h: &mut Harness<'static, BeltcamApp>, at: Point, modifiers: egui::Modifiers| {
        let pos = h.state().cut.preview_pos(at).expect("preview drawn");
        h.hover_at(pos);
        h.event_modifiers(
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers },
            modifiers,
        );
        h.event_modifiers(
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers },
            modifiers,
        );
        h.run();
    };
    // Inside the dia-20 hole: the hole, the innermost part around the point.
    click(&mut h, Point::new(-25.0, 0.0), egui::Modifiers::NONE);
    assert_eq!(h.state().cut.selection(), vec![1]);
    h.get_by_label_contains("Selected parts (1): #2");
    // On the plate edge, with Shift: added.
    click(&mut h, Point::new(50.0, 0.0), egui::Modifiers::SHIFT);
    assert_eq!(h.state().cut.selection(), vec![0, 1]);
    snapshot(&mut h, "cut_preview_select_en");
    // Plain click on the plate: only the plate.
    click(&mut h, Point::new(0.0, 20.0), egui::Modifiers::NONE);
    assert_eq!(h.state().cut.selection(), vec![0]);
    // Outside everything: cleared.
    click(&mut h, Point::new(0.0, 60.0), egui::Modifiers::NONE);
    assert!(h.state().cut.selection().is_empty());
}

#[test]
fn labels_and_groups_translate() {
    let mut results = egui_kittest::SnapshotResults::new();
    for (lang, depth, suggest, expand, part, name) in [
        (Lang::Zh, "深度階層 #1", "建議加工方式", "展開 深度階層 #1", "零件 1 (深度階層 #1)", "zh"),
        (Lang::Ja, "入れ子階層 #1", "加工方法を提案", "展開 入れ子階層 #1", "パーツ 1 (入れ子階層 #1)", "ja"),
    ] {
        let mut h = harness(lang);
        load(&mut h, "shapes.dxf");
        h.get_by_label(depth);
        h.get_by_label(suggest).click();
        h.run();
        h.get_by_label(expand).click();
        h.run();
        h.get_by_label(part).click();
        h.run();
        snapshot(&mut h, &format!("cut_loaded_{name}"));
        results.extend_harness(&mut h);
    }
}

#[test]
fn page_state_round_trips_through_serde() {
    let mut h = harness(Lang::En);
    load(&mut h, "rect.dxf");
    h.get_by_label("Scale to Total Width").click();
    h.run();
    let json = serde_json::to_string(&h.state().cut).unwrap();
    let back: beltcam_app::pages::cut::CutPage = serde_json::from_str(&json).unwrap();
    assert!(back.place.fit_width);
    assert!(back.parts().is_empty(), "file contents are not saved");
}
