//! Draw: pen and laser drawings from bitmaps (PNG, JPEG, WebP, BMP, GIF) and vector files (SVG,
//! DXF). Replaces GORDIX Studio's Draw Converter (`draw.html`).
//!
//! Bitmaps are decoded by `beltcam_import::raster::load` and traced by beltcam-draw (contours or
//! single-line centrelines). Vector files go through `beltcam_import::import_auto` and are drawn
//! at their true size. Everything the page shows about the job comes from the G-code that
//! [`beltcam_draw::Plan::to_gcode`] writes; the plan itself is kept for clicking shapes in the
//! preview (fill selection) and for the SVG export.
//!
//! Differences from the original: true size by default (the output width is optional), travel
//! optimisation on by default with the before/after travel shown, the fill selection stays on
//! the clicked shapes when the bitmap is re-traced, open vector paths stay open, and import or
//! generator problems are listed instead of leaving the page on "Processing…".

use beltcam_core::machine::{MachineLimits, Table as MachineTable};
use beltcam_core::{Bounds, Diagnostics, MoveKind, Path, Point, Units};
use beltcam_draw::{DrawError, DrawImage, DrawInput, DrawJob, FillSelection, OutputFormat, Plan, ShapeRef, Tool};
use beltcam_import::image::GrayImage;
use beltcam_import::{FileFormat, ImportOptions};
use egui::{Color32, Pos2, Rect, RichText, Sense, Vec2};
use serde::{Deserialize, Serialize};

use super::PageContext;
use crate::i18n::{self, Lang, t};
use crate::io::FileIo;
use crate::job::{JobPanel, JobResult};
use crate::preview::View;

/// This page's UI text: (key, en, zh, ja). Keys start with "draw.".
pub const TEXT: i18n::Table = &[
    ("draw.sec_source", "Image Source", "圖片來源", "画像の読み込み"),
    ("draw.open", "Browse File…", "選擇檔案…", "画像を選択…"),
    ("draw.filter", "Images and drawings", "圖片與向量圖", "画像と図面"),
    ("draw.no_file", "No file chosen", "尚未選擇檔案", "ファイルが選択されていません"),
    ("draw.bitmap", "Bitmap", "點陣圖", "ビットマップ"),
    (
        "draw.bitmap_note",
        "Bitmaps have no physical size: they are placed 100 mm wide, as in GORDIX Studio. Use Output width to change it.",
        "點陣圖沒有實際尺寸：與 GORDIX Studio 相同，以 100 mm 寬放置。可用「輸出寬度」調整。",
        "ビットマップには実寸がないため、GORDIX Studio と同じく幅 100 mm で配置します。変更するには加工幅を指定してください。",
    ),
    ("draw.drawing_size", "Drawing size", "圖面尺寸", "図面サイズ"),
    ("draw.units", "Units", "單位", "単位"),
    ("draw.units_assumed", "not declared (mm assumed)", "未指定（視為 mm）", "指定なし（mm とみなす）"),
    ("draw.paths", "Paths", "路徑", "パス"),
    ("draw.import_failed", "Could not read the file", "無法讀取檔案", "ファイルを読み込めません"),
    ("draw.sec_tool", "Tool", "工具", "ツール"),
    ("draw.tool_laser", "Laser engraving", "雷射雕刻", "レーザー彫刻"),
    ("draw.tool_pen", "Pen", "筆", "ペン"),
    ("draw.pen_diam", "Pen Body Dia.", "筆桿直徑", "ペン軸径"),
    ("draw.y_offset", "Y-Offset", "Y 偏移", "Y オフセット"),
    ("draw.sec_trace", "Tracing", "描圖", "トレース"),
    ("draw.vector_note", "Only used for bitmaps.", "僅用於點陣圖。", "ビットマップのみに使われます。"),
    ("draw.threshold", "Threshold", "黑白門檻", "しきい値"),
    ("draw.noise", "Noise Filter (Contour)", "雜點過濾 (輪廓)", "ノイズ除去（輪郭）"),
    ("draw.px", "px", "像素", "px"),
    ("draw.single_line", "Single-line mode (centerline)", "單線模式（中心線）", "単線モード（中心線）"),
    ("draw.single_line_width", "Maximum stroke width", "單線寬度上限", "最大線幅"),
    (
        "draw.single_line_tip",
        "Traces only the centerlines of strokes. Enabling this option may increase processing time.",
        "僅繪製線條中心線；啟用後可能增加處理時間",
        "線の中心線のみを描画します。有効にすると処理時間が長くなる場合があります。",
    ),
    ("draw.smooth", "Path Smoothing", "曲線平滑度", "経路の平滑化"),
    ("draw.smooth.0", "Raw", "原始", "なし"),
    ("draw.smooth.1", "Minimal", "極輕微", "ごく弱い"),
    ("draw.smooth.2", "Light", "輕微", "弱い"),
    ("draw.smooth.3", "Normal", "適中", "標準"),
    ("draw.smooth.4", "High", "高度", "強い"),
    ("draw.smooth.5", "Bezier", "貝茲平滑", "ベジェ"),
    ("draw.smooth.6", "Extreme", "極限抗鋸齒", "最大"),
    ("draw.resolution", "Resolution (Step)", "解析度 (線段長)", "解像度（線分長）"),
    ("draw.sec_fill", "Fill Settings (Hatch)", "填滿設定 (Hatch)", "塗りつぶし設定（ハッチング）"),
    ("draw.fill_enable", "Hatch fill", "填滿", "ハッチング"),
    (
        "draw.fill_tip",
        "Click shapes in the preview to toggle their fill.",
        "點選預覽圖形可個別開關填滿",
        "プレビュー上の図形をクリックして塗りつぶしを切り替え",
    ),
    (
        "draw.fill_paused",
        "Fill is paused in single-line mode.",
        "單線模式下暫停填滿。",
        "単線モードでは塗りつぶしを行いません。",
    ),
    ("draw.select_all", "All", "全選", "すべて"),
    ("draw.select_none", "None", "全清", "なし"),
    ("draw.angle", "Fill Angle", "填滿角度", "塗りつぶし角度"),
    ("draw.angle.0", "0° (Horizontal)", "0° (水平)", "0°（水平）"),
    ("draw.angle.45", "45° (Diagonal)", "45° (斜角)", "45°（斜め）"),
    ("draw.angle.90", "90° (Vertical)", "90° (垂直)", "90°（垂直）"),
    ("draw.angle.135", "135° (Reverse)", "135° (反斜)", "135°（逆斜め）"),
    ("draw.angle.custom", "Other angle", "其他角度", "その他の角度"),
    ("draw.spacing", "Spacing (mm)", "間隔 (mm)", "間隔 (mm)"),
    ("draw.gray", "Grayscale Hatch", "灰階漸變填滿", "グレースケールのハッチング"),
    ("draw.gray_range", "Grayscale Power Range (S)", "灰階功率範圍 (S)", "レーザー出力範囲 (S)"),
    ("draw.s_min", "Min Power (S Min)", "最小功率 (S Min)", "最小出力 (S Min)"),
    ("draw.s_max", "Max Power (S Max)", "最大功率 (S Max)", "最大出力 (S Max)"),
    (
        "draw.gray_tip",
        "Mapping: White → S Min, Black → S Max",
        "對應：白色 → S Min，黑色 → S Max",
        "白 → S Min、黒 → S Max",
    ),
    ("draw.sec_output", "Output", "輸出", "出力"),
    ("draw.set_width", "Scale to width", "指定輸出寬度", "幅を指定"),
    ("draw.width", "Output Width (mm)", "輸出寬度 (mm)", "加工幅 (mm)"),
    ("draw.true_size", "True size", "實際尺寸", "実寸"),
    ("draw.feed", "Feed Rate (F)", "工作走速 (F)", "送り速度 (F)"),
    ("draw.sec_travel", "Travel", "空跑路徑", "空移動"),
    ("draw.travel_opt", "Optimise pen-up travel", "最佳化空跑路徑", "空移動を最適化"),
    ("draw.travel_after", "Pen-up travel", "空跑距離", "空移動距離"),
    ("draw.travel_before", "GORDIX Studio order", "GORDIX Studio 順序", "GORDIX Studio の順序"),
    ("draw.travel_merged", "touching paths merged", "條相接路徑已合併", "本の接するパスを結合"),
    (
        "draw.travel_off",
        "Paths are drawn in GORDIX Studio's order.",
        "依 GORDIX Studio 的順序繪製路徑。",
        "GORDIX Studio と同じ順序で描画します。",
    ),
    ("draw.auto_update", "Update automatically", "自動更新", "自動更新"),
    ("draw.update", "Update toolpath", "更新路徑", "ツールパスを更新"),
    (
        "draw.stale",
        "Settings changed. Press Update toolpath.",
        "設定已變更，請按「更新路徑」。",
        "設定が変更されました。「ツールパスを更新」を押してください。",
    ),
    ("draw.layers", "Layers", "圖層", "レイヤー"),
    ("draw.layer_image", "Image", "底圖", "画像"),
    ("draw.layer_contour", "Contour", "輪廓", "輪郭"),
    ("draw.layer_hatch", "Hatch", "填滿", "ハッチング"),
    ("draw.contours", "Contours", "輪廓路徑", "輪郭数"),
    ("draw.fill_lines", "Fill Lines", "填滿線條", "塗りつぶし線数"),
    ("draw.file_name", "File name", "檔名", "ファイル名"),
    ("draw.save_svg", "Save SVG…", "下載 SVG…", "SVG を保存…"),
];

/// Width a bitmap is placed at, mm (GORDIX Studio's "Output Width" default for images).
pub const BITMAP_WIDTH_MM: f64 = 100.0;

/// File dialog purpose tag for this page.
const PURPOSE: &str = "draw.source";
const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp", "gif", "svg", "svgz", "dxf"];
/// Largest side of the texture shown behind the preview, px.
const MAX_TEXTURE_SIDE: u32 = 2048;

/// Which preview layers are shown (draw.html's Image / Contour / Hatch toggles).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayerToggles {
    pub image: bool,
    pub contours: bool,
    pub hatch: bool,
}

impl Default for LayerToggles {
    fn default() -> Self {
        Self { image: true, contours: true, hatch: true }
    }
}

/// The loaded file.
#[derive(Clone, Debug)]
pub struct Source {
    pub name: String,
    pub input: DrawInput,
    /// For vector files: the declared units (None when not declared).
    pub units: Option<Units>,
    /// Import notes and warnings.
    pub diagnostics: Diagnostics,
    /// Changes on every load, so the same file loaded twice still regenerates.
    id: u64,
}

impl Source {
    pub fn is_bitmap(&self) -> bool {
        self.input.paths.is_empty() && self.input.image.is_some()
    }
}

/// Everything the generated program depends on.
#[derive(Clone, Debug, PartialEq)]
struct Inputs {
    source: u64,
    job: DrawJob,
    table: MachineTable,
    table_number: usize,
    limits: MachineLimits,
}

/// The source image as a texture, rebuilt when the threshold or the display mode changes.
struct ImageTexture {
    key: (u64, u8, bool),
    handle: egui::TextureHandle,
}

impl std::fmt::Debug for ImageTexture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImageTexture").field("key", &self.key).finish()
    }
}

#[derive(Debug, Default)]
struct Cache {
    texture: Option<ImageTexture>,
    /// The result with hidden layers removed from the toolpath: (generation, contours, hatch).
    filtered: Option<((u64, bool, bool), JobResult)>,
    /// Where the preview was drawn last frame and how, for clicks and tests.
    preview: Option<(Rect, Point, f32)>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct DrawPage {
    /// Settings passed to beltcam-draw as they are. `tool` and `width` follow the fields below.
    pub job: DrawJob,
    /// Laser or pen (the pen uses `pen_diameter_mm`).
    pub pen: bool,
    /// Pen body diameter, mm (kept while the laser is selected).
    pub pen_diameter_mm: f64,
    /// Scale the job to `width_mm` instead of keeping its true size.
    pub set_width: bool,
    pub width_mm: f64,
    pub layers: LayerToggles,
    /// Regenerate whenever a setting changes; otherwise only with the Update button.
    pub auto_update: bool,
    #[serde(skip)]
    pub source: Option<Source>,
    /// Shown when the last file could not be read.
    #[serde(skip)]
    pub load_error: Option<String>,
    #[serde(skip)]
    pub result: JobResult,
    #[serde(skip)]
    pub plan: Option<Plan>,
    #[serde(skip)]
    panel: JobPanel,
    #[serde(skip)]
    last: Option<Inputs>,
    #[serde(skip)]
    next_id: u64,
    /// Bumped on every regeneration.
    #[serde(skip)]
    generation: u64,
    /// For each G-code line (0-based): true when it is a hatch move (`G1 … S`).
    #[serde(skip)]
    hatch_lines: Vec<bool>,
    #[serde(skip)]
    cache: Cache,
}

impl Default for DrawPage {
    fn default() -> Self {
        Self {
            job: DrawJob::default(),
            pen: false,
            pen_diameter_mm: 0.0,
            set_width: false,
            width_mm: BITMAP_WIDTH_MM,
            layers: LayerToggles::default(),
            auto_update: true,
            source: None,
            load_error: None,
            result: JobResult::default(),
            plan: None,
            panel: JobPanel::default(),
            last: None,
            next_id: 0,
            generation: 0,
            hatch_lines: Vec::new(),
            cache: Cache::default(),
        }
    }
}

impl Clone for DrawPage {
    /// Clones the settings and the loaded file; the preview caches start empty.
    fn clone(&self) -> Self {
        Self {
            job: self.job.clone(),
            pen: self.pen,
            pen_diameter_mm: self.pen_diameter_mm,
            set_width: self.set_width,
            width_mm: self.width_mm,
            layers: self.layers,
            auto_update: self.auto_update,
            source: self.source.clone(),
            load_error: self.load_error.clone(),
            result: self.result.clone(),
            plan: self.plan.clone(),
            panel: self.panel.clone(),
            last: self.last.clone(),
            next_id: self.next_id,
            generation: self.generation,
            hatch_lines: self.hatch_lines.clone(),
            cache: Cache::default(),
        }
    }
}

impl DrawPage {
    /// Loads a file as if it had been opened with the file dialog. Bitmaps are decoded here and
    /// traced by beltcam-draw; SVG and DXF are imported at their true size.
    pub fn load_bytes(&mut self, name: &str, bytes: Vec<u8>) {
        self.next_id += 1;
        self.load_error = None;
        self.source = None;
        self.plan = None;
        self.result = JobResult::default();
        self.last = None;
        self.cache = Cache::default();
        // A new file starts with every shape filled (draw.html resets the selection on load).
        self.job.fill.selection = FillSelection::all();
        self.panel.refit();
        let format = beltcam_import::detect_format(name, &bytes);
        let loaded = match format {
            Some(FileFormat::Raster) => beltcam_import::raster::load(&bytes).map(|img| Source {
                name: name.to_string(),
                input: DrawInput { paths: Vec::new(), image: Some(DrawImage::new(img, BITMAP_WIDTH_MM)) },
                units: None,
                diagnostics: Diagnostics::new(),
                id: self.next_id,
            }),
            _ => beltcam_import::import_auto(name, &bytes, &ImportOptions::default()).map(|d| Source {
                name: name.to_string(),
                input: DrawInput { paths: d.paths, image: None },
                units: d.source_units,
                diagnostics: d.diagnostics,
                id: self.next_id,
            }),
        };
        match loaded {
            Ok(src) => self.source = Some(src),
            Err(e) => {
                self.load_error = Some(e.to_string());
                self.result = JobResult::from_error("draw.import_failed", e);
            }
        }
    }

    /// The download name for `format`, e.g. `logo_F.gcode` (draw.html's sanitised name).
    pub fn file_name(&self, format: OutputFormat) -> String {
        let name = self.source.as_ref().map_or("", |s| s.name.as_str());
        beltcam_draw::output_file_name(name, &self.job, format)
    }

    /// The SVG export of the current job.
    pub fn svg(&self) -> Option<String> {
        self.plan.as_ref().map(Plan::to_svg)
    }

    /// Toggles the fill of the innermost closed shape under `p`, a point in preview (G-code)
    /// coordinates. Returns false when no closed shape is there.
    pub fn toggle_fill_at(&mut self, p: Point) -> bool {
        let Some(plan) = &self.plan else { return false };
        // The preview shows the G-code, which includes the pen's Y offset; the plan does not.
        let q = Point::new(p.x, p.y - self.job.tool.y_offset());
        if !plan.contours.iter().any(|c| c.path.closed && c.path.contains(q)) {
            return false;
        }
        let at = plan.output_to_input(q);
        self.job.fill.selection.toggled.push(ShapeRef::At(at));
        true
    }

    /// What the preview shows: the result, minus the moves of hidden layers.
    pub fn preview_result(&self) -> &JobResult {
        self.cache.filtered.as_ref().map_or(&self.result, |(_, r)| r)
    }

    /// Screen position of a point in preview coordinates, as drawn in the last frame.
    pub fn preview_to_screen(&self, p: Point) -> Option<Pos2> {
        let (rect, center, zoom) = self.cache.preview?;
        Some(to_screen(rect, center, zoom, p))
    }

    /// Keeps `job.tool` and `job.width` in step with the page's fields.
    fn sync_job(&mut self) {
        self.job.tool = if self.pen { Tool::Pen { body_diameter_mm: self.pen_diameter_mm } } else { Tool::Laser };
        self.job.width = self.set_width.then_some(self.width_mm);
    }

    fn inputs(&self, ctx: &PageContext<'_>) -> Option<Inputs> {
        let src = self.source.as_ref()?;
        Some(Inputs {
            source: src.id,
            job: self.job.clone(),
            table: *ctx.table,
            table_number: ctx.table_number,
            limits: ctx.limits,
        })
    }

    fn regenerate(&mut self, ctx: &PageContext<'_>) {
        let Some(inputs) = self.inputs(ctx) else { return };
        let Some(src) = &self.source else { return };
        self.generation += 1;
        self.cache.filtered = None;
        match beltcam_draw::plan(&src.input, &self.job) {
            Ok(plan) => match plan.to_gcode() {
                Ok(out) => {
                    self.result = JobResult::from_output(out, ctx, 0.0);
                    self.plan = Some(plan);
                }
                Err(e) => {
                    self.result = JobResult::from_error(error_code(&e), e);
                    self.plan = None;
                }
            },
            Err(e) => {
                self.result = JobResult::from_error(error_code(&e), e);
                self.plan = None;
            }
        }
        self.hatch_lines = self.result.gcode.lines().map(|l| l.starts_with("G1 ") && l.contains(" S")).collect();
        self.last = Some(inputs);
    }

    /// The natural width of the job's extent, mm: the bitmap's placed width or the drawing's.
    fn natural_width(&self) -> Option<f64> {
        let src = self.source.as_ref()?;
        if src.is_bitmap() {
            src.input.image.as_ref().map(|i| i.width_mm)
        } else {
            let b = beltcam_core::geom::bounds_of(src.input.paths.iter().map(|p| &p.path));
            (!b.is_empty()).then(|| b.width())
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, lang: Lang, io: &FileIo, ctx: &PageContext<'_>) {
        for f in io.take(PURPOSE) {
            self.load_bytes(&f.name, f.bytes);
        }

        egui::Panel::left("draw_settings").default_size(300.0).min_size(260.0).resizable(true).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("draw_settings_scroll").show(ui, |ui| {
                self.settings_ui(ui, lang, io);
            });
        });
        self.sync_job();

        let inputs = self.inputs(ctx);
        let stale = inputs.is_some() && inputs != self.last;
        let new_file = match (&inputs, &self.last) {
            (Some(i), Some(l)) => i.source != l.source,
            (Some(_), None) => true,
            _ => false,
        };
        // Wait for a slider or field drag to end, so big bitmaps are not re-traced every frame.
        if stale && (self.auto_update || new_file) && !ui.ctx().egui_is_using_pointer() {
            self.regenerate(ctx);
        }
        let stale = self.inputs(ctx) != self.last && self.source.is_some();

        egui::Panel::right("draw_job").default_size(280.0).min_size(240.0).resizable(true).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("draw_job_scroll").show(ui, |ui| {
                self.job_ui(ui, lang, io, ctx, stale);
            });
        });

        egui::CentralPanel::default().show(ui, |ui| {
            self.preview_ui(ui, lang, ctx);
        });
    }

    fn settings_ui(&mut self, ui: &mut egui::Ui, lang: Lang, io: &FileIo) {
        let is_bitmap = self.source.as_ref().is_none_or(Source::is_bitmap);

        section(ui, t(lang, "draw.sec_source"), |ui| {
            if ui.button(t(lang, "draw.open")).clicked() {
                io.open(ui.ctx(), PURPOSE, &[(t(lang, "draw.filter"), EXTENSIONS)]);
            }
            match &self.source {
                Some(src) => {
                    ui.label(RichText::new(&src.name).strong());
                    if let Some(img) = &src.input.image {
                        ui.label(format!(
                            "{}: {} × {} px",
                            t(lang, "draw.bitmap"),
                            img.pixels.width(),
                            img.pixels.height()
                        ));
                        ui.label(RichText::new(t(lang, "draw.bitmap_note")).weak().small());
                    } else {
                        let b = beltcam_core::geom::bounds_of(src.input.paths.iter().map(|p| &p.path));
                        if !b.is_empty() {
                            ui.label(format!(
                                "{}: {:.1} × {:.1} mm",
                                t(lang, "draw.drawing_size"),
                                b.width(),
                                b.height()
                            ));
                        }
                        let units = match src.units {
                            Some(u) => unit_name(u).to_string(),
                            None => t(lang, "draw.units_assumed").to_string(),
                        };
                        ui.label(format!("{}: {units}", t(lang, "draw.units")));
                        ui.label(format!("{}: {}", t(lang, "draw.paths"), src.input.paths.len()));
                    }
                    if !src.diagnostics.is_empty() {
                        crate::widgets::diagnostics(ui, lang, &src.diagnostics);
                    }
                }
                None => {
                    ui.label(RichText::new(t(lang, "draw.no_file")).weak());
                }
            }
            if let Some(e) = &self.load_error {
                ui.label(
                    RichText::new(format!("● {}: {e}", t(lang, "draw.import_failed")))
                        .color(Color32::from_rgb(239, 68, 68)),
                );
            }
        });

        section(ui, t(lang, "draw.sec_tool"), |ui| {
            ui.horizontal(|ui| {
                ui.radio_value(&mut self.pen, false, t(lang, "draw.tool_laser"));
                ui.radio_value(&mut self.pen, true, t(lang, "draw.tool_pen"));
            });
            ui.add_enabled_ui(self.pen, |ui| {
                ui.horizontal(|ui| {
                    let l = ui.label(t(lang, "draw.pen_diam"));
                    ui.add(egui::DragValue::new(&mut self.pen_diameter_mm).range(0.0..=13.0).speed(0.1).suffix(" mm"))
                        .labelled_by(l.id);
                });
            });
            let offset = if self.pen { Tool::Pen { body_diameter_mm: self.pen_diameter_mm }.y_offset() } else { 0.0 };
            let badge = if self.pen { t(lang, "draw.tool_pen") } else { t(lang, "draw.tool_laser") };
            ui.label(
                RichText::new(format!("{badge} · {}: {offset:.2}mm", t(lang, "draw.y_offset")))
                    .monospace()
                    .small()
                    .weak(),
            );
        });

        section(ui, t(lang, "draw.sec_trace"), |ui| {
            if !is_bitmap {
                ui.label(RichText::new(t(lang, "draw.vector_note")).weak().small());
            }
            ui.add_enabled_ui(is_bitmap, |ui| {
                let tr = &mut self.job.trace;
                labelled_slider(ui, t(lang, "draw.threshold"), egui::Slider::new(&mut tr.threshold, 0..=255));
                let px = t(lang, "draw.px");
                labelled_slider(
                    ui,
                    t(lang, "draw.noise"),
                    egui::Slider::new(&mut tr.noise_px, 0..=100).suffix(format!(" {px}")),
                );
                ui.checkbox(&mut tr.single_line, t(lang, "draw.single_line"));
                ui.label(RichText::new(t(lang, "draw.single_line_tip")).weak().small());
                ui.add_enabled_ui(tr.single_line, |ui| {
                    ui.horizontal(|ui| {
                        let l = ui.label(t(lang, "draw.single_line_width"));
                        ui.add(egui::DragValue::new(&mut tr.single_line_max_width_px).range(1..=1000).suffix(" px"))
                            .labelled_by(l.id);
                    });
                });
                let level = self.job.smoothing.min(6);
                let label = format!("{}: {}", t(lang, "draw.smooth"), t(lang, &format!("draw.smooth.{level}")));
                labelled_slider(ui, &label, egui::Slider::new(&mut self.job.smoothing, 0..=6));
            });
            labelled_slider(
                ui,
                t(lang, "draw.resolution"),
                egui::Slider::new(&mut self.job.resolution_mm, 0.1..=5.0).step_by(0.1).fixed_decimals(1).suffix("mm"),
            );
        });

        section(ui, t(lang, "draw.sec_fill"), |ui| {
            let single = self.job.trace.single_line && is_bitmap;
            ui.add_enabled_ui(!single, |ui| {
                ui.checkbox(&mut self.job.fill.enabled, t(lang, "draw.fill_enable"));
            });
            if single {
                ui.label(RichText::new(t(lang, "draw.fill_paused")).weak().small());
            }
            ui.add_enabled_ui(self.job.fill.enabled && !single, |ui| {
                ui.label(RichText::new(t(lang, "draw.fill_tip")).small().color(Color32::from_rgb(96, 165, 250)));
                ui.horizontal(|ui| {
                    if ui.button(t(lang, "draw.select_all")).clicked() {
                        self.job.fill.selection = FillSelection::all();
                    }
                    if ui.button(t(lang, "draw.select_none")).clicked() {
                        self.job.fill.selection = FillSelection::none();
                    }
                });
                let fill = &mut self.job.fill;
                let preset = [0.0, 45.0, 90.0, 135.0].into_iter().find(|a| *a == fill.angle_deg);
                let current = match preset {
                    Some(a) => t(lang, &format!("draw.angle.{a}")).to_string(),
                    None => t(lang, "draw.angle.custom").to_string(),
                };
                let l = ui.label(t(lang, "draw.angle"));
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("draw_angle")
                        .selected_text(current)
                        .show_ui(ui, |ui| {
                            for a in [0.0, 45.0, 90.0, 135.0] {
                                ui.selectable_value(&mut fill.angle_deg, a, t(lang, &format!("draw.angle.{a}")));
                            }
                        })
                        .response
                        .labelled_by(l.id);
                    ui.add(egui::DragValue::new(&mut fill.angle_deg).range(-180.0..=180.0).speed(1.0).suffix("°"))
                        .labelled_by(l.id);
                });
                ui.horizontal(|ui| {
                    let l = ui.label(t(lang, "draw.spacing"));
                    ui.add(egui::DragValue::new(&mut fill.spacing_mm).range(0.0..=100.0).speed(0.05).max_decimals(2))
                        .labelled_by(l.id);
                });
                ui.checkbox(&mut fill.grayscale, t(lang, "draw.gray"));
                if fill.grayscale {
                    ui.horizontal(|ui| {
                        ui.label(t(lang, "draw.gray_range"));
                        ui.label(
                            RichText::new(format!("S{} - S{}", fill.s_min, fill.s_max))
                                .monospace()
                                .strong()
                                .color(Color32::from_rgb(217, 119, 6)),
                        );
                    });
                    power_range(ui, lang, &mut fill.s_min, &mut fill.s_max);
                    ui.label(RichText::new(t(lang, "draw.gray_tip")).weak().small());
                }
            });
        });

        section(ui, t(lang, "draw.sec_output"), |ui| {
            let natural = self.natural_width();
            if let Some(w) = natural {
                ui.label(RichText::new(format!("{}: {w:.1} mm", t(lang, "draw.true_size"))).weak());
            }
            let was = self.set_width;
            ui.checkbox(&mut self.set_width, t(lang, "draw.set_width"));
            if self.set_width
                && !was
                && let Some(w) = natural
            {
                self.width_mm = (w * 10.0).round() / 10.0;
            }
            ui.add_enabled_ui(self.set_width, |ui| {
                ui.horizontal(|ui| {
                    let l = ui.label(t(lang, "draw.width"));
                    ui.add(egui::DragValue::new(&mut self.width_mm).range(1.0..=10_000.0).speed(1.0).max_decimals(1))
                        .labelled_by(l.id);
                });
            });
            ui.horizontal(|ui| {
                let l = ui.label(t(lang, "draw.feed"));
                ui.add(egui::DragValue::new(&mut self.job.feed).range(1.0..=10_000.0).speed(10.0).suffix(" mm/min"))
                    .labelled_by(l.id);
            });
        });

        section(ui, t(lang, "draw.sec_travel"), |ui| {
            ui.checkbox(&mut self.job.travel.optimize, t(lang, "draw.travel_opt"));
            if !self.job.travel.optimize {
                ui.label(RichText::new(t(lang, "draw.travel_off")).weak().small());
            } else if let Some(text) = self.travel_text(lang) {
                ui.label(RichText::new(text).small());
            }
        });

        ui.checkbox(&mut self.auto_update, t(lang, "draw.auto_update"));
    }

    /// "Pen-up travel 12.3 mm (GORDIX Studio order: 45.6 mm), 2 touching paths merged".
    fn travel_text(&self, lang: Lang) -> Option<String> {
        let a = self.result.analysis.as_ref()?;
        let d = a.diagnostics.with_code("draw.travel.optimized").next()?;
        let arg = |k: &str| d.args.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str()).unwrap_or("?");
        Some(format!(
            "{}: {} mm ({}: {} mm), {} {}",
            t(lang, "draw.travel_after"),
            arg("after_mm"),
            t(lang, "draw.travel_before"),
            arg("before_mm"),
            arg("merged"),
            t(lang, "draw.travel_merged")
        ))
    }

    fn job_ui(&mut self, ui: &mut egui::Ui, lang: Lang, io: &FileIo, ctx: &PageContext<'_>, stale: bool) {
        if !self.auto_update && self.source.is_some() {
            if ui.add_enabled(stale, egui::Button::new(t(lang, "draw.update"))).clicked() {
                self.regenerate(ctx);
            }
            if stale {
                ui.label(RichText::new(t(lang, "draw.stale")).color(Color32::from_rgb(250, 204, 21)).small());
            }
            ui.add_space(4.0);
        }
        if let Some(plan) = &self.plan {
            ui.label(format!(
                "{}: {}   {}: {}",
                t(lang, "draw.contours"),
                plan.contours.len(),
                t(lang, "draw.fill_lines"),
                plan.hatch.len()
            ));
        }
        let gcode_name = self.file_name(OutputFormat::Gcode);
        if self.source.is_some() {
            ui.label(RichText::new(format!("{}: {gcode_name}", t(lang, "draw.file_name"))).monospace().small());
        }
        ui.add_space(4.0);
        self.panel.summary_ui(ui, lang, ctx, &self.result, io, &gcode_name);
        if let Some(svg) = self.svg() {
            ui.add_space(6.0);
            let svg_name = self.file_name(OutputFormat::Svg);
            if ui.button(t(lang, "draw.save_svg")).on_hover_text(&svg_name).clicked() {
                io.save(&svg_name, svg.into_bytes());
            }
            ui.label(RichText::new(svg_name).monospace().small().weak());
        }
    }

    fn preview_ui(&mut self, ui: &mut egui::Ui, lang: Lang, ctx: &PageContext<'_>) {
        let has_image = self.source.as_ref().is_some_and(|s| s.input.image.is_some());
        ui.horizontal(|ui| {
            ui.label(t(lang, "draw.layers"));
            ui.add_enabled_ui(has_image, |ui| ui.toggle_value(&mut self.layers.image, t(lang, "draw.layer_image")));
            ui.toggle_value(&mut self.layers.contours, t(lang, "draw.layer_contour"));
            ui.toggle_value(&mut self.layers.hatch, t(lang, "draw.layer_hatch"));
        });

        // Filled shapes are highlighted so the fill selection is visible.
        let y_off = self.job.tool.y_offset();
        let shift = |p: &Path| {
            let mut q = p.clone();
            for pt in &mut q.points {
                pt.y += y_off;
            }
            q
        };
        let highlighted: Vec<Path> = match &self.plan {
            Some(plan) if self.job.fill.enabled && self.layers.contours => {
                plan.contours.iter().filter(|c| c.filled).map(|c| shift(&c.path)).collect()
            }
            _ => Vec::new(),
        };

        self.update_filtered();
        let texture = if self.layers.image && has_image { self.texture(ui.ctx()) } else { None };
        let image_rect = texture.as_ref().and_then(|_| self.image_bounds());

        let layer = ui.layer_id();
        let start = ui.ctx().graphics(|g| g.get(layer).map_or(0, |l| l.next_idx().0));
        let result = self.cache.filtered.as_ref().map_or(&self.result, |(_, r)| r);
        let response = self.panel.preview_ui(ui, lang, ctx, result, &[], &highlighted);
        let view = view_params(&self.panel.view);
        self.cache.preview = view.map(|(c, z)| (response.rect, c, z));

        if let (Some((center, zoom)), Some(tex), Some(b)) = (view, texture, image_rect) {
            let r = Rect::from_two_pos(
                to_screen(response.rect, center, zoom, b.min),
                to_screen(response.rect, center, zoom, b.max),
            );
            let shape = egui::Shape::image(tex, r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            paint_behind_preview(ui, start, response.rect, shape);
        }

        if response.clicked()
            && self.job.fill.enabled
            && !(self.job.trace.single_line && self.source.as_ref().is_some_and(Source::is_bitmap))
            && let (Some(pos), Some((center, zoom))) = (response.interact_pointer_pos(), view)
        {
            self.toggle_fill_at(to_world(response.rect, center, zoom, pos));
        }
    }

    /// Hides contour or hatch moves from the previewed toolpath when their layer is off.
    fn update_filtered(&mut self) {
        let LayerToggles { contours, hatch, .. } = self.layers;
        if contours && hatch {
            self.cache.filtered = None;
            return;
        }
        let key = (self.generation, contours, hatch);
        if self.cache.filtered.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let mut r = self.result.clone();
        if let Some(a) = &mut r.analysis {
            let lines = &self.hatch_lines;
            a.parsed.toolpath.moves.retain(|m| {
                if m.kind == MoveKind::Rapid {
                    return true;
                }
                let is_hatch = m.line.checked_sub(1).and_then(|i| lines.get(i)).copied().unwrap_or(false);
                if is_hatch { hatch } else { contours }
            });
        }
        self.cache.filtered = Some((key, r));
    }

    /// The bitmap's rectangle in preview (G-code) coordinates.
    fn image_bounds(&self) -> Option<Bounds> {
        let img = self.source.as_ref()?.input.image.as_ref()?;
        let y_off = self.job.tool.y_offset();
        let input = img.bounds();
        let Some(plan) = &self.plan else {
            // Nothing traced (e.g. threshold 0): show the bitmap centred, at the output width.
            let w = self.job.width.unwrap_or(img.width_mm);
            let h = w * img.height_mm() / img.width_mm;
            let half = Point::new(w / 2.0, h / 2.0);
            return Some(Bounds { min: Point::new(-half.x, -half.y + y_off), max: Point::new(half.x, half.y + y_off) });
        };
        // output_to_input is a uniform scale plus a shift; invert it from two points.
        let o = plan.output_to_input(Point::ZERO);
        let s = plan.output_to_input(Point::new(1.0, 0.0)).x - o.x;
        if !(s.is_finite() && s > 0.0) {
            return None;
        }
        let to_out = |p: Point| Point::new((p.x - o.x) / s, (p.y - o.y) / s + y_off);
        Some(Bounds { min: to_out(input.min), max: to_out(input.max) })
    }

    /// The bitmap as a texture: ink as the threshold sees it, or grey levels with grayscale fill.
    fn texture(&mut self, ctx: &egui::Context) -> Option<egui::TextureId> {
        let src = self.source.as_ref()?;
        let img = src.input.image.as_ref()?;
        let gray = self.job.fill.enabled && self.job.fill.grayscale;
        let key = (src.id, self.job.trace.threshold, gray);
        if let Some(tex) = &self.cache.texture
            && tex.key == key
        {
            return Some(tex.handle.id());
        }
        let color = bitmap_preview(&img.pixels, self.job.trace.threshold, gray);
        let handle = ctx.load_texture("draw_source_image", color, egui::TextureOptions::NEAREST);
        let id = handle.id();
        self.cache.texture = Some(ImageTexture { key, handle });
        Some(id)
    }
}

fn error_code(e: &DrawError) -> &'static str {
    match e {
        DrawError::NoInput => "draw.no_input",
        DrawError::NothingToDraw => "draw.nothing_to_draw",
        DrawError::InvalidImage { .. } => "draw.invalid_image",
        DrawError::InvalidOption { .. } => "draw.invalid_option",
        DrawError::Gcode(_) => "draw.gcode",
    }
}

fn unit_name(u: Units) -> &'static str {
    match u {
        Units::Millimetre => "mm",
        Units::Centimetre => "cm",
        Units::Metre => "m",
        Units::Inch => "in",
        Units::Foot => "ft",
        Units::Point => "pt",
        Units::Pixel => "px (96 dpi)",
    }
}

fn section(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::CollapsingHeader::new(RichText::new(title).strong()).id_salt(title).default_open(true).show(ui, add);
}

/// A label above a full-width slider, linked for screen readers.
fn labelled_slider(ui: &mut egui::Ui, label: &str, slider: egui::Slider<'_>) -> egui::Response {
    let l = ui.label(label);
    ui.add(slider).labelled_by(l.id)
}

/// Two sliders for S min and S max with a bar showing the range; S min stays below S max like
/// draw.html's dual slider (setting S min to 150 with S max 100 gives S99).
fn power_range(ui: &mut egui::Ui, lang: Lang, s_min: &mut u8, s_max: &mut u8) {
    let width = ui.available_width().min(260.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 6.0), Sense::hover());
    let x = |v: u8| rect.left() + rect.width() * f32::from(v) / 255.0;
    ui.painter().rect_filled(rect, 3.0, ui.visuals().widgets.inactive.bg_fill);
    ui.painter().rect_filled(
        Rect::from_x_y_ranges(x(*s_min)..=x(*s_max), rect.y_range()),
        3.0,
        Color32::from_rgb(217, 119, 6),
    );
    let min_changed = labelled_slider(ui, t(lang, "draw.s_min"), egui::Slider::new(s_min, 0..=255)).changed();
    let max_changed = labelled_slider(ui, t(lang, "draw.s_max"), egui::Slider::new(s_max, 0..=255)).changed();
    if *s_min >= *s_max {
        if min_changed || !max_changed {
            if *s_max == 0 {
                *s_max = 1;
            }
            *s_min = *s_max - 1;
        } else {
            if *s_min == 255 {
                *s_min = 254;
            }
            *s_max = *s_min + 1;
        }
    }
}

/// RGBA preview of the bitmap: ink in slate over faint paper, downscaled to at most
/// [`MAX_TEXTURE_SIDE`].
fn bitmap_preview(img: &GrayImage, threshold: u8, gray: bool) -> egui::ColorImage {
    let (w, h) = (img.width().max(1), img.height().max(1));
    let step = w.max(h).div_ceil(MAX_TEXTURE_SIDE).max(1);
    let (tw, th) = (w.div_ceil(step), h.div_ceil(step));
    let mut rgba = Vec::with_capacity((tw * th * 4) as usize);
    for ty in 0..th {
        for tx in 0..tw {
            let (x, y) = ((tx * step).min(w - 1), (ty * step).min(h - 1));
            let g = img.get_pixel_checked(x, y).map_or(255, |p| p.0[0]);
            let ink = if gray {
                255 - g
            } else if g < threshold {
                255
            } else {
                0
            };
            let a = 24 + (u32::from(ink) * 176 / 255) as u8;
            rgba.extend_from_slice(&[148, 163, 184, a]);
        }
    }
    egui::ColorImage::from_rgba_unmultiplied([tw as usize, th as usize], &rgba)
}

/// The preview's view centre and zoom. `View` keeps them private, so they are read from its
/// `Debug` text (`View { center: Point { x: …, y: … }, zoom: …, … }`).
fn view_params(view: &View) -> Option<(Point, f32)> {
    let s = format!("{view:?}");
    let num = |key: &str| -> Option<f64> {
        let rest = &s[s.find(key)? + key.len()..];
        let end = rest
            .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')))
            .unwrap_or(rest.len());
        rest[..end].parse().ok()
    };
    let (x, y, zoom) = (num("x: ")?, num("y: ")?, num("zoom: ")?);
    (x.is_finite() && y.is_finite() && zoom.is_finite() && zoom > 0.0).then(|| (Point::new(x, y), zoom as f32))
}

/// Same mapping as `preview.rs`.
fn to_screen(rect: Rect, center: Point, zoom: f32, p: Point) -> Pos2 {
    let c = rect.center();
    Pos2::new(c.x + ((p.x - center.x) as f32) * zoom, c.y - ((p.y - center.y) as f32) * zoom)
}

fn to_world(rect: Rect, center: Point, zoom: f32, p: Pos2) -> Point {
    let c = rect.center();
    Point::new(center.x + ((p.x - c.x) / zoom) as f64, center.y - ((p.y - c.y) / zoom) as f64)
}

/// Paints `shape` right after the preview's background rectangle (so below the grid, outlines
/// and toolpath), clipped to the preview. The preview has no image layer, so this finds the
/// background among the shapes painted since `start` and appends the image to it.
fn paint_behind_preview(ui: &egui::Ui, start: usize, preview: Rect, shape: egui::Shape) {
    let layer = ui.layer_id();
    ui.ctx().graphics_mut(|g| {
        let list = g.entry(layer);
        let found = list
            .all_entries()
            .enumerate()
            .skip(start)
            .find(|(_, cs)| matches!(&cs.shape, egui::Shape::Rect(r) if r.rect == preview && r.fill.a() == 255))
            .map(|(i, _)| i);
        if let Some(i) = found {
            list.mutate_shape(egui::layers::ShapeIdx(i), |cs| {
                let bg = std::mem::replace(&mut cs.shape, egui::Shape::Noop);
                cs.shape = egui::Shape::Vec(vec![bg, shape]);
                cs.clip_rect = cs.clip_rect.intersect(preview);
            });
        }
    });
}
