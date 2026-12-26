//! Cut Converter: outlines of a DXF, SVG or traced bitmap into router and laser G-code.
//! Replaces GORDIX Studio's `CNC.html`, using `beltcam-import` and `beltcam-cut`.
//!
//! Flow: the file is imported (true size), open paths are joined, the drawing is placed on the
//! table, `beltcam_cut::build_parts` splits it into parts, each part gets an operation and
//! settings, and `beltcam_cut::generate` writes the program. Each stage runs again only when its
//! inputs change.
//!
//! Differences from the page: true size by default ("Total Width" is an option), edits apply to
//! the selected parts as soon as they are made (no "Update Toolpaths" click), the size fields
//! accept a height as well as a width, hidden parts are never cut, and clicking a part in the
//! preview selects it.

mod editor;
mod list;
mod text;

use std::collections::HashSet;
use std::sync::Arc;

use beltcam_core::{Bounds, Drawing, Path, Placement, Point, Transform};
use beltcam_cut::{CutError, CutJob, CutSettings, GroupBy, Operation, Part, PartJob, PartKind};
use beltcam_import::{FileFormat, ImportError, ImportOptions, TraceScale};
use egui::RichText;
use serde::{Deserialize, Serialize};

use crate::i18n::{Lang, t};
use crate::io::FileIo;
use crate::job::{JobPanel, JobResult};
use crate::widgets;

pub use text::TEXT;

/// The `io` purpose used for this page's open dialog.
const OPEN_PURPOSE: &str = "cut.open";

/// Where the drawing goes on the table and how big it is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlaceSettings {
    /// Scale the whole drawing to `width` (GORDIX Studio's "Total Width"). Off = true size.
    pub fit_width: bool,
    /// Width on the table (after rotation) when `fit_width` is on, in mm.
    pub width: f64,
    /// Counter-clockwise rotation in degrees.
    pub rotate_deg: f64,
    pub mirror: bool,
    /// Put the drawing's centre on the table origin; otherwise at (`x`, `y`).
    pub at_origin: bool,
    pub x: f64,
    pub y: f64,
}

impl Default for PlaceSettings {
    fn default() -> Self {
        Self { fit_width: false, width: 100.0, rotate_deg: 0.0, mirror: false, at_origin: true, x: 0.0, y: 0.0 }
    }
}

/// Settings for the whole program (`CutJob` without the per-part list).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct JobWide {
    pub safe_z: f64,
    pub laser_s_max: f64,
    /// Move to `laser_z` before the laser turns on (`CutJob::laser_z = Some`).
    pub laser_z_on: bool,
    pub laser_z: f64,
    pub stay_down_links: bool,
}

impl Default for JobWide {
    fn default() -> Self {
        let j = CutJob::default();
        Self {
            safe_z: j.safe_z,
            laser_s_max: j.laser_s_max,
            laser_z_on: j.laser_z.is_some(),
            laser_z: j.laser_z.unwrap_or(0.0),
            stay_down_links: j.stay_down_links,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct CutPage {
    pub import: ImportOptions,
    pub join_open: bool,
    pub join_tolerance: f64,
    pub place: PlaceSettings,
    pub group_by: GroupBy,
    /// Settings given to the parts of a newly opened file: the last settings edited.
    pub template: CutSettings,
    pub job: JobWide,
    #[serde(skip)]
    s: Session,
}

impl Default for CutPage {
    fn default() -> Self {
        Self {
            import: ImportOptions::default(),
            join_open: true,
            join_tolerance: 0.01,
            place: PlaceSettings::default(),
            group_by: GroupBy::default(),
            template: CutSettings::default(),
            job: JobWide::default(),
            s: Session::default(),
        }
    }
}

#[derive(Clone, Debug)]
struct LoadedFile {
    name: String,
    bytes: Arc<[u8]>,
    format: Option<FileFormat>,
    pixels: Option<(u32, u32)>,
}

#[derive(Clone, Debug, PartialEq)]
struct ImportKey {
    file_gen: u64,
    opts: ImportOptions,
    join: bool,
    tol: f64,
}

#[derive(Clone, Debug, PartialEq)]
struct PlaceKey {
    import_gen: u64,
    place: PlaceSettings,
    resizes: Vec<Option<Transform>>,
}

#[derive(Clone, Debug, PartialEq)]
struct GenKey {
    parts_gen: u64,
    jobs: Vec<PartJob>,
    hidden: Vec<bool>,
    job: JobWide,
    table: beltcam_core::machine::Table,
    table_number: usize,
}

#[derive(Clone, Debug, PartialEq)]
struct OutlineKey {
    parts_gen: u64,
    selected: Vec<bool>,
    hidden: Vec<bool>,
}

/// Everything that belongs to the open file. Not saved between sessions.
#[derive(Clone, Debug, Default)]
struct Session {
    file: Option<LoadedFile>,
    file_gen: u64,

    import_key: Option<ImportKey>,
    import_gen: u64,
    /// The imported drawing after joining, in file coordinates (mm).
    base: Option<Result<Drawing, ImportError>>,
    joins: usize,
    /// Per-path resize applied before placement (drawing coordinates), from the size fields.
    resizes: Vec<Option<Transform>>,

    place_key: Option<PlaceKey>,
    /// Drawing → work coordinates.
    place_t: Transform,
    placed_bounds: Bounds,
    parts_gen: u64,
    /// File generation the part list was made for (a new file resets selections and jobs).
    parts_file_gen: u64,
    parts: Vec<Part>,
    jobs: Vec<PartJob>,
    selected: Vec<bool>,
    hidden: Vec<bool>,
    /// Group keys that are open in the part list (groups start collapsed, as in GORDIX Studio).
    expanded: HashSet<String>,
    next_pocket_group: u32,

    gen_key: Option<GenKey>,
    result: JobResult,
    original_seconds: Option<f64>,

    outline_key: Option<OutlineKey>,
    outlines: Vec<Path>,
    highlighted: Vec<Path>,

    panel: JobPanel,
    /// Preview rect, view centre and zoom of the last frame, for click selection.
    preview: Option<(egui::Rect, Point, f32)>,
}

impl CutPage {
    pub fn ui(&mut self, ui: &mut egui::Ui, lang: Lang, io: &FileIo, ctx: &super::PageContext<'_>) {
        if let Some(f) = io.take(OPEN_PURPOSE).pop() {
            self.load_bytes(&f.name, f.bytes);
        }
        self.refresh(ctx);

        egui::Panel::left("cut_left").resizable(true).default_size(340.0).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("cut_left_scroll").show(ui, |ui| {
                self.file_ui(ui, lang, io);
                ui.add_space(4.0);
                self.placement_ui(ui, lang);
                ui.add_space(4.0);
                self.list_ui(ui, lang);
            });
        });

        egui::Panel::right("cut_right").resizable(true).default_size(320.0).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("cut_right_scroll").show(ui, |ui| {
                self.editor_ui(ui, lang);
                ui.add_space(4.0);
                self.job_wide_ui(ui, lang);
                ui.separator();
                // Results reflect this frame's edits.
                self.refresh(ctx);
                let name = self.file_name();
                self.s.panel.summary_ui(ui, lang, ctx, &self.s.result, io, &name);
                if let Some(secs) = self.s.original_seconds {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(t(lang, "cut.est_original"));
                        ui.monospace(beltcam_cut::format_hms(secs));
                    })
                    .response
                    .on_hover_text(t(lang, "cut.est_original_help"));
                }
            });
        });

        egui::CentralPanel::default().show(ui, |ui| {
            self.refresh(ctx);
            self.update_outlines();
            let resp = self.s.panel.preview_ui(ui, lang, ctx, &self.s.result, &self.s.outlines, &self.s.highlighted);
            self.s.preview = view_params(&self.s.panel.view).map(|(c, z)| (resp.rect, c, z));
            if resp.clicked()
                && let (Some(pos), Some(w)) = (resp.interact_pointer_pos(), self.s.preview)
            {
                let world = screen_to_world(w, pos);
                let add = ui.input(|i| i.modifiers.shift || i.modifiers.command);
                self.click_select(world, 6.0 / w.2 as f64, add);
            }
        });

        if self.refresh(ctx) {
            ui.ctx().request_repaint();
        }
    }

    /// Loads a file as if it had been opened with the file dialog.
    pub fn load_bytes(&mut self, name: &str, bytes: Vec<u8>) {
        let format = beltcam_import::detect_format(name, &bytes);
        let pixels = if format == Some(FileFormat::Raster) { image_size(&bytes) } else { None };
        self.s.file = Some(LoadedFile { name: name.to_string(), bytes: bytes.into(), format, pixels });
        self.s.file_gen += 1;
        self.s.expanded.clear();
        self.s.panel.refit();
    }

    /// The program shown and saved (empty when nothing is cut).
    pub fn gcode(&self) -> &str {
        &self.s.result.gcode
    }

    /// The current result (program, analysis, error).
    pub fn result(&self) -> &JobResult {
        &self.s.result
    }

    /// The part list.
    pub fn parts(&self) -> &[Part] {
        &self.s.parts
    }

    /// The operation and settings of every part.
    pub fn part_jobs(&self) -> &[PartJob] {
        &self.s.jobs
    }

    /// Indices of the selected parts.
    pub fn selection(&self) -> Vec<usize> {
        selected_indices(&self.s.selected)
    }

    /// GORDIX Studio's time estimate for the current job, in seconds.
    pub fn original_estimate(&self) -> Option<f64> {
        self.s.original_seconds
    }

    /// Diagnostics from importing the file (or the import error).
    pub fn import_diagnostics(&self) -> beltcam_core::Diagnostics {
        match &self.s.base {
            Some(Ok(d)) => d.diagnostics.clone(),
            Some(Err(e)) => {
                let mut d = beltcam_core::Diagnostics::new();
                d.push(beltcam_core::Diagnostic::error(e.code(), e.to_string()));
                d
            }
            None => beltcam_core::Diagnostics::new(),
        }
    }

    /// Where a work-coordinate point was drawn in the last frame's preview.
    pub fn preview_pos(&self, p: Point) -> Option<egui::Pos2> {
        let (rect, c, z) = self.s.preview?;
        let o = rect.center();
        Some(egui::pos2(o.x + ((p.x - c.x) as f32) * z, o.y - ((p.y - c.y) as f32) * z))
    }

    /// `<stem>.gcode`, as GORDIX Studio names the download.
    pub fn file_name(&self) -> String {
        let name = self.s.file.as_ref().map(|f| f.name.as_str()).unwrap_or("beltcam");
        let stem = match name.rsplit_once('.') {
            Some((s, _)) if !s.is_empty() => s,
            _ => name,
        };
        format!("{stem}.gcode")
    }

    /// Runs the stages whose inputs changed. Returns true when anything was recomputed.
    fn refresh(&mut self, ctx: &super::PageContext<'_>) -> bool {
        let mut changed = false;
        let key = self.s.file.as_ref().map(|_| ImportKey {
            file_gen: self.s.file_gen,
            opts: self.import.clone(),
            join: self.join_open,
            tol: self.join_tolerance,
        });
        if key != self.s.import_key {
            self.s.import_key = key;
            self.reimport();
            changed = true;
        }
        let pk = PlaceKey { import_gen: self.s.import_gen, place: self.place.clone(), resizes: self.s.resizes.clone() };
        if self.s.place_key.as_ref() != Some(&pk) {
            self.s.place_key = Some(pk);
            self.rebuild_parts();
            changed = true;
        }
        let gk = GenKey {
            parts_gen: self.s.parts_gen,
            jobs: self.s.jobs.clone(),
            hidden: self.s.hidden.clone(),
            job: self.job.clone(),
            table: *ctx.table,
            table_number: ctx.table_number,
        };
        if self.s.gen_key.as_ref() != Some(&gk) {
            self.s.gen_key = Some(gk);
            self.regenerate(ctx);
            changed = true;
        }
        changed
    }

    fn reimport(&mut self) {
        self.s.import_gen += 1;
        self.s.joins = 0;
        let Some(f) = &self.s.file else {
            self.s.base = None;
            self.s.resizes.clear();
            return;
        };
        let res = beltcam_import::import_auto(&f.name, &f.bytes, &self.import).map(|mut d| {
            if self.join_open {
                self.s.joins = d.join_open_paths(self.join_tolerance);
            }
            d
        });
        self.s.resizes = vec![None; res.as_ref().map(|d| d.paths.len()).unwrap_or(0)];
        self.s.base = Some(res);
    }

    /// The placement for the current settings (true size unless "Total Width" is on).
    fn placement(&self, base: &Drawing) -> Placement {
        let p = &self.place;
        let center = if p.at_origin { Point::ZERO } else { Point::new(p.x, p.y) };
        let mut pl = Placement { scale: 1.0, rotate_deg: p.rotate_deg, mirror_x: p.mirror, center };
        if p.fit_width {
            // Width on the table, after rotation.
            let w = pl.apply(base).bounds().width();
            pl.scale = Placement::scale_for_width(w, p.width);
        }
        pl
    }

    fn rebuild_parts(&mut self) {
        self.s.parts_gen += 1;
        let Some(Ok(base)) = &self.s.base else {
            self.s.parts.clear();
            self.reset_part_state();
            self.s.placed_bounds = Bounds::EMPTY;
            return;
        };
        let t = self.placement(base).transform_for(&base.bounds());
        let mut d = base.clone();
        for (p, r) in d.paths.iter_mut().zip(&self.s.resizes) {
            if let Some(r) = r {
                p.path.transform(r);
            }
        }
        d.transform(&t);
        self.s.place_t = t;
        self.s.placed_bounds = d.bounds();
        let parts = beltcam_cut::build_parts(&d);
        let same_file = self.s.parts_file_gen == self.s.file_gen;
        let keep = same_file && parts.len() == self.s.parts.len();
        self.s.parts = parts;
        if !keep {
            self.s.parts_file_gen = self.s.file_gen;
            self.reset_part_state();
        }
    }

    fn reset_part_state(&mut self) {
        let n = self.s.parts.len();
        self.s.jobs = vec![PartJob::with(Operation::None, self.template.clone()); n];
        self.s.selected = vec![false; n];
        self.s.hidden = vec![false; n];
    }

    fn regenerate(&mut self, ctx: &super::PageContext<'_>) {
        self.s.original_seconds = None;
        let mut job = CutJob {
            parts: self.s.jobs.clone(),
            safe_z: self.job.safe_z,
            laser_s_max: self.job.laser_s_max,
            laser_z: self.job.laser_z_on.then_some(self.job.laser_z),
            stay_down_links: self.job.stay_down_links,
        };
        for (j, &h) in job.parts.iter_mut().zip(&self.s.hidden) {
            if h {
                j.operation = Operation::None;
            }
        }
        if self.s.parts.is_empty() || job.parts.iter().all(|j| j.operation == Operation::None) {
            self.s.result = JobResult::default();
            return;
        }
        let tool =
            job.parts.iter().filter(|j| j.operation.is_milling()).map(|j| j.settings.tool_diameter).fold(0.0, f64::max);
        self.s.result = match beltcam_cut::generate(&self.s.parts, &job) {
            Ok(out) => {
                self.s.original_seconds = beltcam_cut::estimate_like_original(&self.s.parts, &job).ok();
                JobResult::from_output(out, ctx, tool)
            }
            Err(e) => JobResult::from_error(error_code(&e), &e),
        };
    }

    fn update_outlines(&mut self) {
        let key = OutlineKey {
            parts_gen: self.s.parts_gen,
            selected: self.s.selected.clone(),
            hidden: self.s.hidden.clone(),
        };
        if self.s.outline_key.as_ref() == Some(&key) {
            return;
        }
        self.s.outline_key = Some(key);
        self.s.outlines.clear();
        self.s.highlighted.clear();
        for (i, p) in self.s.parts.iter().enumerate() {
            if self.s.hidden[i] {
                continue;
            }
            if self.s.selected[i] {
                self.s.highlighted.push(p.path.clone());
            } else {
                self.s.outlines.push(p.path.clone());
            }
        }
    }

    /// Selects the part under `at`: the nearest outline within `tol` mm, else the innermost
    /// closed part around the point. A plain click selects only that part (or clears the
    /// selection when it was the only one selected, or when nothing is there); `add` toggles it.
    fn click_select(&mut self, at: Point, tol: f64, add: bool) {
        let parts = &self.s.parts;
        let visible = |i: usize| !self.s.hidden[i];
        let near = (0..parts.len())
            .filter(|&i| visible(i))
            .map(|i| (i, path_distance(&parts[i].path, at)))
            .filter(|&(_, d)| d <= tol)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i);
        let hit = near.or_else(|| {
            (0..parts.len())
                .filter(|&i| visible(i) && parts[i].is_closed() && parts[i].path.contains(at))
                .min_by(|&a, &b| parts[a].path.area().total_cmp(&parts[b].path.area()))
        });
        match (hit, add) {
            (Some(i), true) => self.s.selected[i] = !self.s.selected[i],
            (Some(i), false) => {
                let only = self.s.selected[i] && selected_indices(&self.s.selected).len() == 1;
                self.s.selected.iter_mut().for_each(|s| *s = false);
                self.s.selected[i] = !only;
            }
            (None, false) => self.s.selected.iter_mut().for_each(|s| *s = false),
            (None, true) => {}
        }
    }

    /// Scales the selected parts by `s` about `center` (work coordinates).
    fn resize_selection(&mut self, s: f64, center: Point) {
        if !(s.is_finite() && s > 0.0) || (s - 1.0).abs() < 1e-12 {
            return;
        }
        let Some(inv) = self.s.place_t.inverse() else { return };
        let c = inv.apply(center);
        let r = Transform::translate(-c.x, -c.y).then(Transform::uniform(s)).then(Transform::translate(c.x, c.y));
        for i in selected_indices(&self.s.selected) {
            let src = self.s.parts[i].source_index;
            if let Some(slot) = self.s.resizes.get_mut(src) {
                *slot = Some(slot.map_or(r, |old| old.then(r)));
            }
        }
    }

    fn file_ui(&mut self, ui: &mut egui::Ui, lang: Lang, io: &FileIo) {
        ui.strong(RichText::new(t(lang, "cut.step1")).color(egui::Color32::from_rgb(234, 88, 12)));
        ui.horizontal(|ui| {
            if ui.button(t(lang, "cut.open")).clicked() {
                io.open(
                    ui.ctx(),
                    OPEN_PURPOSE,
                    &[
                        (
                            "DXF / SVG / PNG / JPG / BMP / WebP",
                            &["dxf", "svg", "png", "jpg", "jpeg", "bmp", "webp", "gif"],
                        ),
                        ("DXF", &["dxf"]),
                        ("SVG", &["svg"]),
                        ("Image", &["png", "jpg", "jpeg", "bmp", "webp", "gif"]),
                    ],
                );
            }
            match &self.s.file {
                Some(f) => ui.label(RichText::new(&f.name).strong()),
                None => ui.label(RichText::new(t(lang, "cut.no_file")).weak()),
            };
        });
        let Some(f) = self.s.file.clone() else { return };
        let raster = f.format == Some(FileFormat::Raster);

        egui::Grid::new("cut_file_info").num_columns(2).spacing([10.0, 3.0]).show(ui, |ui| {
            ui.label(t(lang, "cut.format"));
            ui.label(match f.format {
                Some(FileFormat::Dxf) => t(lang, "cut.fmt_dxf"),
                Some(FileFormat::Svg) => t(lang, "cut.fmt_svg"),
                Some(FileFormat::Raster) => t(lang, "cut.fmt_raster"),
                None => "–",
            });
            ui.end_row();
            if let Some(Ok(d)) = &self.s.base {
                if let Some((w, h)) = f.pixels {
                    ui.label(t(lang, "cut.pixels"));
                    ui.monospace(format!("{w} × {h} px"));
                    ui.end_row();
                }
                ui.label(t(lang, "cut.size_in_file"));
                let b = d.bounds();
                ui.monospace(if b.is_empty() {
                    "–".into()
                } else {
                    format!("{:.2} × {:.2} mm", b.width(), b.height())
                });
                ui.end_row();
                ui.label(t(lang, "cut.units"));
                ui.label(match d.source_units {
                    _ if raster => t(lang, "cut.units_pixels").to_string(),
                    Some(u) => format!("{} ({})", u.symbol(), t(lang, "cut.units_declared")),
                    None => t(lang, "cut.units_assumed").to_string(),
                });
                ui.end_row();
                ui.label(t(lang, "cut.paths"));
                ui.monospace(d.paths.len().to_string());
                ui.end_row();
                if self.join_open && self.s.joins > 0 {
                    ui.label(t(lang, "cut.joined"));
                    ui.monospace(self.s.joins.to_string());
                    ui.end_row();
                }
            }
        });
        match &self.s.base {
            Some(Err(e)) => {
                ui.label(
                    RichText::new(format!("● {}: {e}", t(lang, "cut.import_failed")))
                        .color(egui::Color32::from_rgb(239, 68, 68)),
                );
            }
            Some(Ok(d)) if !d.diagnostics.is_empty() => widgets::diagnostics(ui, lang, &d.diagnostics),
            _ => {}
        }

        egui::Grid::new("cut_import_opts").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
            if raster {
                let tr = &mut self.import.trace;
                let l = ui.label(t(lang, "cut.threshold"));
                ui.add(egui::Slider::new(&mut tr.threshold, 0..=255)).labelled_by(l.id);
                ui.end_row();
                let mut w = match tr.scale {
                    TraceScale::TargetWidth(w) => w,
                    TraceScale::MmPerPixel(s) => s * f.pixels.map(|p| f64::from(p.0)).unwrap_or(100.0),
                };
                let l = ui.label(t(lang, "cut.image_width"));
                if ui
                    .add(egui::DragValue::new(&mut w).range(1.0..=5000.0).speed(1.0).suffix(" mm"))
                    .labelled_by(l.id)
                    .changed()
                    || !matches!(tr.scale, TraceScale::TargetWidth(_))
                {
                    tr.scale = TraceScale::TargetWidth(w);
                }
                ui.end_row();
                let l = ui.label(t(lang, "cut.smoothing"));
                ui.add(egui::Slider::new(&mut tr.smoothing, 0..=6)).labelled_by(l.id);
                ui.end_row();
                let l = ui.label(t(lang, "cut.min_area"));
                ui.add(egui::DragValue::new(&mut tr.min_area_px).range(0.0..=10000.0).speed(1.0).suffix(" px²"))
                    .labelled_by(l.id);
                ui.end_row();
            } else {
                let l = ui.label(t(lang, "cut.smoothness")).on_hover_text(t(lang, "cut.smoothness_help"));
                let mut tol = self.import.dxf.tolerance;
                if ui
                    .add(egui::Slider::new(&mut tol, 0.001..=2.0).logarithmic(true).suffix(" mm"))
                    .labelled_by(l.id)
                    .on_hover_text(t(lang, "cut.smoothness_help"))
                    .changed()
                {
                    self.import.dxf.tolerance = tol;
                    self.import.svg.tolerance = tol;
                }
                ui.end_row();
                ui.checkbox(&mut self.join_open, t(lang, "cut.join")).on_hover_text(t(lang, "cut.join_help"));
                ui.end_row();
                if self.join_open {
                    let l = ui.label(t(lang, "cut.join_tol"));
                    ui.add(
                        egui::DragValue::new(&mut self.join_tolerance).range(0.0001..=5.0).speed(0.001).suffix(" mm"),
                    )
                    .labelled_by(l.id);
                    ui.end_row();
                }
            }
        });
    }

    fn placement_ui(&mut self, ui: &mut egui::Ui, lang: Lang) {
        if !matches!(self.s.base, Some(Ok(_))) {
            return;
        }
        egui::CollapsingHeader::new(t(lang, "cut.placement")).id_salt("cut_placement").default_open(true).show(
            ui,
            |ui| {
                let p = &mut self.place;
                ui.radio_value(&mut p.fit_width, false, t(lang, "cut.true_size"));
                ui.radio_value(&mut p.fit_width, true, t(lang, "cut.fit_width"));
                let b = self.s.placed_bounds;
                egui::Grid::new("cut_place").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
                    if p.fit_width {
                        let aspect = if b.width() > 1e-9 { b.height() / b.width() } else { 0.0 };
                        let l = ui.label(t(lang, "cut.target_width"));
                        ui.add(egui::DragValue::new(&mut p.width).range(0.1..=10000.0).speed(0.5).suffix(" mm"))
                            .labelled_by(l.id);
                        ui.end_row();
                        let mut h = p.width * aspect;
                        let l = ui.label(t(lang, "cut.height"));
                        let r = ui.add_enabled(
                            aspect > 0.0,
                            egui::DragValue::new(&mut h).range(0.1..=10000.0).speed(0.5).suffix(" mm"),
                        );
                        if r.labelled_by(l.id).changed() && aspect > 0.0 {
                            p.width = h / aspect;
                        }
                        ui.end_row();
                    }
                    let l = ui.label(t(lang, "cut.rotate"));
                    ui.add(egui::DragValue::new(&mut p.rotate_deg).range(-360.0..=360.0).speed(1.0).suffix("°"))
                        .labelled_by(l.id);
                    ui.end_row();
                });
                ui.checkbox(&mut p.mirror, t(lang, "cut.mirror"));
                ui.radio_value(&mut p.at_origin, true, t(lang, "cut.at_origin"));
                ui.radio_value(&mut p.at_origin, false, t(lang, "cut.at_position"));
                if !p.at_origin {
                    ui.horizontal(|ui| {
                        let l = ui.label("X");
                        ui.add(egui::DragValue::new(&mut p.x).speed(1.0).suffix(" mm")).labelled_by(l.id);
                        let l = ui.label("Y");
                        ui.add(egui::DragValue::new(&mut p.y).speed(1.0).suffix(" mm")).labelled_by(l.id);
                    });
                }
                if !b.is_empty() {
                    ui.label(
                        RichText::new(format!(
                            "{}: {:.1} × {:.1} mm, X {:.1}…{:.1}  Y {:.1}…{:.1}",
                            t(lang, "cut.on_table"),
                            b.width(),
                            b.height(),
                            b.min.x,
                            b.max.x,
                            b.min.y,
                            b.max.y
                        ))
                        .weak()
                        .small(),
                    );
                }
                if self.s.resizes.iter().any(Option::is_some) && ui.button(t(lang, "cut.reset_sizes")).clicked() {
                    self.s.resizes.iter_mut().for_each(|r| *r = None);
                }
            },
        );
    }

    fn job_wide_ui(&mut self, ui: &mut egui::Ui, lang: Lang) {
        egui::CollapsingHeader::new(t(lang, "cut.job_wide")).id_salt("cut_job_wide").default_open(false).show(
            ui,
            |ui| {
                let j = &mut self.job;
                egui::Grid::new("cut_job_wide_grid").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
                    let l = ui.label(t(lang, "cut.safe_z"));
                    ui.add(egui::DragValue::new(&mut j.safe_z).range(0.1..=50.0).speed(0.1).suffix(" mm"))
                        .labelled_by(l.id);
                    ui.end_row();
                    let l = ui.label(t(lang, "cut.laser_s_max"));
                    ui.add(egui::DragValue::new(&mut j.laser_s_max).range(0.0..=255.0).speed(1.0)).labelled_by(l.id);
                    ui.end_row();
                });
                ui.checkbox(&mut j.laser_z_on, t(lang, "cut.laser_z_on"));
                if j.laser_z_on {
                    ui.horizontal(|ui| {
                        let l = ui.label(t(lang, "cut.laser_z"));
                        ui.add(egui::DragValue::new(&mut j.laser_z).range(-30.0..=30.0).speed(0.1).suffix(" mm"))
                            .labelled_by(l.id);
                    });
                }
                ui.checkbox(&mut j.stay_down_links, t(lang, "cut.stay_down"))
                    .on_hover_text(t(lang, "cut.stay_down_help"));
            },
        );
        // Laser power above a lowered maximum would be rejected by the generator.
        let max = self.job.laser_s_max;
        for j in &mut self.s.jobs {
            if j.settings.laser_power > max {
                j.settings.laser_power = max;
            }
        }
    }
}

pub(crate) fn op_label(lang: Lang, op: Operation) -> &'static str {
    t(
        lang,
        match op {
            Operation::None => "cut.op_none",
            Operation::Laser => "cut.op_laser",
            Operation::Outside => "cut.op_outer",
            Operation::Inside => "cut.op_inner",
            Operation::Pocket => "cut.op_pocket",
        },
    )
}

pub(crate) const OPERATIONS: [Operation; 5] =
    [Operation::None, Operation::Laser, Operation::Outside, Operation::Inside, Operation::Pocket];

pub(crate) fn kind_label(lang: Lang, k: PartKind) -> &'static str {
    t(
        lang,
        match k {
            PartKind::Outer => "cut.kind_outer",
            PartKind::Hole => "cut.kind_hole",
            PartKind::Open => "cut.kind_open",
        },
    )
}

fn selected_indices(sel: &[bool]) -> Vec<usize> {
    sel.iter().enumerate().filter(|(_, s)| **s).map(|(i, _)| i).collect()
}

fn error_code(e: &CutError) -> &'static str {
    match e {
        CutError::NothingToCut => "cut.nothing_to_cut",
        CutError::JobLength { .. } => "cut.job_length",
        CutError::InvalidSetting { .. } => "cut.invalid_setting",
        CutError::TooManyPasses { .. } => "cut.too_many_passes",
        CutError::InvalidJob { .. } => "cut.invalid_job",
        CutError::BadGeometry { .. } => "cut.bad_geometry",
        CutError::TooLarge { .. } => "cut.too_large",
        CutError::Writer(_) => "cut.writer",
    }
}

fn path_distance(p: &Path, at: Point) -> f64 {
    let mut best = f64::INFINITY;
    let pts: Vec<Point> = p.tool_points().collect();
    for w in pts.windows(2) {
        best = best.min(beltcam_core::geom::point_segment_distance(at, w[0], w[1]));
    }
    if pts.len() == 1 {
        best = pts[0].distance(at);
    }
    best
}

fn image_size(bytes: &[u8]) -> Option<(u32, u32)> {
    beltcam_import::image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
}

/// The preview's view centre and zoom.
///
/// `preview::View` keeps them private, so they are read from its `Debug` text. Requested: a
/// public `View::to_world(rect, pos)` in `preview.rs`, which would replace this.
fn view_params(view: &crate::preview::View) -> Option<(Point, f32)> {
    let s = format!("{view:?}");
    let num = |key: &str| -> Option<f64> {
        let rest = &s[s.find(key)? + key.len()..];
        let end = rest.find([',', ' ', '}']).unwrap_or(rest.len());
        rest[..end].trim().parse().ok()
    };
    let (x, y, z) = (num("x: ")?, num("y: ")?, num("zoom: ")?);
    (z > 0.0).then_some((Point::new(x, y), z as f32))
}

fn screen_to_world((rect, c, z): (egui::Rect, Point, f32), p: egui::Pos2) -> Point {
    let o = rect.center();
    Point::new(c.x + ((p.x - o.x) / z) as f64, c.y - ((p.y - o.y) / z) as f64)
}
