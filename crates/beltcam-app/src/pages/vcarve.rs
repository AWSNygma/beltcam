//! V-Carve page: medial-axis V-carve, line V-carve and grayscale relief. Replaces GORDIX
//! Studio's `vc.html` ("V-Carve & Grayscale Relief Tool 2.0") with `beltcam-import` and
//! `beltcam-vcarve`.
//!
//! Differences from the original:
//! - Drawings keep their true size, centred on the table centre; the group size fields scale
//!   the whole drawing (the original stretched every file to "Total Width").
//! - DXF files import (the original threw `p.forEach is not a function`).
//! - One job per file: the settings apply to the selected parts and the saved file is exactly
//!   the toolpath shown. Changing a setting marks the toolpath out of date until Update
//!   Toolpath is pressed; feeds and safe Z apply at once (they do not change the toolpath), as
//!   does everything in line V-carve mode (it is fast).
//! - Changing the tool type keeps the other values; loading a file without shapes clears the
//!   previous one; all parts start selected.
//! - New: flat end mill, flat-bottom option, plunge feed and safe Z, join open paths, the
//!   units for unitless DXF files, placement of the centre.

mod model;

use beltcam_core::{JobOutput, Path, Point, Units};
use beltcam_import::FileFormat;
use beltcam_vcarve::{CarveRegion, Plan, ReliefMode, ToolKind, VCarveError, format_hms};
use egui::{Color32, RichText};
use serde::{Deserialize, Serialize};

use crate::i18n::{self, Lang, t};
use crate::io::FileIo;
use crate::job::{JobPanel, JobResult};
use crate::widgets;
use model::{Loaded, is_carved, list_order, nesting};
pub use model::{Method, Settings};

/// This page's UI text: (key, en, zh, ja). Keys start with "vcarve.".
pub const TEXT: i18n::Table = &[
    (
        "vcarve.title",
        "V-Carve & Grayscale Relief Tool 2.0",
        "轉檔工具 2.0 (V雕刻 & 灰階浮雕)",
        "Vカービング・グレースケール浮き彫りツール 2.0",
    ),
    ("vcarve.step1", "Step 1: File & Parsing", "第一步：檔案與解析", "ステップ1：ファイル選択と解析"),
    ("vcarve.choose", "Choose File", "選擇檔案", "ファイルを選択"),
    ("vcarve.no_file", "No file selected", "尚未選擇任何檔案", "ファイルが選択されていません"),
    ("vcarve.filter", "Drawings and images", "圖檔與影像", "図面と画像"),
    ("vcarve.read_error", "Could not read the file", "無法讀取檔案", "ファイルを読み込めません"),
    ("vcarve.size_in_file", "Size in the file", "檔案中的尺寸", "ファイル上の寸法"),
    ("vcarve.units", "Units", "單位", "単位"),
    ("vcarve.units_assumed", "assumed", "假設", "推定"),
    ("vcarve.pixels", "pixels", "像素", "ピクセル"),
    (
        "vcarve.no_shapes",
        "No shapes found in this file.",
        "此檔案中沒有可用的圖形。",
        "このファイルには図形がありません。",
    ),
    (
        "vcarve.joined",
        "{n} open paths joined into longer or closed shapes.",
        "已將 {n} 條開放路徑連接為較長或封閉的圖形。",
        "{n} 本の開いたパスを連結しました。",
    ),
    ("vcarve.join", "Join open paths", "連接開放路徑", "開いたパスを連結"),
    ("vcarve.dxf_units", "DXF units if the file has none", "DXF 未指定時的單位", "DXF に単位がない場合"),
    ("vcarve.image_width", "Total Width (mm)", "整體寬 (mm)", "全体幅 (mm)"),
    ("vcarve.threshold", "Threshold", "黑白門檻", "しきい値"),
    ("vcarve.trace_smoothing", "Outline smoothing", "輪廓平滑", "輪郭のスムージング"),
    ("vcarve.method", "Method", "加工方式", "加工方法"),
    ("vcarve.m_vcarve", "V-Carve (centre line)", "V 雕刻（中心線）", "Vカービング（中心線）"),
    ("vcarve.m_line", "Line V-Carve", "路線V雕刻", "線のVカービング"),
    ("vcarve.m_relief", "Grayscale Relief", "灰階浮雕", "グレースケール浮き彫り"),
    (
        "vcarve.relief_needs_image",
        "Grayscale relief needs a bitmap (PNG, JPEG, WebP, BMP, GIF).",
        "灰階浮雕需要點陣圖（PNG、JPEG、WebP、BMP、GIF）。",
        "グレースケール浮き彫りにはビットマップ画像（PNG・JPEG・WebP・BMP・GIF）が必要です。",
    ),
    ("vcarve.step2", "Step 2: Parts List", "第二步：零件清單", "ステップ2：パーツ一覧"),
    ("vcarve.sort_hint", "(Sorted large to small)", "（已依大到小排序）", "（大きい順）"),
    ("vcarve.select_all", "Select All / Invert", "全選 / 反選", "すべて選択 / 選択を反転"),
    ("vcarve.part", "Part", "零件", "パーツ"),
    ("vcarve.tag_convex", "Convex (No Machining)", "凸 (不加工)", "凸部（加工なし）"),
    ("vcarve.tag_concave", "Concave (Machining)", "凹 (加工)", "凹部（加工あり）"),
    ("vcarve.tag_line", "Line Path", "線條加工", "線加工"),
    ("vcarve.tag_relief", "Grayscale Relief", "灰階浮雕", "グレースケール浮き彫り"),
    (
        "vcarve.tag_open",
        "Open path (line V-carve only)",
        "開放路徑（僅路線V雕刻）",
        "開いたパス（線のVカービングのみ）",
    ),
    ("vcarve.not_applied", "Not Applied", "未應用", "未適用"),
    ("vcarve.show", "Show", "顯示", "表示"),
    ("vcarve.group_size", "Selected Group Size", "選中零件群組尺寸", "選択中グループの寸法"),
    ("vcarve.relief_size", "Image size on the material", "影像加工尺寸", "加工する画像の寸法"),
    ("vcarve.width", "Width", "寬度", "幅"),
    ("vcarve.height", "Height", "高度", "高さ"),
    ("vcarve.keep_aspect", "Keep aspect ratio", "保持長寬比", "縦横比を保持"),
    ("vcarve.true_size", "True size", "原始尺寸", "実寸"),
    ("vcarve.scale", "Scale", "縮放", "倍率"),
    ("vcarve.center_x", "Centre X", "中心 X", "中心 X"),
    ("vcarve.center_y", "Centre Y", "中心 Y", "中心 Y"),
    (
        "vcarve.selection_hint",
        "Select parts in the list to carve them.",
        "請在清單中勾選要加工的零件。",
        "一覧から加工するパーツを選択してください。",
    ),
    ("vcarve.job", "Machining Parameters (mm)", "加工參數設定(mm)", "加工条件 (mm)"),
    ("vcarve.tool_type", "Tool Type", "刀具類型", "工具の種類"),
    ("vcarve.tool_vbit", "V-Carve Bit", "V型雕刻刀", "Vビット"),
    ("vcarve.tool_ball", "Ball Nose Cutter", "圓頭刀 (Ball Nose)", "ボールエンドミル"),
    ("vcarve.tool_flat", "Flat End Mill", "平刀", "フラットエンドミル"),
    ("vcarve.tool_dia", "Tool Diameter (mm)", "刀具直徑 (mm)", "工具径 (mm)"),
    ("vcarve.vbit_angle", "V-Bit Angle (deg)", "V型刀具角度 (度)", "Vビット角度 (°)"),
    ("vcarve.depth", "Machining Depth", "加工深度", "加工深さ"),
    ("vcarve.region", "V-Carve Region", "V-Carve 雕刻區域選擇", "Vカービング領域"),
    (
        "vcarve.region_even",
        "Carve Cavity (Default Blue Fill)",
        "雕刻凹部 (預設藍色填滿)",
        "凹部を彫刻（既定・青色部分）",
    ),
    ("vcarve.region_odd", "Carve Core (Inverted)", "雕刻凸部 (反轉加工)", "凸部を彫刻（反転）"),
    (
        "vcarve.relief_mode",
        "Engraving Mode (Intaglio / Relief)",
        "浮雕模式 (陰刻 / 陽刻)",
        "彫刻方式（沈み彫り / 浮き彫り）",
    ),
    (
        "vcarve.relief_intaglio",
        "Intaglio (Black Deep, White Shallow)",
        "陰刻 (黑深白淺)",
        "沈み彫り（黒を深く、白を浅く）",
    ),
    ("vcarve.relief_relief", "Relief (White Deep, Black Shallow)", "陽刻 (白深黑淺)", "浮き彫り（白を深く、黒を浅く）"),
    ("vcarve.pass_angle", "Path Angle (deg)", "路徑方向 (角度)", "経路角度 (度)"),
    ("vcarve.stepover", "Fineness (mm)", "精緻度 (mm)", "経路間隔 (mm)"),
    (
        "vcarve.ball_comp",
        "Ball-nose compensation: the tool is lifted wherever the ball would cut into higher parts of the image.",
        "圓頭刀補償：刀球會削入影像較高部分之處自動抬刀。",
        "ボールエンド補正：ボールが画像の高い部分に食い込む所では工具を持ち上げます。",
    ),
    (
        "vcarve.flat_comp",
        "Flat end mill compensation: the tool is lifted wherever its flat end would cut into higher parts of the image.",
        "平刀補償：平底會削入影像較高部分之處自動抬刀。",
        "フラット補正：工具の底が画像の高い部分に食い込む所では工具を持ち上げます。",
    ),
    ("vcarve.smoothness", "Simplification", "簡化度", "簡略化"),
    (
        "vcarve.flat_bottom",
        "Flat bottom where the bit cannot reach",
        "刀具無法觸及處以平底加工",
        "届かない部分は平底で加工",
    ),
    (
        "vcarve.flat_bottom_hint",
        "Areas wider than the bit reaches at this depth are cut at full depth along the centre line; the material left uncut is reported.",
        "比刀具在此深度可觸及範圍更寬的區域，沿中心線以全深加工，並回報未切除的面積。",
        "この深さで工具が届かない広い部分は中心線に沿って最大深さで加工し、削り残しを報告します。",
    ),
    ("vcarve.resolution", "Resolution (mm)", "解析度 (mm)", "解像度 (mm)"),
    ("vcarve.feed", "Feed Rate", "進給速率", "送り速度"),
    ("vcarve.plunge", "Plunge feed", "下刀速率", "突っ込み送り"),
    ("vcarve.safe_z", "Safe Z (mm)", "安全高度 Z (mm)", "安全高さ Z (mm)"),
    ("vcarve.update", "Update Toolpath", "更新計算路徑", "加工経路を更新"),
    (
        "vcarve.stale",
        "Settings changed since the last update. Press Update Toolpath.",
        "設定已變更，請按「更新計算路徑」。",
        "設定が変更されました。「加工経路を更新」を押してください。",
    ),
    (
        "vcarve.not_computed",
        "Press Update Toolpath to compute the toolpath.",
        "請按「更新計算路徑」計算加工路徑。",
        "「加工経路を更新」を押して加工経路を計算してください。",
    ),
    ("vcarve.est_time", "Est. Total Machining Time", "預估總加工時間", "推定加工時間"),
    ("vcarve.est_note", "V-Carve tool's own estimate", "V 雕刻工具的估算", "Vカービングツール自身の見積り"),
    (
        "vcarve.err_too_wide",
        "Current configuration cannot execute V-Carve. Please increase cutting depth, bit angle or tool diameter, or reduce overall width.",
        "目前配置無法執行V 雕刻。請增加加工深度、刀具角度或直徑，或調低整體寬",
        "現在の設定ではVカービングを実行できません。加工深さ、ビット角度、工具径を大きくするか、全体幅を小さくしてください。",
    ),
    (
        "vcarve.err_widest",
        "The widest area is {w} mm; the bit reaches {r} mm at this depth. Or turn on the flat bottom option.",
        "最寬區域為 {w} mm，刀具在此深度只能觸及 {r} mm。也可開啟平底加工選項。",
        "最も広い部分は {w} mm、この深さで工具が届くのは {r} mm です。平底加工をオンにすることもできます。",
    ),
    (
        "vcarve.err_nothing",
        "Nothing to carve: none of the selected parts is a machined area with these settings.",
        "沒有可加工的區域：所選零件在目前設定下都不是加工區域。",
        "加工する部分がありません：選択したパーツはこの設定では加工対象ではありません。",
    ),
    ("vcarve.err_no_parts", "Select at least one part.", "請至少選擇一個零件。", "パーツを1つ以上選択してください。"),
];

const ORANGE: Color32 = Color32::from_rgb(234, 88, 12);
const RED: Color32 = Color32::from_rgb(239, 68, 68);
const AMBER: Color32 = Color32::from_rgb(250, 204, 21);

/// What a toolpath was computed from; the toolpath is out of date when this changes.
#[derive(Clone, Debug, PartialEq)]
struct Key {
    generation: u64,
    settings: Settings,
    scale: f64,
    flags: Vec<(bool, bool)>,
}

/// What the shown G-code and summary were made for.
#[derive(Clone, Debug, PartialEq)]
struct ShownKey {
    lang: Lang,
    table_number: usize,
    table: beltcam_core::machine::Table,
    motion: beltcam_vcarve::Motion,
}

/// (generation, scale, centre, part flags, method) the cached outlines were drawn for.
type OutlineKey = (u64, f64, Point, Vec<(bool, bool)>, Method);

/// Outlines drawn in the preview, cached until the drawing, placement or selection changes.
#[derive(Clone, Debug, Default)]
struct Outlines {
    key: Option<OutlineKey>,
    others: Vec<Path>,
    selected: Vec<Path>,
}

#[derive(Clone, Debug, Default)]
struct State {
    loaded: Option<Loaded>,
    /// Bumped on every load and re-import.
    generation: u64,
    plan: Option<Plan>,
    error: Option<VCarveError>,
    planned: Option<Key>,
    planned_diameter: f64,
    result: JobResult,
    shown: Option<ShownKey>,
    panel: JobPanel,
    outlines: Outlines,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct VCarvePage {
    pub settings: Settings,
    #[serde(skip)]
    state: State,
}

impl VCarvePage {
    /// Loads a file as if it had been opened with Choose File (used by tests).
    pub fn load_bytes(&mut self, name: &str, bytes: Vec<u8>) {
        let l = Loaded::open(name, bytes, &self.settings);
        if !l.is_raster() && self.settings.method == Method::Relief {
            self.settings.method = Method::VCarve;
        }
        let s = &mut self.state;
        s.loaded = Some(l);
        s.generation += 1;
        s.plan = None;
        s.error = None;
        s.planned = None;
        s.shown = None;
        s.result = JobResult::default();
        s.panel.refit();
    }

    /// The program and checks currently shown (what Save writes).
    pub fn result(&self) -> &JobResult {
        &self.state.result
    }

    /// The original page's time estimate of the current toolpath, in seconds.
    pub fn estimate_seconds(&self) -> Option<f64> {
        self.state.plan.as_ref().map(Plan::estimate_seconds)
    }

    /// Name the G-code is saved under: `<stem>.gcode`.
    pub fn file_name(&self) -> String {
        let name = self.state.loaded.as_ref().map(|l| l.name.as_str()).unwrap_or("vcarve");
        let stem = name.rsplit_once('.').map(|(s, _)| s).filter(|s| !s.is_empty()).unwrap_or(name);
        format!("{stem}.gcode")
    }

    /// Sets the width of the selected parts (scales the drawing), like typing in Width.
    pub fn set_group_width(&mut self, width: f64) {
        if let Some(l) = &mut self.state.loaded {
            let b = l.selected_bounds();
            if b.width() > 1e-9 && width > 0.0 {
                l.scale = width / b.width();
            }
        }
    }

    fn key(&self) -> Option<Key> {
        let l = self.state.loaded.as_ref()?;
        let usable = if self.settings.method == Method::Relief { l.is_raster() } else { !l.parts.is_empty() };
        usable.then(|| Key {
            generation: self.state.generation,
            settings: self.settings.plan_key(),
            scale: l.scale,
            flags: l.flags(),
        })
    }

    fn run(&mut self, key: Key) {
        let Some(l) = &self.state.loaded else { return };
        match model::plan(l, &self.settings) {
            Ok(p) => {
                self.state.plan = Some(p);
                self.state.error = None;
            }
            Err(e) => {
                self.state.plan = None;
                self.state.error = Some(e);
            }
        }
        self.state.planned = Some(key);
        self.state.planned_diameter = self.settings.tool.diameter;
        self.state.shown = None;
    }

    /// Rewrites the G-code and its summary when the toolpath, feeds, language or table changed.
    fn refresh_result(&mut self, lang: Lang, ctx: &super::PageContext<'_>, busy: bool) {
        let motion = self.settings.motion();
        let key = ShownKey { lang, table_number: ctx.table_number, table: *ctx.table, motion };
        let s = &mut self.state;
        if s.shown.as_ref() == Some(&key) || (busy && s.shown.is_some()) {
            return;
        }
        s.result = if let Some(plan) = &mut s.plan {
            plan.motion = motion;
            match plan.to_gcode() {
                Ok(gcode) => JobResult::from_output(
                    JobOutput { gcode, diagnostics: plan.diagnostics.clone() },
                    ctx,
                    s.planned_diameter,
                ),
                Err(e) => JobResult::from_error(e.code(), error_text(lang, &e)),
            }
        } else if let Some(e) = &s.error {
            JobResult::from_error(e.code(), error_text(lang, e))
        } else {
            JobResult::default()
        };
        s.shown = Some(key);
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, lang: Lang, io: &FileIo, ctx: &super::PageContext<'_>) {
        for f in io.take("vcarve") {
            self.load_bytes(&f.name, f.bytes);
        }
        let busy = ui.input(|i| i.pointer.any_down());
        if !busy
            && self.settings.method != Method::Relief
            && let Some(l) = &mut self.state.loaded
            && l.needs_reimport(&self.settings)
        {
            l.reimport(&self.settings);
            self.state.generation += 1;
        }

        let mut update = false;
        egui::Panel::left("vcarve_settings").resizable(true).default_size(340.0).show(ui, |ui| {
            // The main action stays visible at the bottom of the panel however far the
            // settings above it are scrolled.
            egui::Panel::bottom("vcarve_update").show(ui, |ui| {
                ui.add_space(6.0);
                update = self.update_button(ui, lang);
                ui.add_space(4.0);
            });
            egui::ScrollArea::vertical().id_salt("vcarve_left").show(ui, |ui| {
                self.settings_ui(ui, lang, io);
            });
        });

        let key = self.key();
        let stale = key.is_some() && self.state.planned != key;
        if let Some(k) = key
            && (update || (self.settings.method == Method::Line && stale && !busy))
        {
            self.run(k);
        }
        let stale = self.key().is_some() && self.state.planned != self.key();
        self.refresh_result(lang, ctx, busy);

        let file_name = self.file_name();
        egui::Panel::right("vcarve_summary").resizable(false).default_size(300.0).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong(t(lang, "vcarve.est_time"));
                let est = self.state.plan.as_ref().map(Plan::estimate_seconds).unwrap_or(0.0);
                ui.monospace(RichText::new(format_hms(est)).strong().color(ORANGE));
            });
            ui.label(RichText::new(t(lang, "vcarve.est_note")).weak().small());
            if stale {
                let k = if self.state.planned.is_some() { "vcarve.stale" } else { "vcarve.not_computed" };
                ui.label(RichText::new(format!("⚠ {}", t(lang, k))).color(AMBER));
            }
            ui.separator();
            let s = &mut self.state;
            s.panel.summary_ui(ui, lang, ctx, &s.result, io, &file_name);
        });

        self.update_outlines();
        egui::CentralPanel::default().show(ui, |ui| {
            let s = &mut self.state;
            s.panel.preview_ui(ui, lang, ctx, &s.result, &s.outlines.others, &s.outlines.selected);
        });
    }

    fn update_outlines(&mut self) {
        let center = self.settings.center();
        let method = self.settings.method;
        let s = &mut self.state;
        let Some(l) = &s.loaded else {
            s.outlines = Outlines::default();
            return;
        };
        let key = Some((s.generation, l.scale, center, l.flags(), method));
        if s.outlines.key == key && method != Method::Relief {
            return;
        }
        // A new size or position moves the drawing out of view; fit it again.
        if let Some((generation, scale, old_center, _, _)) = s.outlines.key
            && generation == s.generation
            && (scale != l.scale || old_center != center)
        {
            s.panel.refit();
        }
        s.outlines.others.clear();
        s.outlines.selected.clear();
        if method == Method::Relief {
            if let Some(img) = &l.image {
                let (w, h) = self.settings.relief_size(img);
                let (x0, y0) = (center.x - w / 2.0, center.y - h / 2.0);
                s.outlines.selected.push(Path::closed(vec![
                    Point::new(x0, y0),
                    Point::new(x0 + w, y0),
                    Point::new(x0 + w, y0 + h),
                    Point::new(x0, y0 + h),
                ]));
            }
        } else {
            let xf = l.transform(center);
            for (i, p) in l.parts.iter().enumerate().filter(|(_, p)| p.visible) {
                let v = if p.selected { &mut s.outlines.selected } else { &mut s.outlines.others };
                v.push(l.placed(i, &xf));
            }
        }
        s.outlines.key = key;
    }

    /// The left panel's settings.
    fn settings_ui(&mut self, ui: &mut egui::Ui, lang: Lang, io: &FileIo) {
        ui.heading(t(lang, "vcarve.title"));
        egui::CollapsingHeader::new(t(lang, "vcarve.step1")).id_salt("vc_file").default_open(true).show(ui, |ui| {
            self.file_ui(ui, lang, io);
        });
        egui::CollapsingHeader::new(format!("{} {}", t(lang, "vcarve.step2"), t(lang, "vcarve.sort_hint")))
            .id_salt("vc_parts")
            .default_open(true)
            .show(ui, |ui| self.parts_ui(ui, lang));
        egui::CollapsingHeader::new(t(lang, "vcarve.job")).id_salt("vc_job").default_open(true).show(ui, |ui| {
            self.size_ui(ui, lang);
            ui.separator();
            self.job_ui(ui, lang);
        });
    }

    /// The Update Toolpath button. Returns true when it was pressed.
    fn update_button(&mut self, ui: &mut egui::Ui, lang: Lang) -> bool {
        let mut update = false;
        let enabled = self.key().is_some();
        let button = egui::Button::new(RichText::new(t(lang, "vcarve.update")).strong().color(Color32::WHITE))
            .fill(ORANGE)
            .min_size(egui::vec2(ui.available_width(), 34.0));
        if ui.add_enabled(enabled, button).clicked() {
            update = true;
        }
        update
    }

    fn file_ui(&mut self, ui: &mut egui::Ui, lang: Lang, io: &FileIo) {
        if ui.button(t(lang, "vcarve.choose")).clicked() {
            io.open(
                ui.ctx(),
                "vcarve",
                &[(t(lang, "vcarve.filter"), &["svg", "dxf", "png", "jpg", "jpeg", "webp", "bmp", "gif"])],
            );
        }
        let s = &mut self.settings;
        let Some(l) = &self.state.loaded else {
            ui.label(RichText::new(t(lang, "vcarve.no_file")).weak());
            return;
        };
        ui.monospace(&l.name);
        if let Some(e) = &l.error {
            ui.label(RichText::new(format!("● {}: {e}", t(lang, "vcarve.read_error"))).color(RED));
        } else {
            if let Some(img) = &l.image {
                ui.label(format!(
                    "{}: {} × {} {}",
                    t(lang, "vcarve.size_in_file"),
                    img.width(),
                    img.height(),
                    t(lang, "vcarve.pixels")
                ));
            } else {
                let b = l.drawing.bounds();
                if !b.is_empty() {
                    ui.label(format!("{}: {:.2} × {:.2} mm", t(lang, "vcarve.size_in_file"), b.width(), b.height()));
                }
                let units = match (l.drawing.source_units, l.format) {
                    (Some(u), _) => u.symbol().to_string(),
                    (None, Some(FileFormat::Dxf)) => {
                        format!("{} ({})", l.import_opts.dxf.assume_units.symbol(), t(lang, "vcarve.units_assumed"))
                    }
                    _ => "mm".to_string(),
                };
                ui.label(format!("{}: {units}", t(lang, "vcarve.units")));
            }
            if l.parts.is_empty() && !(l.is_raster() && s.method == Method::Relief) {
                ui.label(RichText::new(t(lang, "vcarve.no_shapes")).color(AMBER));
            }
            if l.joins > 0 {
                ui.label(RichText::new(t(lang, "vcarve.joined").replace("{n}", &l.joins.to_string())).weak());
            }
            if !l.drawing.diagnostics.is_empty() {
                widgets::diagnostics(ui, lang, &l.drawing.diagnostics);
            }
        }
        let is_raster = l.is_raster();
        let is_dxf = l.format == Some(FileFormat::Dxf);
        ui.add_space(4.0);
        egui::Grid::new("vc_file_grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            if is_raster {
                drag(ui, t(lang, "vcarve.image_width"), &mut s.image_width, 1.0..=5000.0, 0.5, 2, " mm");
                if s.method != Method::Relief {
                    let mut th = f64::from(s.threshold);
                    drag(ui, t(lang, "vcarve.threshold"), &mut th, 0.0..=255.0, 1.0, 0, "");
                    s.threshold = th as u8;
                    let mut sm = f64::from(s.trace_smoothing);
                    drag(ui, t(lang, "vcarve.trace_smoothing"), &mut sm, 0.0..=6.0, 0.05, 0, "");
                    s.trace_smoothing = sm as u8;
                }
            }
            if is_dxf {
                let label = ui.label(t(lang, "vcarve.dxf_units"));
                egui::ComboBox::from_id_salt("vc_dxf_units")
                    .selected_text(s.dxf_units.symbol())
                    .show_ui(ui, |ui| {
                        for u in [Units::Millimetre, Units::Centimetre, Units::Inch] {
                            ui.selectable_value(&mut s.dxf_units, u, u.symbol());
                        }
                    })
                    .response
                    .labelled_by(label.id);
                ui.end_row();
            }
        });
        if !is_raster {
            ui.checkbox(&mut s.join_open, t(lang, "vcarve.join"));
        }
        ui.add_space(4.0);
        ui.strong(t(lang, "vcarve.method"));
        ui.horizontal_wrapped(|ui| {
            ui.radio_value(&mut s.method, Method::VCarve, t(lang, "vcarve.m_vcarve"));
            ui.radio_value(&mut s.method, Method::Line, t(lang, "vcarve.m_line"));
            let relief = egui::RadioButton::new(s.method == Method::Relief, t(lang, "vcarve.m_relief"));
            if ui.add_enabled(is_raster, relief).on_disabled_hover_text(t(lang, "vcarve.relief_needs_image")).clicked()
            {
                s.method = Method::Relief;
            }
        });
    }

    fn parts_ui(&mut self, ui: &mut egui::Ui, lang: Lang) {
        let method = self.settings.method;
        let region = self.settings.region;
        let Some(l) = &mut self.state.loaded else { return };
        if method == Method::Relief {
            if let Some(img) = &l.image {
                let (w, h) = self.settings.relief_size(img);
                ui.horizontal_wrapped(|ui| {
                    ui.strong(format!("{} 1", t(lang, "vcarve.part")));
                    tag(ui, t(lang, "vcarve.tag_relief"), Color32::from_rgb(168, 85, 247));
                    ui.monospace(format!("{w:.1} x {h:.1} mm"));
                });
            }
            return;
        }
        if l.parts.is_empty() {
            return;
        }
        if ui.button(t(lang, "vcarve.select_all")).clicked() {
            l.select_all_or_none();
        }
        let (parents, levels) = nesting(&l.parts);
        let order = list_order(&parents);
        let scale = l.scale;
        egui::ScrollArea::vertical().id_salt("vc_part_list").max_height(240.0).show(ui, |ui| {
            for i in order {
                let p = &mut l.parts[i];
                ui.horizontal(|ui| {
                    let label = format!("{} {}", t(lang, "vcarve.part"), p.id);
                    ui.add_enabled(p.visible, egui::Checkbox::new(&mut p.selected, label));
                    let (text, color) = if !p.visible {
                        (t(lang, "vcarve.not_applied"), Color32::GRAY)
                    } else if method == Method::Line {
                        (t(lang, "vcarve.tag_line"), Color32::from_rgb(16, 185, 129))
                    } else if !p.path.closed {
                        (t(lang, "vcarve.tag_open"), AMBER)
                    } else if is_carved(region, levels[i]) {
                        (t(lang, "vcarve.tag_concave"), Color32::from_rgb(59, 130, 246))
                    } else {
                        (t(lang, "vcarve.tag_convex"), Color32::from_gray(150))
                    };
                    tag(ui, text, color);
                    let b = p.path.bounds();
                    ui.monospace(format!("{:.1} x {:.1} mm", b.width() * scale, b.height() * scale));
                    if ui.checkbox(&mut p.visible, t(lang, "vcarve.show")).changed() && !p.visible {
                        p.selected = false;
                    }
                });
            }
        });
    }

    fn size_ui(&mut self, ui: &mut egui::Ui, lang: Lang) {
        let s = &mut self.settings;
        let Some(l) = &mut self.state.loaded else { return };
        if s.method == Method::Relief {
            let Some(img) = &l.image else { return };
            ui.strong(t(lang, "vcarve.relief_size"));
            egui::Grid::new("vc_relief_size").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                drag(ui, t(lang, "vcarve.width"), &mut s.image_width, 1.0..=5000.0, 0.5, 2, " mm");
                if s.keep_aspect {
                    let (_, mut h) = s.relief_size(img);
                    let label = ui.label(t(lang, "vcarve.height"));
                    ui.add_enabled(false, egui::DragValue::new(&mut h).fixed_decimals(2).suffix(" mm"))
                        .labelled_by(label.id);
                    ui.end_row();
                } else {
                    drag(ui, t(lang, "vcarve.height"), &mut s.relief_height, 1.0..=5000.0, 0.5, 2, " mm");
                }
            });
            ui.checkbox(&mut s.keep_aspect, t(lang, "vcarve.keep_aspect"));
        } else {
            ui.strong(t(lang, "vcarve.group_size"));
            if !l.any_selected() {
                ui.label(RichText::new(t(lang, "vcarve.selection_hint")).weak());
            } else {
                let b = l.selected_bounds();
                egui::Grid::new("vc_group_size").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                    for (key, raw) in [("vcarve.width", b.width()), ("vcarve.height", b.height())] {
                        let mut v = raw * l.scale;
                        let label = ui.label(t(lang, key));
                        let r = ui
                            .add_enabled(
                                raw > 1e-9,
                                egui::DragValue::new(&mut v)
                                    .range(0.01..=1.0e5)
                                    .speed(0.1)
                                    .fixed_decimals(2)
                                    .suffix(" mm"),
                            )
                            .labelled_by(label.id);
                        if r.changed() && raw > 1e-9 && v > 0.0 {
                            l.scale = v / raw;
                        }
                        ui.end_row();
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(format!("{}: {:.1} %", t(lang, "vcarve.scale"), l.scale * 100.0));
                    if ui.button(t(lang, "vcarve.true_size")).clicked() {
                        l.scale = 1.0;
                    }
                });
            }
        }
        egui::Grid::new("vc_center").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            drag(ui, t(lang, "vcarve.center_x"), &mut s.center_x, -5000.0..=5000.0, 0.5, 2, " mm");
            drag(ui, t(lang, "vcarve.center_y"), &mut s.center_y, -5000.0..=5000.0, 0.5, 2, " mm");
        });
    }

    fn job_ui(&mut self, ui: &mut egui::Ui, lang: Lang) {
        let s = &mut self.settings;
        let relief = s.method == Method::Relief;
        egui::Grid::new("vc_job_grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            let label = ui.label(t(lang, "vcarve.tool_type"));
            let tool_name = |k: ToolKind| match k {
                ToolKind::VBit => t(lang, "vcarve.tool_vbit"),
                ToolKind::BallNose => t(lang, "vcarve.tool_ball"),
                ToolKind::Flat => t(lang, "vcarve.tool_flat"),
            };
            egui::ComboBox::from_id_salt("vc_tool")
                .selected_text(tool_name(s.tool.kind))
                .show_ui(ui, |ui| {
                    for k in [ToolKind::VBit, ToolKind::BallNose, ToolKind::Flat] {
                        ui.selectable_value(&mut s.tool.kind, k, tool_name(k));
                    }
                })
                .response
                .labelled_by(label.id);
            ui.end_row();

            if drag(ui, t(lang, "vcarve.tool_dia"), &mut s.tool.diameter, 0.1..=50.0, 0.05, 2, " mm") {
                // GORDIX Studio resets an out-of-range stepover when the diameter changes.
                let (lo, hi) = s.tool.stepover_range();
                if !(lo..=hi).contains(&s.stepover) {
                    s.stepover = s.tool.default_stepover();
                }
            }
            if s.tool.kind == ToolKind::VBit {
                drag(ui, t(lang, "vcarve.vbit_angle"), &mut s.tool.angle_deg, 10.0..=150.0, 0.5, 0, "°");
            }

            let label = ui.label(t(lang, "vcarve.depth"));
            ui.horizontal(|ui| {
                ui.add(
                    egui::DragValue::new(&mut s.depth).range(0.01..=50.0).speed(0.05).fixed_decimals(2).suffix(" mm"),
                )
                .labelled_by(label.id);
                ui.label(RichText::new(s.tool.max_depth_hint()).weak());
            });
            ui.end_row();

            if relief {
                let label = ui.label(t(lang, "vcarve.relief_mode"));
                let name = |m: ReliefMode| match m {
                    ReliefMode::Intaglio => t(lang, "vcarve.relief_intaglio"),
                    ReliefMode::Relief => t(lang, "vcarve.relief_relief"),
                };
                egui::ComboBox::from_id_salt("vc_relief_mode")
                    .selected_text(name(s.relief_mode))
                    .width(180.0)
                    .show_ui(ui, |ui| {
                        for m in [ReliefMode::Intaglio, ReliefMode::Relief] {
                            ui.selectable_value(&mut s.relief_mode, m, name(m));
                        }
                    })
                    .response
                    .labelled_by(label.id);
                ui.end_row();

                let label = ui.label(t(lang, "vcarve.pass_angle"));
                egui::ComboBox::from_id_salt("vc_pass_angle")
                    .selected_text(format!("{}°", s.pass_angle))
                    .show_ui(ui, |ui| {
                        for a in [0.0, 45.0, 90.0, 135.0] {
                            ui.selectable_value(&mut s.pass_angle, a, format!("{a}°"));
                        }
                    })
                    .response
                    .labelled_by(label.id);
                ui.end_row();

                let label = ui.label(t(lang, "vcarve.stepover"));
                let (lo, hi) = s.tool.stepover_range();
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut s.stepover).range(lo..=hi.max(lo)).speed(0.01).fixed_decimals(2))
                        .labelled_by(label.id);
                    ui.label(RichText::new(s.tool.stepover_hint()).weak());
                });
                ui.end_row();
            } else if s.method == Method::VCarve {
                let label = ui.label(t(lang, "vcarve.region"));
                let name = |r: CarveRegion| match r {
                    CarveRegion::Even => t(lang, "vcarve.region_even"),
                    CarveRegion::Odd => t(lang, "vcarve.region_odd"),
                };
                egui::ComboBox::from_id_salt("vc_region")
                    .selected_text(name(s.region))
                    .width(180.0)
                    .show_ui(ui, |ui| {
                        for r in [CarveRegion::Even, CarveRegion::Odd] {
                            ui.selectable_value(&mut s.region, r, name(r));
                        }
                    })
                    .response
                    .labelled_by(label.id);
                ui.end_row();

                let label = ui.label(t(lang, "vcarve.smoothness"));
                ui.add(egui::Slider::new(&mut s.smoothing, 0.01..=2.0).logarithmic(true).fixed_decimals(2))
                    .labelled_by(label.id);
                ui.end_row();
            }

            drag(ui, t(lang, "vcarve.resolution"), &mut s.resolution, 0.05..=10.0, 0.01, 2, " mm");
            drag(ui, t(lang, "vcarve.feed"), &mut s.feed, 1.0..=20000.0, 5.0, 0, " mm/min");
            drag(ui, t(lang, "vcarve.plunge"), &mut s.plunge_feed, 1.0..=20000.0, 5.0, 0, " mm/min");
            drag(ui, t(lang, "vcarve.safe_z"), &mut s.safe_z, 0.1..=50.0, 0.05, 2, " mm");
        });
        if s.method == Method::VCarve {
            ui.checkbox(&mut s.flat_bottom, t(lang, "vcarve.flat_bottom"));
            ui.label(RichText::new(t(lang, "vcarve.flat_bottom_hint")).weak().small());
        }
        if relief {
            match s.tool.kind {
                ToolKind::BallNose => ui.label(RichText::new(t(lang, "vcarve.ball_comp")).weak().small()),
                ToolKind::Flat => ui.label(RichText::new(t(lang, "vcarve.flat_comp")).weak().small()),
                ToolKind::VBit => ui.label(""),
            };
        }
    }
}

/// A labelled number field in a two-column grid. Returns true when it changed.
fn drag(
    ui: &mut egui::Ui,
    label: &str,
    v: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    speed: f64,
    decimals: usize,
    suffix: &str,
) -> bool {
    let l = ui.label(label);
    let changed = ui
        .add(egui::DragValue::new(v).range(range).speed(speed).fixed_decimals(decimals).suffix(suffix))
        .labelled_by(l.id)
        .changed();
    ui.end_row();
    changed
}

fn tag(ui: &mut egui::Ui, text: &str, color: Color32) {
    ui.label(RichText::new(text).small().strong().color(color));
}

/// A generator error in the current language (GORDIX Studio's own message where it had one).
fn error_text(lang: Lang, e: &VCarveError) -> String {
    match e {
        VCarveError::TooWide { half_width, reach, .. } => format!(
            "{} {}",
            t(lang, "vcarve.err_too_wide"),
            t(lang, "vcarve.err_widest")
                .replace("{w}", &format!("{:.2}", 2.0 * half_width))
                .replace("{r}", &format!("{:.2}", 2.0 * reach))
        ),
        VCarveError::NothingToCarve => t(lang, "vcarve.err_nothing").to_string(),
        VCarveError::NoPaths => t(lang, "vcarve.err_no_parts").to_string(),
        VCarveError::EmptyImage => t(lang, "vcarve.relief_needs_image").to_string(),
        other => other.to_string(),
    }
}
