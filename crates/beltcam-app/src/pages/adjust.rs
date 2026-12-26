//! Adjust G-code: open any G-code file, check it against the selected table and the machine
//! limits, and scale, move, rotate, re-layer, re-feed, change the retract height or add tabs.
//! Replaces GORDIX Studio's `Gcodetrans.html`; the work is done by `beltcam_gcode::adjust`.
//!
//! Differences from the original: settings apply as soon as they change (large files use an
//! Update button), Auto Center is a setting that keeps the cut centred while scale and rotation
//! change, the loaded file is linted as it is (this page is also beltcam's "check any G-code
//! file" tool), and Y can be scaled separately. The preview is the shared 2D top view instead of
//! the original's 3D view.

mod reference;
mod text;

use beltcam_core::machine::{MachineLimits, Table as MachineTable};
use beltcam_core::{Diagnostics, MoveKind, Path, Toolpath};
use beltcam_gcode::fmt::js_to_fixed;
use beltcam_gcode::{
    AdjustError, AdjustOptions, AdjustSummary, Analysis, DepthAdjust, Detected, FeedAdjust, LintContext, TabOptions,
    adjust_report, analyze, detect,
};
use egui::{Color32, RichText};
use serde::{Deserialize, Serialize};

use crate::i18n::{Lang, t};
use crate::io::FileIo;
use crate::job::{JobPanel, JobResult, hms};
use crate::widgets;
pub use reference::{RefImage, view_transform};
pub use text::{TEXT, is_tab_warning, tab_warning};

const RED: Color32 = Color32::from_rgb(239, 68, 68);
const AMBER: Color32 = Color32::from_rgb(245, 158, 11);
const ORANGE: Color32 = Color32::from_rgb(234, 88, 12);

/// Files larger than this (bytes) are only processed when Update is pressed.
pub const AUTO_UPDATE_LIMIT: usize = 4_000_000;

/// The Adjuster's settings as the page shows them: each optional section keeps its values
/// while its checkbox is off.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdjustSettings {
    pub scale: f64,
    pub separate_y: bool,
    pub scale_y: f64,
    pub offset_x: f64,
    pub offset_y: f64,
    pub rotation_deg: f64,
    pub auto_center: bool,
    pub resolution: f64,
    pub depth_on: bool,
    pub depth: DepthAdjust,
    pub feed_on: bool,
    pub feed: FeedAdjust,
    pub retract_on: bool,
    pub retract_height: f64,
    pub tabs_on: bool,
    pub tabs: TabOptions,
    pub flatten_arcs: bool,
    pub arc_tolerance: f64,
}

impl Default for AdjustSettings {
    fn default() -> Self {
        let o = AdjustOptions::default();
        Self {
            scale: o.scale,
            separate_y: false,
            scale_y: o.scale,
            offset_x: o.offset_x,
            offset_y: o.offset_y,
            rotation_deg: o.rotation_deg,
            auto_center: o.auto_center,
            resolution: o.resolution,
            depth_on: false,
            depth: DepthAdjust::default(),
            feed_on: false,
            feed: FeedAdjust::default(),
            retract_on: false,
            retract_height: 3.0,
            tabs_on: false,
            tabs: TabOptions::default(),
            flatten_arcs: o.flatten_arcs,
            arc_tolerance: o.arc_tolerance,
        }
    }
}

impl AdjustSettings {
    /// The crate options for these settings.
    pub fn options(&self) -> AdjustOptions {
        AdjustOptions {
            scale: self.scale,
            scale_y: self.separate_y.then_some(self.scale_y),
            offset_x: self.offset_x,
            offset_y: self.offset_y,
            rotation_deg: self.rotation_deg,
            auto_center: self.auto_center,
            resolution: self.resolution,
            depth: self.depth_on.then(|| self.depth.clone()),
            feed: self.feed_on.then(|| self.feed.clone()),
            retract_height: self.retract_on.then_some(self.retract_height),
            tabs: self.tabs_on.then(|| self.tabs.clone()),
            flatten_arcs: self.flatten_arcs,
            arc_tolerance: self.arc_tolerance,
        }
    }

    /// Fills the depth, layer and feed fields with what was detected, as the original does on
    /// load (`Gcodetrans.html:2427-2451`).
    pub fn take_detected(&mut self, d: &Detected) {
        if d.depth > 0.0 {
            self.depth.target_depth = (d.depth * 1e4).round() / 1e4;
        } else {
            self.depth.target_depth = 0.0;
        }
        self.depth.layers = d.layers;
        self.feed.xy = d.xy_feed.round();
        self.feed.z = d.plunge_feed.round();
    }
}

/// The opened G-code file and what is known about it as it is.
#[derive(Clone, Debug)]
pub struct LoadedFile {
    pub name: String,
    pub text: String,
    pub detected: Detected,
    /// Parse, lint and time of the file as loaded.
    pub analysis: Option<Analysis>,
    /// Cutting paths of the file as loaded (grey in the preview, under the adjusted path).
    pub outlines: Vec<Path>,
}

#[derive(Clone, Debug, PartialEq)]
struct Inputs {
    generation: u64,
    opts: AdjustOptions,
    table: MachineTable,
    limits: MachineLimits,
    tool: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AdjustPage {
    pub settings: AdjustSettings,
    /// Bit diameter for the working-area check (0 for laser and pen).
    pub tool_diameter: f64,
    /// Reference image width (mm) and opacity, as on the original page.
    pub image_width: f64,
    pub image_opacity: f32,
    #[serde(skip)]
    file: Option<LoadedFile>,
    #[serde(skip)]
    generation: u64,
    #[serde(skip)]
    result: JobResult,
    #[serde(skip)]
    summary: Option<AdjustSummary>,
    #[serde(skip)]
    last: Option<Inputs>,
    #[serde(skip)]
    last_check: Option<Inputs>,
    #[serde(skip)]
    update_requested: bool,
    #[serde(skip)]
    panel: JobPanel,
    #[serde(skip)]
    image: Option<RefImage>,
    #[serde(skip)]
    image_error: Option<String>,
    #[serde(skip)]
    confirm_open: bool,
    /// Every save the page made: (file name, G-code). For tests.
    #[serde(skip)]
    pub saves: Vec<(String, String)>,
    /// Record saves in `saves` without opening a save dialog (tests cannot run dialogs).
    #[serde(skip)]
    pub record_saves_only: bool,
}

impl Default for AdjustPage {
    fn default() -> Self {
        Self {
            settings: AdjustSettings::default(),
            tool_diameter: LintContext::default().tool_diameter,
            image_width: 100.0,
            image_opacity: 0.5,
            file: None,
            generation: 0,
            result: JobResult::default(),
            summary: None,
            last: None,
            last_check: None,
            update_requested: false,
            panel: JobPanel::default(),
            image: None,
            image_error: None,
            confirm_open: false,
            saves: Vec::new(),
            record_saves_only: false,
        }
    }
}

/// `<stem>_re.gcode`, the original's download name.
pub fn output_name(file_name: &str) -> String {
    let stem = match file_name.rfind('.') {
        Some(i) if i > 0 => &file_name[..i],
        _ => file_name,
    };
    format!("{stem}_re.gcode")
}

impl AdjustPage {
    /// Loads a G-code file (what the Open button does once the file is read).
    pub fn load_bytes(&mut self, name: &str, bytes: &[u8]) {
        let text = String::from_utf8_lossy(bytes).into_owned();
        let detected = detect(&text);
        self.settings.take_detected(&detected);
        let outlines = cut_paths(&beltcam_gcode::parse(&text).toolpath);
        self.file = Some(LoadedFile { name: name.to_owned(), text, detected, analysis: None, outlines });
        self.generation += 1;
        self.result = JobResult::default();
        self.summary = None;
        self.last = None;
        self.last_check = None;
        self.update_requested = true;
        self.confirm_open = false;
        self.panel.refit();
    }

    /// Loads the reference image.
    pub fn load_image_bytes(&mut self, name: &str, bytes: &[u8]) {
        match RefImage::decode(name, bytes) {
            Ok(img) => {
                self.image = Some(img);
                self.image_error = None;
            }
            Err(e) => {
                self.image = None;
                self.image_error = Some(e);
            }
        }
    }

    pub fn file(&self) -> Option<&LoadedFile> {
        self.file.as_ref()
    }
    /// The adjusted program and its checks.
    pub fn result(&self) -> &JobResult {
        &self.result
    }
    pub fn summary(&self) -> Option<&AdjustSummary> {
        self.summary.as_ref()
    }
    pub fn image(&self) -> Option<&RefImage> {
        self.image.as_ref()
    }
    /// Tab warnings of the current result.
    pub fn tab_warnings(&self) -> Vec<&beltcam_core::Diagnostic> {
        self.result.analysis.iter().flat_map(|a| a.diagnostics.iter()).filter(|d| is_tab_warning(d)).collect()
    }
    /// The confirmation dialog for tab warnings is open.
    pub fn confirm_open(&self) -> bool {
        self.confirm_open
    }
    /// Name the adjusted file is saved under.
    pub fn save_name(&self) -> Option<String> {
        self.file.as_ref().map(|f| output_name(&f.name))
    }

    fn inputs(&self, ctx: &super::PageContext<'_>) -> Inputs {
        Inputs {
            generation: self.generation,
            opts: self.settings.options(),
            table: *ctx.table,
            limits: ctx.limits,
            tool: self.tool_diameter,
        }
    }

    fn lint_context(&self, ctx: &super::PageContext<'_>) -> LintContext {
        LintContext {
            table: Some(*ctx.table),
            tool_diameter: self.tool_diameter,
            material_thickness: None,
            limits: ctx.limits,
        }
    }

    fn is_large(&self) -> bool {
        self.file.as_ref().is_some_and(|f| f.text.len() > AUTO_UPDATE_LIMIT)
    }

    /// Re-runs the check of the loaded file and the adjustment when their inputs changed.
    fn refresh(&mut self, ctx: &super::PageContext<'_>, dragging: bool) {
        let Some(file) = &self.file else { return };
        let inputs = self.inputs(ctx);
        let check_key = Inputs { opts: AdjustOptions::default(), ..inputs.clone() };
        if self.last_check.as_ref() != Some(&check_key) {
            let analysis = analyze(&file.text, &self.lint_context(ctx), &Diagnostics::new());
            if let Some(f) = &mut self.file {
                f.analysis = Some(analysis);
            }
            self.last_check = Some(check_key);
        }
        let Some(file) = &self.file else { return };
        let stale = self.last.as_ref() != Some(&inputs);
        let allowed = self.update_requested || (!dragging && !self.is_large());
        if !stale || !allowed {
            return;
        }
        match adjust_report(&file.text, &inputs.opts) {
            Ok(adjusted) => {
                self.summary = Some(adjusted.summary);
                self.result = JobResult::from_output(adjusted.output, ctx, self.tool_diameter);
            }
            Err(e) => {
                let code = match e {
                    AdjustError::EmptyInput => "gcode.adjust.empty",
                    AdjustError::InvalidOption { .. } => "gcode.adjust.invalid_option",
                    AdjustError::Invalid(_) => "gcode.adjust.invalid_number",
                };
                self.summary = None;
                self.result = JobResult::from_error(code, e);
            }
        }
        self.last = Some(inputs);
        self.update_requested = false;
    }

    fn stale(&self, ctx: &super::PageContext<'_>) -> bool {
        self.file.is_some() && self.last.as_ref() != Some(&self.inputs(ctx))
    }

    /// Saves the adjusted file, or asks first when there are tab warnings (as the original's
    /// `confirm()` did).
    pub fn request_save(&mut self, io: &FileIo) {
        if self.result.gcode.is_empty() {
            return;
        }
        if !self.tab_warnings().is_empty() {
            self.confirm_open = true;
        } else {
            self.save_now(io);
        }
    }

    fn save_now(&mut self, io: &FileIo) {
        let Some(name) = self.save_name() else { return };
        let gcode = self.result.gcode.clone();
        if !self.record_saves_only {
            io.save(&name, gcode.clone().into_bytes());
        }
        self.saves.push((name, gcode));
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, lang: Lang, io: &FileIo, ctx: &super::PageContext<'_>) {
        for f in io.take("adjust.gcode") {
            self.load_bytes(&f.name, &f.bytes);
        }
        for f in io.take("adjust.image") {
            self.load_image_bytes(&f.name, &f.bytes);
        }

        egui::Panel::left("adjust_settings").resizable(true).default_size(330.0).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("adjust_settings_scroll").show(ui, |ui| {
                self.settings_ui(ui, lang, io, ctx);
            });
        });

        let dragging = ui.ctx().dragged_id().is_some();
        self.refresh(ctx, dragging);

        egui::Panel::right("adjust_summary").resizable(false).default_size(300.0).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("adjust_summary_scroll").show(ui, |ui| {
                self.summary_ui(ui, lang, io, ctx);
            });
        });

        egui::CentralPanel::default().show(ui, |ui| {
            let layer = ui.layer_id();
            let start = ui.ctx().graphics(|g| g.get(layer).map_or(0, |l| l.next_idx().0));
            let empty: &[Path] = &[];
            let outlines = self.file.as_ref().map_or(empty, |f| f.outlines.as_slice());
            let tabs = if self.settings.tabs_on { self.result_tab_paths() } else { Vec::new() };
            let response = self.panel.preview_ui(ui, lang, ctx, &self.result, outlines, &tabs);
            if let Some(img) = &mut self.image {
                img.paint_under_preview(
                    ui.ctx(),
                    layer,
                    start,
                    response.rect,
                    &self.panel.view,
                    reference::Look { width_mm: self.image_width, opacity: self.image_opacity },
                );
            }
        });

        if self.confirm_open {
            self.confirm_ui(ui, lang, io);
        }
    }

    /// Tab bridges of the adjusted program: runs of moves at one height that start with a lift
    /// from the deepest Z and end with a plunge back to it.
    fn result_tab_paths(&self) -> Vec<Path> {
        self.result.analysis.as_ref().map_or_else(Vec::new, |a| tab_paths(&a.parsed.toolpath))
    }

    fn settings_ui(&mut self, ui: &mut egui::Ui, lang: Lang, io: &FileIo, ctx: &super::PageContext<'_>) {
        ui.heading(t(lang, "adjust.title"));
        ui.add(egui::Label::new(RichText::new(t(lang, "adjust.help")).weak().small()).wrap());
        ui.add_space(4.0);

        egui::CollapsingHeader::new(t(lang, "adjust.sec_file"))
            .id_salt("adjust_sec_file")
            .default_open(true)
            .show(ui, |ui| self.file_ui(ui, lang, io));

        let s = &mut self.settings;
        egui::CollapsingHeader::new(t(lang, "adjust.sec_params")).id_salt("adjust_sec_params").default_open(true).show(
            ui,
            |ui| {
                egui::Grid::new("adjust_params").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                    let key = if s.separate_y { "adjust.scale_x" } else { "adjust.scale" };
                    num_row(ui, t(lang, key), &mut s.scale, f64::MIN..=f64::MAX, 0.01, 4, "");
                    if s.separate_y {
                        num_row(ui, t(lang, "adjust.scale_y"), &mut s.scale_y, f64::MIN..=f64::MAX, 0.01, 4, "");
                    }
                    let (mut ox, mut oy) = (s.offset_x, s.offset_y);
                    if s.auto_center
                        && let Some(sum) = &self.summary
                    {
                        (ox, oy) = (sum.offset_x, sum.offset_y);
                    }
                    let enabled = !s.auto_center;
                    num_row_enabled(
                        ui,
                        enabled,
                        t(lang, "adjust.offset_x"),
                        if enabled { &mut s.offset_x } else { &mut ox },
                    );
                    num_row_enabled(
                        ui,
                        enabled,
                        t(lang, "adjust.offset_y"),
                        if enabled { &mut s.offset_y } else { &mut oy },
                    );
                    num_row(ui, t(lang, "adjust.rotation"), &mut s.rotation_deg, -360.0..=360.0, 0.5, 2, "°");
                    num_row(ui, t(lang, "adjust.resolution"), &mut s.resolution, 0.0..=10.0, 0.01, 3, " mm");
                });
                ui.checkbox(&mut s.separate_y, t(lang, "adjust.separate_y"));
                if s.separate_y {
                    ui.label(RichText::new(t(lang, "adjust.scale_y_note")).weak().small());
                }
                ui.checkbox(&mut s.auto_center, t(lang, "adjust.center"));
                if s.auto_center {
                    ui.label(RichText::new(t(lang, "adjust.center_note")).weak().small());
                }
            },
        );

        let detected_depth = self.file.as_ref().map_or(0.0, |f| f.detected.depth);
        egui::CollapsingHeader::new(t(lang, "adjust.sec_advanced"))
            .id_salt("adjust_sec_advanced")
            .default_open(true)
            .show(ui, |ui| {
                ui.checkbox(&mut s.depth_on, t(lang, "adjust.depth_on"));
                if s.depth_on {
                    section(ui, |ui| {
                        if self.file.is_some() && detected_depth <= 0.0 {
                            ui.label(RichText::new(t(lang, "adjust.depth_none")).color(AMBER).small());
                        }
                        egui::Grid::new("adjust_depth").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                            let mut orig = detected_depth;
                            num_row_enabled(ui, false, t(lang, "adjust.det_depth"), &mut orig);
                            num_row(
                                ui,
                                t(lang, "adjust.depth_target"),
                                &mut s.depth.target_depth,
                                0.0..=100.0,
                                0.1,
                                4,
                                " mm",
                            );
                            let label = ui.label(t(lang, "adjust.depth_layers"));
                            ui.add(egui::DragValue::new(&mut s.depth.layers).range(1..=1000).speed(0.2))
                                .labelled_by(label.id);
                            ui.end_row();
                        });
                    });
                }
                ui.checkbox(&mut s.feed_on, t(lang, "adjust.feed_on"));
                if s.feed_on {
                    section(ui, |ui| {
                        egui::Grid::new("adjust_feed").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                            num_row(ui, t(lang, "adjust.feed_xy"), &mut s.feed.xy, 1.0..=100_000.0, 10.0, 0, "");
                            num_row(ui, t(lang, "adjust.feed_z"), &mut s.feed.z, 1.0..=100_000.0, 10.0, 0, "");
                        });
                    });
                }
                ui.checkbox(&mut s.retract_on, t(lang, "adjust.retract_on"));
                if s.retract_on {
                    section(ui, |ui| {
                        egui::Grid::new("adjust_retract").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                            num_row(ui, t(lang, "adjust.retract"), &mut s.retract_height, 0.1..=5.0, 0.1, 2, " mm");
                        });
                    });
                }
                ui.checkbox(&mut s.tabs_on, t(lang, "adjust.tabs_on"));
                if s.tabs_on {
                    section(ui, |ui| {
                        egui::Grid::new("adjust_tabs").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                            num_row(ui, t(lang, "adjust.tab_width"), &mut s.tabs.width, 3.0..=8.0, 0.1, 2, " mm");
                            num_row(ui, t(lang, "adjust.tab_height"), &mut s.tabs.height, 2.0..=6.0, 0.1, 2, " mm");
                        });
                        ui.add(egui::Label::new(RichText::new(t(lang, "adjust.tab_hint")).weak().small()).wrap());
                    });
                }
                ui.checkbox(&mut s.flatten_arcs, t(lang, "adjust.flatten"));
                if s.flatten_arcs || (s.separate_y && s.scale_y != s.scale) {
                    section(ui, |ui| {
                        egui::Grid::new("adjust_arcs").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                            num_row(
                                ui,
                                t(lang, "adjust.arc_tol"),
                                &mut s.arc_tolerance,
                                0.0001..=10.0,
                                0.001,
                                4,
                                " mm",
                            );
                        });
                    });
                }
            });

        egui::CollapsingHeader::new(t(lang, "adjust.sec_image"))
            .id_salt("adjust_sec_image")
            .default_open(false)
            .show(ui, |ui| self.image_ui(ui, lang, io));

        egui::CollapsingHeader::new(t(lang, "adjust.sec_check")).id_salt("adjust_sec_check").default_open(false).show(
            ui,
            |ui| {
                egui::Grid::new("adjust_tool").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                    num_row(ui, t(lang, "adjust.tool"), &mut self.tool_diameter, 0.0..=50.0, 0.05, 3, " mm");
                });
                ui.add(egui::Label::new(RichText::new(t(lang, "adjust.tool_note")).weak().small()).wrap());
                ui.label(RichText::new(format!("{} TABLE {}", t(lang, "job.table"), ctx.table_number)).small());
            },
        );

        if self.is_large() {
            ui.add_space(6.0);
            ui.label(RichText::new(t(lang, "adjust.update_note")).color(AMBER).small());
            let stale = self.stale(ctx);
            if ui.add_enabled(stale, egui::Button::new(RichText::new(t(lang, "adjust.update")).strong())).clicked() {
                self.update_requested = true;
            }
        }
    }

    fn file_ui(&mut self, ui: &mut egui::Ui, lang: Lang, io: &FileIo) {
        if ui.button(t(lang, "adjust.open")).clicked() {
            io.open(ui.ctx(), "adjust.gcode", &[("G-code", &["gcode", "nc", "txt", "tap", "ngc", "gc"])]);
        }
        let Some(f) = &self.file else {
            ui.label(RichText::new(t(lang, "common.no_file")).weak());
            return;
        };
        ui.label(format!("{}: {}", t(lang, "adjust.file"), f.name));
        let d = &f.detected;
        if d.converted_from_inch {
            ui.label(RichText::new(format!("ⓘ {}", t(lang, "adjust.metric"))).color(Color32::from_rgb(56, 189, 248)));
        }
        ui.strong(t(lang, "adjust.detected"));
        egui::Grid::new("adjust_detected").num_columns(2).spacing([8.0, 2.0]).show(ui, |ui| {
            let row = |ui: &mut egui::Ui, k: &str, v: String| {
                ui.label(t(lang, k));
                ui.monospace(v);
                ui.end_row();
            };
            row(ui, "adjust.det_depth", js_to_fixed(d.depth, 4));
            row(ui, "adjust.det_step", if d.depth > 0.0 { js_to_fixed(d.step_down, 4) } else { "–".into() });
            row(ui, "adjust.det_layers", d.layers.to_string());
            row(ui, "adjust.det_feed", js_to_fixed(d.xy_feed, 0));
            row(ui, "adjust.det_zfeed", js_to_fixed(d.plunge_feed, 0));
            if let Some(a) = &f.analysis {
                let tp = &a.parsed.toolpath;
                let b = tp.xy_bounds();
                if !b.is_empty() {
                    let (zlo, zhi) = tp.z_range().unwrap_or((0.0, 0.0));
                    row(
                        ui,
                        "adjust.det_bounds",
                        format!(
                            "X {:.1}~{:.1}\nY {:.1}~{:.1}\nZ {:.2}~{:.2}",
                            b.min.x, b.max.x, b.min.y, b.max.y, zlo, zhi
                        ),
                    );
                }
                row(ui, "adjust.det_time", hms(a.estimate.realistic.total_seconds));
            }
        });
        if let Some(a) = &f.analysis {
            ui.add_space(4.0);
            ui.strong(t(lang, "adjust.file_checks"));
            egui::ScrollArea::vertical().id_salt("adjust_file_checks").max_height(220.0).show(ui, |ui| {
                widgets::diagnostics(ui, lang, &a.diagnostics);
            });
        }
    }

    fn image_ui(&mut self, ui: &mut egui::Ui, lang: Lang, io: &FileIo) {
        ui.horizontal(|ui| {
            if ui.button(t(lang, "adjust.image_open")).clicked() {
                io.open(ui.ctx(), "adjust.image", &[("Image", &["png", "jpg", "jpeg", "webp", "bmp", "gif"])]);
            }
            if self.image.is_some() && ui.button(t(lang, "adjust.image_remove")).clicked() {
                self.image = None;
            }
        });
        if let Some(e) = &self.image_error {
            ui.label(RichText::new(format!("● {}: {e}", t(lang, "adjust.image_failed"))).color(RED).small());
        }
        let Some(img) = &self.image else { return };
        ui.label(
            RichText::new(format!("{} ({} × {} px)", img.name, img.image.resolution()[0], img.image.resolution()[1]))
                .small(),
        );
        egui::Grid::new("adjust_image").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
            num_row(ui, t(lang, "adjust.image_width"), &mut self.image_width, 1.0..=10_000.0, 1.0, 1, " mm");
            let label = ui.label(t(lang, "adjust.image_opacity"));
            ui.add(egui::Slider::new(&mut self.image_opacity, 0.1..=1.0).step_by(0.05).fixed_decimals(2))
                .labelled_by(label.id);
            ui.end_row();
        });
        ui.add(egui::Label::new(RichText::new(t(lang, "adjust.image_note")).weak().small()).wrap());
    }

    fn summary_ui(&mut self, ui: &mut egui::Ui, lang: Lang, io: &FileIo, ctx: &super::PageContext<'_>) {
        ui.strong(t(lang, "adjust.output"));
        if self.file.is_none() {
            ui.label(RichText::new(t(lang, "adjust.nothing")).weak());
            return;
        }
        if self.stale(ctx) {
            ui.label(RichText::new(t(lang, "adjust.update_note")).color(AMBER).small());
        }
        if let Some(e) = &self.result.error {
            ui.label(RichText::new(format!("● {}: {}", t(lang, "job.failed"), e.message)).color(RED));
        }
        if let (Some(a), Some(sum)) = (&self.result.analysis, &self.summary) {
            egui::Grid::new("adjust_out").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
                ui.label(t(lang, "job.size"));
                let b = a.work_bounds;
                ui.monospace(if b.is_empty() {
                    "–".into()
                } else {
                    format!("{:.1} × {:.1} mm", b.width(), b.height())
                });
                ui.end_row();
                ui.label(t(lang, "job.depth"));
                ui.monospace(a.z_range.map(|(lo, _)| format!("{lo:.2} mm")).unwrap_or_else(|| "–".into()));
                ui.end_row();
                ui.label(t(lang, "adjust.det_bounds"));
                ui.monospace(match &sum.bounds {
                    Some(b) => format!(
                        "X {:.1}~{:.1}\nY {:.1}~{:.1}\nZ {:.2}~{:.2}",
                        b.min.x, b.max.x, b.min.y, b.max.y, b.min.z, b.max.z
                    ),
                    None => "–".into(),
                });
                ui.end_row();
                ui.label(t(lang, "job.time"));
                ui.monospace(hms(a.estimate.realistic.total_seconds));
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
                if self.settings.auto_center {
                    ui.label(t(lang, "adjust.offsets"));
                    ui.monospace(format!("X {}  Y {}", sum.offset_x, sum.offset_y));
                    ui.end_row();
                }
                if self.settings.tabs_on {
                    ui.label(t(lang, "adjust.tabs_added"));
                    ui.monospace(sum.tabs_added.to_string());
                    ui.end_row();
                }
                ui.label(t(lang, "job.table"));
                ui.monospace(format!("TABLE {}", ctx.table_number));
                ui.end_row();
            });

            let warnings: Vec<String> = self.tab_warnings().into_iter().map(|d| tab_warning(lang, d)).collect();
            if !warnings.is_empty() {
                ui.add_space(6.0);
                egui::Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(245, 158, 11, 28))
                    .stroke(egui::Stroke::new(1.0, AMBER))
                    .corner_radius(4.0)
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(t(lang, "adjust.tab_title")).strong().color(AMBER));
                        for w in &warnings {
                            ui.add(egui::Label::new(RichText::new(format!("• {w}")).color(AMBER).small()).wrap());
                        }
                    });
            }

            ui.add_space(6.0);
            let has_errors = a.has_errors();
            let label = if has_errors { t(lang, "job.save_anyway") } else { t(lang, "adjust.save") };
            let button = egui::Button::new(RichText::new(label).strong()).fill(if has_errors {
                Color32::from_rgb(127, 29, 29)
            } else {
                ORANGE
            });
            if ui.add_enabled(!self.result.gcode.is_empty(), button).clicked() {
                self.request_save(io);
            }
            if let Some(name) = self.save_name() {
                ui.label(RichText::new(name).monospace().small().weak());
            }
            if has_errors {
                ui.label(RichText::new(t(lang, "job.errors_block")).color(RED).small());
            }
        }
        ui.add_space(6.0);
        ui.strong(t(lang, "job.problems"));
        widgets::diagnostics(ui, lang, &self.result.diagnostics());
    }

    fn confirm_ui(&mut self, ui: &mut egui::Ui, lang: Lang, io: &FileIo) {
        let warnings: Vec<String> = self.tab_warnings().into_iter().map(|d| tab_warning(lang, d)).collect();
        let mut choice = None;
        let modal = egui::Modal::new(egui::Id::unique("adjust_confirm_tabs")).show(ui.ctx(), |ui| {
            ui.set_max_width(460.0);
            ui.strong(t(lang, "adjust.confirm_head"));
            ui.add_space(4.0);
            for w in &warnings {
                ui.add(egui::Label::new(RichText::new(format!("• {w}")).color(AMBER)).wrap());
            }
            ui.add_space(6.0);
            ui.label(t(lang, "adjust.confirm_tail"));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button(RichText::new(t(lang, "adjust.confirm_yes")).strong()).clicked() {
                    choice = Some(true);
                }
                if ui.button(t(lang, "adjust.confirm_no")).clicked() {
                    choice = Some(false);
                }
            });
        });
        if modal.should_close() && choice.is_none() {
            choice = Some(false);
        }
        match choice {
            Some(true) => {
                self.confirm_open = false;
                self.save_now(io);
            }
            Some(false) => self.confirm_open = false,
            None => {}
        }
    }
}

/// A labelled number field in a two-column grid.
fn num_row(
    ui: &mut egui::Ui,
    label: &str,
    v: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    speed: f64,
    decimals: usize,
    suffix: &str,
) {
    let l = ui.label(label);
    ui.add(egui::DragValue::new(v).range(range).speed(speed).max_decimals(decimals).suffix(suffix)).labelled_by(l.id);
    ui.end_row();
}

fn num_row_enabled(ui: &mut egui::Ui, enabled: bool, label: &str, v: &mut f64) {
    let l = ui.label(label);
    ui.add_enabled(enabled, egui::DragValue::new(v).speed(0.5).max_decimals(4)).labelled_by(l.id);
    ui.end_row();
}

fn section(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.indent("section", |ui| add(ui));
    ui.add_space(4.0);
}

/// Cutting moves chained into paths (consecutive moves that join end to start).
pub fn cut_paths(tp: &Toolpath) -> Vec<Path> {
    let mut out: Vec<Path> = Vec::new();
    let mut cur: Vec<beltcam_core::Point> = Vec::new();
    for m in &tp.moves {
        let cutting = m.is_cutting() && !m.from.xy().approx_eq(m.to.xy(), 1e-9);
        if !cutting {
            if cur.len() >= 2 {
                out.push(Path::open(std::mem::take(&mut cur)));
            }
            cur.clear();
            continue;
        }
        if cur.last().is_none_or(|p| !p.approx_eq(m.from.xy(), 1e-6)) {
            if cur.len() >= 2 {
                out.push(Path::open(std::mem::take(&mut cur)));
            }
            cur = vec![m.from.xy()];
        }
        cur.push(m.to.xy());
    }
    if cur.len() >= 2 {
        out.push(Path::open(cur));
    }
    out
}

/// Tab bridges: runs of XY moves at one Z that start right after a vertical lift from the
/// deepest Z and end right before a vertical plunge back to it.
pub fn tab_paths(tp: &Toolpath) -> Vec<Path> {
    let Some((zmin, _)) = tp.z_range() else { return Vec::new() };
    let moves = &tp.moves;
    let vertical = |m: &beltcam_core::Move| m.from.xy().approx_eq(m.to.xy(), 1e-6) && (m.to.z - m.from.z).abs() > 1e-6;
    let mut out = Vec::new();
    let mut i = 0;
    while i < moves.len() {
        let m = &moves[i];
        let lift = m.kind == MoveKind::Linear && vertical(m) && (m.from.z - zmin).abs() < 1e-4 && m.to.z > m.from.z;
        if !lift {
            i += 1;
            continue;
        }
        let bz = m.to.z;
        let mut pts = vec![m.to.xy()];
        let mut j = i + 1;
        while j < moves.len()
            && moves[j].kind == MoveKind::Linear
            && (moves[j].from.z - bz).abs() < 1e-4
            && (moves[j].to.z - bz).abs() < 1e-4
        {
            pts.push(moves[j].to.xy());
            j += 1;
        }
        let ends_with_plunge =
            j < moves.len() && vertical(&moves[j]) && (moves[j].to.z - zmin).abs() < 1e-4 && pts.len() >= 2;
        if ends_with_plunge {
            out.push(Path::open(pts));
        }
        i = j.max(i + 1);
    }
    out
}
