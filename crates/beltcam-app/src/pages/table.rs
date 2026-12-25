//! Table configurator: edit the five tables in `table.cfg` and see each table's shape and
//! working area. Replaces GORDIX Studio's `table_conf.html`.
//!
//! Differences from the original: the drawing is scaled to fit both the width and the height
//! (tall tables were cut off), impossible measurements are reported instead of being drawn
//! and saved silently, and loading a file lists every line it ignored or limited.

use beltcam_core::machine::{DIAGONAL_MAX, SIDE_MAX, SIDE_MIN, TABLE_COUNT, Table, TableConfig};
use beltcam_core::{Diagnostics, Point};
use egui::{Color32, Pos2, Sense, Stroke, Vec2};
use serde::{Deserialize, Serialize};

use crate::i18n::{Lang, t};
use crate::io::FileIo;
use crate::widgets;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TablePage {
    pub config: TableConfig,
    /// 0-based index of the table being edited.
    pub current: usize,
    #[serde(skip)]
    load_diags: Diagnostics,
}

impl TablePage {
    /// The selected table, for the other pages' working-area checks.
    pub fn context(&self) -> super::PageContext<'_> {
        let idx = self.current.min(TABLE_COUNT - 1);
        super::PageContext {
            table: &self.config.tables[idx],
            table_number: idx + 1,
            limits: beltcam_core::machine::MachineLimits::default(),
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, lang: Lang, io: &FileIo) {
        for f in io.take("table.cfg") {
            let text = String::from_utf8_lossy(&f.bytes);
            let (cfg, diags) = TableConfig::parse(&text);
            if !diags.has_errors() {
                self.config = cfg;
            }
            self.load_diags = diags;
        }

        ui.heading(t(lang, "table.heading"));
        ui.label(egui::RichText::new(t(lang, "table.help")).weak());
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button(t(lang, "table.load")).clicked() {
                io.open(ui.ctx(), "table.cfg", &[("table.cfg", &["cfg", "txt"])]);
            }
            if ui.button(t(lang, "table.save")).clicked() {
                io.save("table.cfg", self.config.to_cfg().into_bytes());
            }
            if ui.button(t(lang, "table.defaults")).clicked() {
                self.config = TableConfig::default();
                self.load_diags = Diagnostics::new();
            }
        });
        if !self.load_diags.is_empty() {
            widgets::diagnostics(ui, lang, &self.load_diags);
        }
        ui.separator();

        egui::Panel::left("table_list").resizable(false).default_size(220.0).show(ui, |ui| {
            ui.strong(t(lang, "table.list"));
            for i in 0..TABLE_COUNT {
                let tb = self.config.tables[i];
                let a = tb.work_area();
                let text = format!(
                    "TABLE {}   S {} × W {}\n{} {:.0} × {:.0} mm",
                    i + 1,
                    tb.s,
                    tb.w,
                    t(lang, "table.work_area"),
                    a.width(),
                    a.height()
                );
                if ui.selectable_label(self.current == i, text).clicked() {
                    self.current = i;
                }
            }
        });

        let idx = self.current.min(TABLE_COUNT - 1);
        egui::Panel::right("table_fields").resizable(false).default_size(260.0).show(ui, |ui| {
            let tb = &mut self.config.tables[idx];
            ui.strong(format!("{} {}", t(lang, "table.select"), idx + 1));
            egui::Grid::new("table_grid").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                for (key, v, max) in [
                    ("table.side_n", &mut tb.n, SIDE_MAX),
                    ("table.side_s", &mut tb.s, SIDE_MAX),
                    ("table.side_w", &mut tb.w, SIDE_MAX),
                    ("table.side_e", &mut tb.e, SIDE_MAX),
                    ("table.diag", &mut tb.d, DIAGONAL_MAX),
                ] {
                    let label = ui.label(t(lang, key));
                    let min = if key == "table.diag" { 0.0 } else { SIDE_MIN };
                    ui.add(egui::DragValue::new(v).range(min..=max).speed(1.0).suffix(" mm")).labelled_by(label.id);
                    ui.end_row();
                }
                for (key, v) in [("table.scale_x", &mut tb.scale_x), ("table.scale_y", &mut tb.scale_y)] {
                    let label = ui.label(t(lang, key));
                    ui.add(egui::DragValue::new(v).range(0.5..=1.5).speed(0.0005).fixed_decimals(4))
                        .labelled_by(label.id);
                    ui.end_row();
                }
            });
            ui.add_space(8.0);
            let a = tb.work_area();
            ui.label(format!("{}: X ±{:.0}  Y ±{:.0} mm", t(lang, "table.work_area"), a.max.x, a.max.y));
            ui.add_space(8.0);
            widgets::diagnostics(ui, lang, &tb.validate());
        });

        egui::CentralPanel::default().show(ui, |ui| draw_table(ui, &self.config.tables[idx]));
    }
}

/// Draws the table quadrilateral, its anchors and the working area, scaled to fit.
fn draw_table(ui: &mut egui::Ui, tb: &Table) {
    let size = ui.available_size().max(Vec2::new(200.0, 160.0));
    let (resp, painter) = ui.allocate_painter(size, Sense::hover());
    let rect = resp.rect.shrink2(Vec2::new(70.0, 30.0));
    let dark = ui.visuals().dark_mode;
    let Some(corners) = tb.corners() else {
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "⚠",
            egui::FontId::proportional(40.0),
            Color32::from_rgb(239, 68, 68),
        );
        return;
    };
    let centre = corners.iter().fold(Point::ZERO, |acc, &p| acc + p) * 0.25;
    let area = tb.work_area();
    let mut b = beltcam_core::Bounds::from_points(&corners);
    b.include(centre + area.min);
    b.include(centre + area.max);
    // Fit both dimensions (the original fitted width only, so tall tables ran off the canvas).
    let scale = (rect.width() / b.width() as f32).min(rect.height() / b.height() as f32);
    let origin = rect.center();
    let bc = b.center();
    let to = |p: Point| Pos2::new(origin.x + ((p.x - bc.x) as f32) * scale, origin.y - ((p.y - bc.y) as f32) * scale);

    let fill = if dark { Color32::from_rgb(30, 41, 59) } else { Color32::from_rgb(241, 245, 249) };
    let edge = if dark { Color32::from_gray(160) } else { Color32::from_gray(70) };
    let pts: Vec<Pos2> = corners.iter().map(|&p| to(p)).collect();
    painter.add(egui::Shape::convex_polygon(pts.clone(), fill, Stroke::new(2.0, edge)));
    painter.line_segment([to(corners[3]), to(corners[1])], Stroke::new(1.0, Color32::from_gray(120)));
    for p in &pts {
        painter.circle_filled(*p, 6.0, Color32::from_rgb(234, 88, 12));
    }
    // Labels sit just outside each side, pushed away from the table centre.
    let side_label = |a: Point, b: Point, text: String| {
        let mid = to(a.lerp(b, 0.5));
        let dir = (mid - to(centre)).normalized();
        // Anchor the text on the side facing the table so it never covers the edge.
        let align = if dir.x.abs() > dir.y.abs() {
            if dir.x > 0.0 { egui::Align2::LEFT_CENTER } else { egui::Align2::RIGHT_CENTER }
        } else if dir.y > 0.0 {
            egui::Align2::CENTER_TOP
        } else {
            egui::Align2::CENTER_BOTTOM
        };
        painter.text(mid + dir * 10.0, align, text, egui::FontId::monospace(12.0), edge);
    };
    side_label(corners[0], corners[1], format!("S {}", tb.s));
    side_label(corners[1], corners[2], format!("E {}", tb.e));
    side_label(corners[2], corners[3], format!("N {}", tb.n));
    side_label(corners[3], corners[0], format!("W {}", tb.w));

    let r = egui::Rect::from_two_pos(to(centre + area.min), to(centre + area.max));
    painter.rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(234, 88, 12, 40));
    painter.rect_stroke(r, 0.0, Stroke::new(1.5, Color32::from_rgb(234, 88, 12)), egui::StrokeKind::Middle);
    painter.text(
        r.center_top() + Vec2::new(0.0, 10.0),
        egui::Align2::CENTER_TOP,
        format!("{:.0} × {:.0} mm", area.width(), area.height()),
        egui::FontId::proportional(14.0),
        Color32::from_rgb(234, 88, 12),
    );
    painter.circle_stroke(to(centre), 4.0, Stroke::new(1.5, edge));
}
