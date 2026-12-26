//! The part list: grouping, selection, hiding and quick apply per group.

use beltcam_cut::{CutJob, GroupBy, Operation, PartGroup, group_parts};
use egui::{Color32, RichText, Sense};

use super::{CutPage, OPERATIONS, kind_label, op_label};
use crate::i18n::{Lang, t};

/// What a click in the list asks for; applied after the list is drawn.
enum Action {
    Toggle(usize),
    /// Select (true) or deselect the parts.
    Select(Vec<usize>, bool),
    /// Hide (true) or show the parts.
    Hide(Vec<usize>, bool),
    Apply(Vec<usize>, Operation),
    Expand(String),
}

impl CutPage {
    pub(super) fn list_ui(&mut self, ui: &mut egui::Ui, lang: Lang) {
        if !matches!(self.s.base, Some(Ok(_))) {
            return;
        }
        ui.strong(RichText::new(t(lang, "cut.step2")).color(Color32::from_rgb(234, 88, 12)));
        if self.s.parts.is_empty() {
            ui.label(RichText::new(t(lang, "cut.no_parts")).weak());
            return;
        }
        let n = self.s.parts.len();
        let mut actions = Vec::new();
        ui.horizontal(|ui| {
            let l = ui.label(t(lang, "cut.group_by"));
            let current = group_by_label(lang, self.group_by);
            egui::ComboBox::from_id_salt("cut_group_by")
                .selected_text(current)
                .show_ui(ui, |ui| {
                    for g in [GroupBy::None, GroupBy::Layer, GroupBy::Method, GroupBy::Containment] {
                        ui.selectable_value(&mut self.group_by, g, group_by_label(lang, g));
                    }
                })
                .response
                .labelled_by(l.id);
        });
        ui.horizontal_wrapped(|ui| {
            let visible: Vec<usize> = (0..n).filter(|&i| !self.s.hidden[i]).collect();
            ui.label(t(lang, "cut.select"));
            if ui.button(t(lang, "cut.select_all")).clicked() {
                actions.push(Action::Select(visible.clone(), true));
            }
            if ui.button(t(lang, "cut.select_none")).clicked() {
                actions.push(Action::Select((0..n).collect(), false));
            }
            if ui.button(t(lang, "cut.invert")).clicked() {
                let (on, off): (Vec<usize>, Vec<usize>) = visible.iter().partition(|&&i| self.s.selected[i]);
                actions.push(Action::Select(on, false));
                actions.push(Action::Select(off, true));
            }
            if ui.button(t(lang, "cut.suggest")).on_hover_text(t(lang, "cut.suggest_help")).clicked() {
                for &i in &visible {
                    actions.push(Action::Apply(vec![i], self.s.parts[i].suggested_operation()));
                }
            }
        });
        ui.label(RichText::new(t(lang, "cut.click_hint")).weak().small());
        ui.add_space(2.0);

        let job = CutJob { parts: self.s.jobs.clone(), ..Default::default() };
        let groups = group_parts(&self.s.parts, &job, self.group_by);
        for g in &groups {
            if self.group_by == GroupBy::None {
                for &i in &g.parts {
                    self.card_ui(ui, lang, i, g, &mut actions);
                }
                continue;
            }
            self.group_header_ui(ui, lang, g, &mut actions);
            if self.s.expanded.contains(&g.key) {
                ui.indent(("cut_group", &g.key), |ui| {
                    for &i in &g.parts {
                        self.card_ui(ui, lang, i, g, &mut actions);
                    }
                });
            }
        }

        for a in actions {
            match a {
                Action::Toggle(i) => self.s.selected[i] = !self.s.selected[i],
                Action::Select(v, on) => {
                    for i in v {
                        self.s.selected[i] = on && !self.s.hidden[i];
                    }
                }
                Action::Hide(v, hide) => {
                    for i in v {
                        self.s.hidden[i] = hide;
                        if hide {
                            self.s.selected[i] = false;
                        }
                    }
                }
                Action::Apply(v, op) => self.apply_operation(&v, op),
                Action::Expand(key) => {
                    if !self.s.expanded.remove(&key) {
                        self.s.expanded.insert(key);
                    }
                }
            }
        }
    }

    /// Gives the parts `op` (keeping their settings). Parts given "Mill Pocket" together are
    /// pocketed together, as on GORDIX Studio.
    pub(super) fn apply_operation(&mut self, parts: &[usize], op: Operation) {
        let group = (op == Operation::Pocket).then(|| {
            self.s.next_pocket_group += 1;
            self.s.next_pocket_group
        });
        for &i in parts {
            let j = &mut self.s.jobs[i];
            j.operation = op;
            if let Some(g) = group {
                j.pocket_group = g;
            }
        }
    }

    fn group_name(&self, lang: Lang, g: &PartGroup) -> String {
        if let Some(d) = g.depth {
            format!("{} #{}", t(lang, "cut.depth_level"), d + 1)
        } else if let Some(l) = &g.layer {
            format!("{}: {l}", t(lang, "cut.layer"))
        } else if let Some(op) = g.operation {
            op_label(lang, op).to_string()
        } else {
            String::new()
        }
    }

    fn group_header_ui(&self, ui: &mut egui::Ui, lang: Lang, g: &PartGroup, actions: &mut Vec<Action>) {
        let visible: Vec<usize> = g.parts.iter().copied().filter(|&i| !self.s.hidden[i]).collect();
        let n_sel = g.parts.iter().filter(|&&i| self.s.selected[i]).count();
        let all = !visible.is_empty() && n_sel == visible.len();
        let name = self.group_name(lang, g);
        ui.horizontal(|ui| {
            let open = self.s.expanded.contains(&g.key);
            let (arrow, tip) = if open { ("▼", "cut.collapse") } else { ("▶", "cut.expand") };
            let label = format!("{} {name}", t(lang, tip));
            if ui.small_button(arrow).on_hover_text(&label).accessible_name(label).clicked() {
                actions.push(Action::Expand(g.key.clone()));
            }
            let mut checked = all;
            let r = ui
                .add(egui::Checkbox::without_text(&mut checked).indeterminate(n_sel > 0 && !all))
                .on_hover_text(format!("{} {name}", t(lang, "cut.select")))
                .accessible_name(format!("{} {name}", t(lang, "cut.select")));
            let r2 = ui.add(egui::Label::new(RichText::new(&name).strong()).sense(Sense::click()));
            if r.clicked() || r2.clicked() {
                actions.push(Action::Select(if all { g.parts.clone() } else { visible.clone() }, !all));
            }
            ui.label(RichText::new(format!("({})", g.parts.len())).weak());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let any_visible = !visible.is_empty();
                let tip = if any_visible { t(lang, "cut.hide") } else { t(lang, "cut.show") };
                let label = format!("{tip}: {name}");
                if eye_button(ui, any_visible).on_hover_text(&label).accessible_name(label).clicked() {
                    actions.push(Action::Hide(g.parts.clone(), any_visible));
                }
            });
        });
        // Quick apply gets its own row so the group name and count stay readable.
        ui.horizontal(|ui| {
            ui.add_space(28.0);
            let mut pick = None;
            let l = ui.label(RichText::new(t(lang, "cut.quick_apply")).small().weak());
            egui::ComboBox::from_id_salt(("cut_quick", &g.key))
                .width(150.0)
                .selected_text("—")
                .show_ui(ui, |ui| {
                    for op in OPERATIONS {
                        if ui.selectable_label(false, op_label(lang, op)).clicked() {
                            pick = Some(op);
                        }
                    }
                })
                .response
                .labelled_by(l.id);
            if let Some(op) = pick {
                actions.push(Action::Apply(visible.clone(), op));
            }
        });
    }

    fn card_ui(&self, ui: &mut egui::Ui, lang: Lang, i: usize, g: &PartGroup, actions: &mut Vec<Action>) {
        let p = &self.s.parts[i];
        let hidden = self.s.hidden[i];
        let selected = self.s.selected[i];
        let suffix = match self.group_by {
            GroupBy::None => {
                if p.layer.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", p.layer)
                }
            }
            GroupBy::Layer => format!(" ({})", g.layer.clone().unwrap_or_default()),
            _ => format!(" ({})", self.group_name(lang, g)),
        };
        let title = format!("{} {}{suffix}", t(lang, "cut.part"), p.id);
        ui.horizontal(|ui| {
            let mut c = selected;
            if ui
                .add_enabled(!hidden, egui::Checkbox::without_text(&mut c))
                .on_hover_text(format!("{} {title}", t(lang, "cut.select")))
                .clicked()
            {
                actions.push(Action::Toggle(i));
            }
            let text = if hidden { RichText::new(&title).weak().strikethrough() } else { RichText::new(&title) };
            if ui.add_enabled(!hidden, egui::Button::selectable(selected, text)).clicked() {
                actions.push(Action::Toggle(i));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let tip = if hidden { t(lang, "cut.show") } else { t(lang, "cut.hide") };
                let label = format!("{tip}: {title}");
                if eye_button(ui, !hidden).on_hover_text(&label).accessible_name(label).clicked() {
                    actions.push(Action::Hide(vec![i], !hidden));
                }
            });
        });
        let op = self.s.jobs[i].operation;
        let color = if op == Operation::None { ui.visuals().weak_text_color() } else { Color32::from_rgb(234, 88, 12) };
        ui.horizontal(|ui| {
            ui.add_space(24.0);
            ui.label(
                RichText::new(format!("{:.1} × {:.1} mm", p.bounds.width(), p.bounds.height())).monospace().small(),
            );
            ui.label(RichText::new(op_label(lang, op)).small().color(color));
            ui.label(RichText::new(kind_label(lang, p.kind)).small().weak());
        });
    }
}

fn group_by_label(lang: Lang, g: GroupBy) -> &'static str {
    t(
        lang,
        match g {
            GroupBy::None => "cut.group_none",
            GroupBy::Layer => "cut.group_layer",
            GroupBy::Method => "cut.group_method",
            GroupBy::Containment => "cut.group_containment",
        },
    )
}

/// Eye toggle: filled when the parts are shown.
fn eye_button(ui: &mut egui::Ui, shown: bool) -> egui::Response {
    let text = if shown { RichText::new("◉") } else { RichText::new("○").weak() };
    ui.add(egui::Button::new(text).small().selected(!shown))
}
