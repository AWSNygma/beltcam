//! Step 3: operation, size and settings of the selected parts. Edits apply to every selected
//! part at once, field by field, so parts keep the settings that were not touched.

use beltcam_core::{Bounds, Severity};
use beltcam_cut::{CutSettings, Operation, PartJob};
use egui::{Color32, RichText};

use super::{CutPage, OPERATIONS, op_label, selected_indices};
use crate::i18n::{Lang, t};

impl CutPage {
    pub(super) fn editor_ui(&mut self, ui: &mut egui::Ui, lang: Lang) {
        ui.strong(RichText::new(t(lang, "cut.step3")).color(Color32::from_rgb(234, 88, 12)));
        let sel = selected_indices(&self.s.selected);
        if sel.is_empty() {
            ui.label(RichText::new(t(lang, "cut.selection_hint")).weak());
            return;
        }
        let ids: Vec<String> = sel.iter().take(12).map(|&i| self.s.parts[i].id.to_string()).collect();
        let more = if sel.len() > ids.len() { " …" } else { "" };
        ui.label(format!("{} ({}): #{}{more}", t(lang, "cut.selected"), sel.len(), ids.join(", #")));

        // Size of the selection, aspect locked. Either field resizes about the selection centre.
        let b = sel.iter().fold(Bounds::EMPTY, |b, &i| b.union(self.s.parts[i].bounds));
        let (mut w, mut h) = (b.width(), b.height());
        let mut scale = None;
        ui.label(RichText::new(t(lang, "cut.group_size")).small().weak());
        egui::Grid::new("cut_sel_size").num_columns(4).spacing([6.0, 4.0]).show(ui, |ui| {
            let l = ui.label(t(lang, "cut.width"));
            let r = ui
                .add_enabled(w > 1e-6, egui::DragValue::new(&mut w).range(0.01..=10000.0).speed(0.1).fixed_decimals(2));
            if r.labelled_by(l.id).changed() {
                scale = Some(w / b.width());
            }
            let l = ui.label(t(lang, "cut.height"));
            let r = ui
                .add_enabled(h > 1e-6, egui::DragValue::new(&mut h).range(0.01..=10000.0).speed(0.1).fixed_decimals(2));
            if r.labelled_by(l.id).changed() {
                scale = Some(h / b.height());
            }
            ui.end_row();
        });
        if let Some(s) = scale {
            self.resize_selection(s, b.center());
        }
        ui.add_space(4.0);

        let before = self.s.jobs[sel[0]].clone();
        let mut edit = before.clone();
        let max_s = self.job.laser_s_max;
        settings_ui(ui, lang, &mut edit, max_s);
        if edit.settings.use_tabs && edit.operation.is_milling() {
            self.tab_warnings_ui(ui, lang, &sel);
        }
        if edit != before {
            if edit.operation != before.operation {
                self.apply_operation(&sel, edit.operation);
            }
            for &i in &sel {
                apply_changed(&before.settings, &edit.settings, &mut self.s.jobs[i].settings);
            }
            self.template = edit.settings;
        }
    }

    fn tab_warnings_ui(&self, ui: &mut egui::Ui, lang: Lang, sel: &[usize]) {
        let ids: Vec<String> = sel.iter().map(|&i| self.s.parts[i].id.to_string()).collect();
        let diags = self.s.result.diagnostics();
        let warns: Vec<_> = diags
            .iter()
            .filter(|d| d.code.starts_with("cut.tab.") && d.severity >= Severity::Warning)
            .filter(|d| d.args.iter().any(|(k, v)| k == "part" && ids.contains(v)))
            .collect();
        if warns.is_empty() {
            return;
        }
        let yellow = Color32::from_rgb(250, 204, 21);
        egui::Frame::group(ui.style()).stroke(egui::Stroke::new(1.0, yellow)).show(ui, |ui| {
            ui.label(RichText::new(t(lang, "cut.tab_warnings")).strong().color(yellow));
            for d in warns {
                ui.label(RichText::new(format!("• {}", d.message)).color(yellow).small()).on_hover_text(&d.code);
            }
        });
    }
}

/// Operation and the settings it uses, as on GORDIX Studio's job panel plus plunge feed and
/// laser power.
fn settings_ui(ui: &mut egui::Ui, lang: Lang, edit: &mut PartJob, laser_s_max: f64) {
    ui.horizontal(|ui| {
        let l = ui.label(t(lang, "cut.mode"));
        egui::ComboBox::from_id_salt("cut_mode")
            .selected_text(op_label(lang, edit.operation))
            .show_ui(ui, |ui| {
                for op in OPERATIONS {
                    ui.selectable_value(&mut edit.operation, op, op_label(lang, op));
                }
            })
            .response
            .labelled_by(l.id);
    });
    let op = edit.operation;
    if op == Operation::None {
        return;
    }
    let s = &mut edit.settings;
    egui::Grid::new("cut_settings").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
        let row = |ui: &mut egui::Ui,
                   key: &str,
                   v: &mut f64,
                   range: std::ops::RangeInclusive<f64>,
                   speed: f64,
                   suffix: &str| {
            let l = ui.label(t(lang, key));
            ui.add(egui::DragValue::new(v).range(range).speed(speed).suffix(suffix)).labelled_by(l.id);
            ui.end_row();
        };
        if op.is_milling() {
            row(ui, "cut.tool", &mut s.tool_diameter, 0.1..=50.0, 0.01, " mm");
            row(ui, "cut.total_depth", &mut s.depth, 0.01..=100.0, 0.1, " mm");
            row(ui, "cut.step_down", &mut s.step_down, 0.01..=100.0, 0.1, " mm");
        }
        row(ui, "cut.feed", &mut s.feed, 1.0..=20000.0, 10.0, " mm/min");
        if op.is_milling() {
            row(ui, "cut.plunge", &mut s.plunge_feed, 1.0..=20000.0, 10.0, " mm/min");
        }
        if op == Operation::Pocket {
            let l = ui.label(t(lang, "cut.overlap"));
            ui.add(egui::DragValue::new(&mut s.overlap).range(0.1..=0.9).speed(0.01).fixed_decimals(2))
                .labelled_by(l.id);
            ui.end_row();
        }
        if op == Operation::Laser {
            let l = ui.label(t(lang, "cut.laser_power"));
            ui.add(egui::DragValue::new(&mut s.laser_power).range(0.0..=laser_s_max).speed(1.0)).labelled_by(l.id);
            ui.end_row();
        }
        let l = ui.label(format!("{} ⓘ", t(lang, "cut.resolution"))).on_hover_text(t(lang, "cut.resolution_help"));
        ui.add(egui::DragValue::new(&mut s.resolution).range(0.1..=10.0).speed(0.01).suffix(" mm"))
            .labelled_by(l.id)
            .on_hover_text(t(lang, "cut.resolution_help"));
        ui.end_row();
    });
    if op.is_milling() {
        ui.checkbox(&mut s.use_tabs, t(lang, "cut.use_tabs"));
        if s.use_tabs {
            egui::Grid::new("cut_tabs").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
                let l = ui.label(t(lang, "cut.tab_width"));
                ui.add(egui::DragValue::new(&mut s.tab_width).range(3.0..=8.0).speed(0.1).suffix(" mm"))
                    .labelled_by(l.id);
                ui.end_row();
                let l = ui.label(t(lang, "cut.tab_height"));
                ui.add(egui::DragValue::new(&mut s.tab_height).range(2.0..=6.0).speed(0.1).suffix(" mm"))
                    .labelled_by(l.id);
                ui.end_row();
            });
            ui.label(RichText::new(t(lang, "cut.tab_hint")).weak().small());
        }
    }
}

/// Copies the fields that differ between `before` and `after` into `target`.
fn apply_changed(before: &CutSettings, after: &CutSettings, target: &mut CutSettings) {
    macro_rules! copy {
        ($($f:ident),*) => {
            // Fails to compile when CutSettings gains a field that is not listed here.
            let CutSettings { $($f: _),* } = after;
            $(if before.$f != after.$f { target.$f = after.$f; })*
        };
    }
    copy!(
        tool_diameter,
        depth,
        step_down,
        feed,
        plunge_feed,
        overlap,
        resolution,
        use_tabs,
        tab_width,
        tab_height,
        laser_power
    );
}
