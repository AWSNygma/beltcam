//! The panel every tool page uses to show its result: the 2D preview of the parsed G-code,
//! the job summary (size, depth, time), every diagnostic, and the save button.
//!
//! Pages call [`JobResult::from_output`] (or [`JobResult::from_error`]) whenever their settings
//! change, then [`JobPanel::ui`] each frame. Everything shown comes from parsing the exact text
//! that will be saved.

use beltcam_core::{Diagnostic, Diagnostics, JobOutput, Path, Severity};
use beltcam_gcode::{Analysis, LintContext, analyze};
use egui::{Color32, RichText};

use crate::i18n::{self, Lang, t};
use crate::io::FileIo;
use crate::pages::PageContext;
use crate::preview::{self, Layers, View};

/// UI text used by the job panel.
pub const TEXT: i18n::Table = &[
    ("job.save", "Save G-code…", "下載 G-code…", "Gコードを保存…"),
    ("job.save_anyway", "Save anyway…", "仍要下載…", "それでも保存…"),
    (
        "job.errors_block",
        "Fix the errors above before running this file.",
        "請先修正上方錯誤再執行此檔案。",
        "このファイルを実行する前に上のエラーを直してください。",
    ),
    ("job.size", "Size", "尺寸", "サイズ"),
    ("job.depth", "Deepest Z", "最深 Z", "最深 Z"),
    ("job.time", "Time", "時間", "時間"),
    ("job.time_page", "GORDIX Studio estimate", "GORDIX Studio 估計", "GORDIX Studio の見積り"),
    ("job.time_real", "with acceleration", "含加減速", "加減速込み"),
    ("job.lines", "Lines", "行數", "行数"),
    ("job.rapids", "Show travel moves", "顯示空跑路徑", "早送りを表示"),
    ("job.problems", "Checks", "檢查", "チェック"),
    (
        "job.nothing",
        "Load a file and choose what to do with it.",
        "請載入檔案並選擇加工方式。",
        "ファイルを読み込み、加工方法を選んでください。",
    ),
    ("job.failed", "Could not make G-code", "無法產生 G-code", "Gコードを作成できません"),
    ("job.table", "Checked against table", "已對照桌號", "照合テーブル"),
];

/// A generated (or opened) program and everything known about it.
#[derive(Clone, Debug, Default)]
pub struct JobResult {
    pub gcode: String,
    pub analysis: Option<Analysis>,
    /// Set when the generator refused to produce a program.
    pub error: Option<Diagnostic>,
}

impl JobResult {
    /// Analyses a generator's output against the selected table.
    pub fn from_output(out: JobOutput, ctx: &PageContext<'_>, tool_diameter: f64) -> Self {
        let lint = LintContext { table: Some(*ctx.table), tool_diameter, material_thickness: None, limits: ctx.limits };
        let analysis = analyze(&out.gcode, &lint, &out.diagnostics);
        JobResult { gcode: out.gcode, analysis: Some(analysis), error: None }
    }

    /// A generator error, shown in place of the program.
    pub fn from_error(code: &str, message: impl ToString) -> Self {
        JobResult { gcode: String::new(), analysis: None, error: Some(Diagnostic::error(code, message.to_string())) }
    }

    pub fn is_empty(&self) -> bool {
        self.gcode.is_empty() && self.error.is_none()
    }

    pub fn diagnostics(&self) -> Diagnostics {
        let mut d = Diagnostics::new();
        if let Some(e) = &self.error {
            d.push(e.clone());
        }
        if let Some(a) = &self.analysis {
            d.extend(a.diagnostics.clone());
        }
        d
    }
}

/// Preview state for one page.
#[derive(Clone, Debug, Default)]
pub struct JobPanel {
    pub view: View,
    pub show_rapids: bool,
}

impl JobPanel {
    /// Fits the preview to the job on the next frame (call after loading a new file).
    pub fn refit(&mut self) {
        self.view.refit();
    }

    /// Summary, checks and save button. Put this in a side panel.
    pub fn summary_ui(
        &mut self,
        ui: &mut egui::Ui,
        lang: Lang,
        ctx: &PageContext<'_>,
        result: &JobResult,
        io: &FileIo,
        file_name: &str,
    ) {
        if result.is_empty() {
            ui.label(RichText::new(t(lang, "job.nothing")).weak());
            return;
        }
        if let Some(e) = &result.error {
            ui.label(
                RichText::new(format!("● {}: {}", t(lang, "job.failed"), e.message))
                    .color(Color32::from_rgb(239, 68, 68)),
            );
        }
        if let Some(a) = &result.analysis {
            egui::Grid::new("job_summary").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
                ui.label(t(lang, "job.size"));
                let b = a.work_bounds;
                ui.monospace(format!("{:.1} × {:.1} mm", b.width(), b.height()));
                ui.end_row();
                ui.label(t(lang, "job.depth"));
                ui.monospace(a.z_range.map(|(lo, _)| format!("{lo:.2} mm")).unwrap_or_else(|| "–".into()));
                ui.end_row();
                ui.label(t(lang, "job.time"));
                ui.monospace(hms(a.estimate.realistic.total_seconds)).on_hover_text(format!(
                    "{}: {}",
                    t(lang, "job.time_page"),
                    hms(a.estimate.page.total_seconds)
                ));
                ui.end_row();
                ui.label("");
                ui.label(
                    RichText::new(format!(
                        "{} · {} {}",
                        t(lang, "job.time_real"),
                        t(lang, "job.time_page"),
                        hms(a.estimate.page.total_seconds)
                    ))
                    .weak()
                    .small(),
                );
                ui.end_row();
                ui.label(t(lang, "job.lines"));
                ui.monospace(a.parsed.line_count.to_string());
                ui.end_row();
                ui.label(t(lang, "job.table"));
                ui.monospace(format!("TABLE {}", ctx.table_number));
                ui.end_row();
            });
            ui.add_space(6.0);
            let has_errors = a.has_errors();
            let label = if has_errors { t(lang, "job.save_anyway") } else { t(lang, "job.save") };
            let button = egui::Button::new(RichText::new(label).strong()).fill(if has_errors {
                Color32::from_rgb(127, 29, 29)
            } else {
                Color32::from_rgb(234, 88, 12)
            });
            if ui.add_enabled(!result.gcode.is_empty(), button).clicked() {
                io.save(file_name, result.gcode.clone().into_bytes());
            }
            if has_errors {
                ui.label(RichText::new(t(lang, "job.errors_block")).color(Color32::from_rgb(239, 68, 68)).small());
            }
        }
        ui.add_space(6.0);
        ui.strong(t(lang, "job.problems"));
        egui::ScrollArea::vertical().id_salt("job_diags").max_height(260.0).show(ui, |ui| {
            crate::widgets::diagnostics(ui, lang, &result.diagnostics());
        });
    }

    /// The 2D preview. Put this in the central panel.
    pub fn preview_ui(
        &mut self,
        ui: &mut egui::Ui,
        lang: Lang,
        ctx: &PageContext<'_>,
        result: &JobResult,
        outlines: &[Path],
        highlighted: &[Path],
    ) -> egui::Response {
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.show_rapids, t(lang, "job.rapids"));
            if ui.button(t(lang, "preview.fit")).clicked() {
                self.view.refit();
            }
            ui.label(RichText::new(t(lang, "preview.hint")).weak().small());
        });
        let layers = Layers {
            work_area: Some(ctx.table.work_area()),
            outlines,
            highlighted,
            toolpath: result.analysis.as_ref().map(|a| &a.parsed.toolpath),
            show_rapids: self.show_rapids,
        };
        preview::show(ui, &mut self.view, &layers)
    }
}

/// Number of diagnostics per severity, for compact badges.
pub fn counts(d: &Diagnostics) -> (usize, usize) {
    let e = d.iter().filter(|x| x.severity == Severity::Error).count();
    let w = d.iter().filter(|x| x.severity == Severity::Warning).count();
    (e, w)
}

pub fn hms(seconds: f64) -> String {
    let s = if seconds.is_finite() { seconds.max(0.0).round() as u64 } else { 0 };
    format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}
