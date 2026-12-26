//! Feeds & speeds: the router calculator, the material reference table and the 10 W laser
//! table. Replaces GORDIX Studio's `params.html`. Every number comes from
//! `beltcam_gcode::params`; this page only lays it out.
//!
//! Additions to the original: the laser table also shows each power as the GORDIX's `S` value
//! (S0–S255) and the row's process name, and the calculator notes when the depth of cut was
//! limited to the 4.0 mm cap (the original showed a minimum above the maximum).

use beltcam_core::{Diagnostic, Severity};
use beltcam_gcode::fmt::{js_num, js_to_fixed};
use beltcam_gcode::params::{
    self, CutterType, DIAMETER_MAX, DIAMETER_MIN, DIAMETER_PRESETS, DIAMETER_STEP, LaserProcess, Localized, Material,
    ReferenceRow, RouterAdvice, RouterInput, format_thousands,
};
use egui::{Color32, RichText};
use serde::{Deserialize, Serialize};

use crate::i18n::{self, Lang, t};
use crate::io::FileIo;

/// This page's UI text: (key, en, zh, ja). Keys start with "params.". Texts are params.html's.
pub const TEXT: i18n::Table = &[
    ("params.title", "Parameters Guide", "參數指南", "加工条件ガイド"),
    (
        "params.warning",
        "Running the Makita RT0700 continuously at low speed for a long time overloads the motor and can cause malfunction, so avoid prolonged low-speed operation. Results depend on belt tension and tool condition. Start conservatively on new materials.",
        "Makita RT0700 長時間連續低速運轉會使馬達過載而導致故障，請避免長時間低速運轉。實際效果取決於皮帶張緊度與刀具狀況，新材質請從保守參數開始。",
        "マキタ RT0700を低速で長時間連続運転すると、モーターに負荷がかかり故障するおそれがあります。低速での長時間運転は避けてください。加工結果はベルトの張りや工具の状態によって変わります。初めて加工する材料では控えめな条件から始めてください。",
    ),
    ("params.tab_cnc", "CNC", "CNC", "CNC"),
    ("params.tab_laser", "Laser", "雷射", "レーザー"),
    ("params.calc_title", "Recommender", "參數建議", "加工条件の目安"),
    ("params.material", "Material", "材質", "材料"),
    ("params.diameter", "Diameter", "刀徑", "ビット直径"),
    ("params.flutes", "Flutes", "刃數", "刃数"),
    ("params.cutter", "Cutter", "刃形", "刃の種類"),
    ("params.preset_8", "1/8\" (or 3mm)", "1/8\" (or 3mm)", "1/8\" (または3 mm)"),
    ("params.preset_4", "1/4\" (or 6mm)", "1/4\" (or 6mm)", "1/4\" (または6 mm)"),
    ("params.flute_1", "1 Flute", "1 刃", "1枚刃"),
    ("params.flute_2", "2 Flutes", "2 刃", "2枚刃"),
    ("params.flute_3", "3 Flutes", "3 刃", "3枚刃"),
    ("params.flute_4", "4 Flutes", "4 刃", "4枚刃"),
    ("params.out_dial", "Makita Dial", "Makita 刻度", "マキタ ダイヤル"),
    ("params.out_feed", "Feed", "走速", "送り速度"),
    ("params.out_doc", "DOC", "下刀深度", "1パスの切込み深さ"),
    ("params.feed_capped", "Feed capped at F2000", "走速上限已限制在 F2000", "送り速度を上限 F2000 に制限しました"),
    (
        "params.doc_capped",
        "Depth of cut limited to {mm} mm per pass",
        "下刀深度已限制為每刀 {mm} mm",
        "1パスの切込み深さを {mm} mm に制限しました",
    ),
    ("params.matrix_title", "Material Reference", "材料對照表", "材料別設定表"),
    ("params.th_material", "Material", "材質", "材料"),
    ("params.th_bit", "Bit", "刀具", "工具"),
    ("params.th_rpm", "Spindle Speed (RPM)", "主軸轉速 (RPM)", "主軸回転数 (RPM)"),
    ("params.th_dial", "Makita Dial", "Makita 刻度", "マキタ ダイヤル"),
    ("params.th_feed", "Feed (F)", "走速 (F)", "送り速度 (F)"),
    ("params.th_doc", "DOC (mm)", "下刀深度 (mm)", "1パスの切込み深さ (mm)"),
    ("params.th_notes", "Notes", "備註", "備考"),
    ("params.to_dial", "Switch to Makita Dial", "切換為 Makita 刻度", "マキタ ダイヤル表示に切替"),
    ("params.to_rpm", "Switch to RPM", "切換為轉速 (RPM)", "回転数 (RPM) 表示に切替"),
    ("params.tip_tab_title", "Tabs", "橋位", "タブ（ブリッジ）"),
    (
        "params.tip_tab_desc",
        "A fully cut-out part can shift or fly off on the final pass. Leave small tabs and trim them afterward.",
        "完全切離的零件會在最後一刀位移或飛出。保留小段橋位，加工後再手動切除。",
        "完全に切り離すと、最後のパスで部品がずれたり飛び出したりすることがあります。小さなタブを残し、加工後に切り取ってください。",
    ),
    ("params.tip_chip_title", "Chips", "切屑", "切りくず"),
    (
        "params.tip_chip_desc",
        "Healthy cutting makes chips, not dust. Squealing or scorching means RPM is too high or feed too slow: lower the dial (not below 3) or raise the feed (max F2000).",
        "健康的切削排出碎屑而非粉末。尖銳摩擦聲或燒焦代表轉速過高或走速過慢：降低刻度（不低於 3）或提高走速（上限 F2000）。",
        "適切な切削では粉ではなく切りくずが出ます。甲高い音や焦げは、回転数が高すぎるか送りが遅すぎる兆候です。ダイヤルを下げる（3未満にしない）か、送りを上げてください（上限 F2000）。",
    ),
    ("params.laser_title", "10W 450nm Laser", "10W 450nm 雷射", "10 W / 450 nm レーザー"),
    ("params.filter_cut", "Cutting", "切割", "切断"),
    ("params.filter_engrave", "Engraving", "雕刻", "彫刻"),
    ("params.th_process", "Process", "加工方式", "加工"),
    ("params.th_power", "Power", "功率", "出力"),
    ("params.th_s", "S (0–255)", "S 值 (0–255)", "S値 (0–255)"),
    ("params.th_speed", "Speed (mm/min)", "速度 (mm/min)", "速度 (mm/min)"),
    ("params.th_passes", "Passes", "次數", "パス数"),
    ("params.th_air", "Air", "吹氣", "エア"),
    (
        "params.s_hint",
        "S is the power word in GORDIX laser G-code: S255 is 100%.",
        "S 為 GORDIX 雷射 G-code 的功率值：S255 即 100%。",
        "S は GORDIX のレーザー用 Gコードの出力値です（S255 = 100%）。",
    ),
    ("params.tip_air_title", "Air Assist", "吹氣輔助", "エアアシスト"),
    (
        "params.tip_air_desc",
        "Turn on for wood, MDF and leather: it clears embers, protects the lens and reduces charring.",
        "切割木材、MDF、皮革時開啟：吹除灰燼避免復燃，保護透鏡並減少焦痕。",
        "木材、MDF、革の切断時に使うと火種を吹き飛ばし、レンズを保護して焦げを抑えられます。",
    ),
    ("params.tip_smoke_title", "Ventilation & Safety", "通風與安全", "換気と安全"),
    (
        "params.tip_smoke_desc",
        "Never process PVC or synthetic leather: it releases corrosive chlorine gas. Work in a ventilated space with a carbon extractor.",
        "嚴禁加工 PVC 與人造皮革，會釋放腐蝕性氯氣。請於通風處操作，並加裝活性碳排煙。",
        "PVCや合成皮革は加工しないでください。腐食性の塩素ガスが発生します。換気のよい場所で作業し、活性炭フィルター付き排煙装置を使用してください。",
    ),
];

const ORANGE: Color32 = Color32::from_rgb(249, 115, 22);
const GREEN: Color32 = Color32::from_rgb(16, 185, 129);

/// Which part of the guide is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Section {
    #[default]
    Cnc,
    Laser,
}

/// What the reference table's speed column shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpeedDisplay {
    #[default]
    Rpm,
    Dial,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ParamsPage {
    pub section: Section,
    /// Calculator input (material, bit diameter, flutes, cutter type).
    pub input: RouterInput,
    pub speed_display: SpeedDisplay,
    pub laser_filter: LaserProcess,
}

impl Default for ParamsPage {
    fn default() -> Self {
        Self {
            section: Section::Cnc,
            input: RouterInput::default(),
            speed_display: SpeedDisplay::Rpm,
            laser_filter: LaserProcess::Cut,
        }
    }
}

/// Language code for `Localized::get`.
pub fn lang_code(lang: Lang) -> &'static str {
    match lang {
        Lang::En => "en",
        Lang::Zh => "zh",
        Lang::Ja => "ja",
    }
}

fn loc(lang: Lang, l: Localized) -> &'static str {
    l.get(lang_code(lang))
}

impl ParamsPage {
    /// Picks a material the way the page does: the material's standard bit is selected too.
    pub fn set_material(&mut self, material: Material) {
        self.input = RouterInput::for_material(material);
    }

    /// The calculator result for the current input (None only for an invalid input, which
    /// the controls cannot produce).
    pub fn advice(&self) -> Option<RouterAdvice> {
        params::recommend(&self.input).ok()
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, lang: Lang, _io: &FileIo, _ctx: &super::PageContext<'_>) {
        ui.horizontal(|ui| {
            ui.heading(t(lang, "params.title"));
            ui.separator();
            ui.selectable_value(&mut self.section, Section::Cnc, t(lang, "params.tab_cnc"));
            ui.selectable_value(&mut self.section, Section::Laser, t(lang, "params.tab_laser"));
        });
        ui.separator();
        egui::ScrollArea::vertical().id_salt("params_scroll").auto_shrink([false, false]).show(ui, |ui| {
            match self.section {
                Section::Cnc => self.cnc_ui(ui, lang),
                Section::Laser => self.laser_ui(ui, lang),
            }
        });
    }

    fn cnc_ui(&mut self, ui: &mut egui::Ui, lang: Lang) {
        warning_box(ui, t(lang, "params.warning"));
        ui.add_space(8.0);
        card(ui, |ui| {
            ui.strong(RichText::new(t(lang, "params.calc_title")).size(16.0));
            ui.add_space(4.0);
            ui.columns(2, |cols| {
                self.calc_inputs(&mut cols[0], lang);
                calc_outputs(&mut cols[1], lang, self.advice().as_ref());
            });
        });
        ui.add_space(8.0);
        card(ui, |ui| self.reference_ui(ui, lang));
        ui.add_space(8.0);
        ui.columns(2, |cols| {
            tip(&mut cols[0], t(lang, "params.tip_tab_title"), t(lang, "params.tip_tab_desc"));
            tip(&mut cols[1], t(lang, "params.tip_chip_title"), t(lang, "params.tip_chip_desc"));
        });
    }

    fn calc_inputs(&mut self, ui: &mut egui::Ui, lang: Lang) {
        let label = ui.label(t(lang, "params.material"));
        let current = self.input.material;
        let mut picked = current;
        egui::ComboBox::from_id_salt("params_material")
            .selected_text(loc(lang, current.name()))
            .width(240.0)
            .show_ui(ui, |ui| {
                for m in Material::ALL {
                    ui.selectable_value(&mut picked, m, loc(lang, m.name()));
                }
            })
            .response
            .labelled_by(label.id);
        if picked != current {
            self.set_material(picked);
        }
        ui.add_space(6.0);

        ui.horizontal(|ui| {
            let label = ui.label(t(lang, "params.diameter"));
            // Edit a copy: the slider snaps to its step in floating point (6.35 becomes
            // 6.3500000000000005), so only take its value when the user moves it.
            let mut d = self.input.diameter;
            let slider = ui
                .add(egui::Slider::new(&mut d, DIAMETER_MIN..=DIAMETER_MAX).step_by(DIAMETER_STEP).show_value(false))
                .labelled_by(label.id);
            if slider.changed() {
                self.input.diameter = (d * 1000.0).round() / 1000.0;
            }
            ui.monospace(RichText::new(format!("{} mm", js_to_fixed(self.input.diameter, 3))).color(ORANGE));
        });
        ui.horizontal(|ui| {
            for (d, key) in DIAMETER_PRESETS.iter().zip(["params.preset_8", "params.preset_4"]) {
                if ui.selectable_label((self.input.diameter - d).abs() < 1e-9, t(lang, key)).clicked() {
                    self.input.diameter = *d;
                }
            }
        });
        ui.add_space(6.0);

        ui.label(t(lang, "params.flutes"));
        ui.horizontal(|ui| {
            for (z, key) in
                [(1u8, "params.flute_1"), (2, "params.flute_2"), (3, "params.flute_3"), (4, "params.flute_4")]
            {
                ui.selectable_value(&mut self.input.flutes, z, t(lang, key));
            }
        });
        ui.add_space(6.0);

        ui.label(t(lang, "params.cutter"));
        ui.horizontal(|ui| {
            for c in [CutterType::Upcut, CutterType::Downcut, CutterType::Straight] {
                ui.selectable_value(&mut self.input.cutter, c, loc(lang, c.name()));
            }
        });
    }

    fn reference_ui(&mut self, ui: &mut egui::Ui, lang: Lang) {
        ui.horizontal(|ui| {
            ui.strong(RichText::new(t(lang, "params.matrix_title")).size(16.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (button, next) = match self.speed_display {
                    SpeedDisplay::Rpm => ("params.to_dial", SpeedDisplay::Dial),
                    SpeedDisplay::Dial => ("params.to_rpm", SpeedDisplay::Rpm),
                };
                if ui.button(t(lang, button)).clicked() {
                    self.speed_display = next;
                }
            });
        });
        ui.add_space(4.0);
        let speed_header = match self.speed_display {
            SpeedDisplay::Rpm => "params.th_rpm",
            SpeedDisplay::Dial => "params.th_dial",
        };
        egui::Grid::new("params_reference").num_columns(6).striped(true).spacing([14.0, 8.0]).show(ui, |ui| {
            for key in ["params.th_material", "params.th_bit", speed_header, "params.th_feed", "params.th_doc"] {
                let text = RichText::new(t(lang, key)).strong();
                ui.label(if key == speed_header { text.color(ORANGE) } else { text });
            }
            ui.label(RichText::new(t(lang, "params.th_notes")).strong());
            ui.end_row();
            for row in params::reference_table() {
                let selected = row.material == self.input.material;
                let name = RichText::new(loc(lang, row.name)).strong();
                ui.label(if selected { name.color(ORANGE) } else { name });
                ui.label(loc(lang, row.bit));
                ui.monospace(reference_speed(row, self.speed_display));
                ui.monospace(range_text(row.feed, js_num));
                ui.monospace(range_text(row.doc, |v| js_to_fixed(v, 1)));
                ui.scope(|ui| {
                    ui.set_max_width(360.0);
                    ui.add(egui::Label::new(RichText::new(loc(lang, row.note)).weak()).wrap());
                });
                ui.end_row();
            }
        });
    }

    fn laser_ui(&mut self, ui: &mut egui::Ui, lang: Lang) {
        warning_box(ui, t(lang, "params.warning"));
        ui.add_space(8.0);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.strong(RichText::new(t(lang, "params.laser_title")).size(16.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // Right-to-left: add in reverse so Cutting stays on the left.
                    ui.selectable_value(
                        &mut self.laser_filter,
                        LaserProcess::Engrave,
                        t(lang, "params.filter_engrave"),
                    );
                    ui.selectable_value(&mut self.laser_filter, LaserProcess::Cut, t(lang, "params.filter_cut"));
                });
            });
            ui.add_space(4.0);
            egui::Grid::new("params_laser").num_columns(7).striped(true).spacing([18.0, 8.0]).show(ui, |ui| {
                for key in [
                    "params.th_material",
                    "params.th_process",
                    "params.th_power",
                    "params.th_s",
                    "params.th_speed",
                    "params.th_passes",
                    "params.th_air",
                ] {
                    ui.label(RichText::new(t(lang, key)).strong());
                }
                ui.end_row();
                for row in params::laser_rows(self.laser_filter) {
                    ui.label(RichText::new(loc(lang, row.material)).strong());
                    ui.label(loc(lang, row.process_name));
                    ui.monospace(format!("{}%", row.power_percent));
                    ui.monospace(format!("S{}", js_num(row.s_value())));
                    ui.monospace(RichText::new(js_num(row.speed)).color(GREEN).strong());
                    ui.label(row.passes.to_string());
                    ui.label(RichText::new(loc(lang, row.air)).weak());
                    ui.end_row();
                }
            });
            ui.add_space(4.0);
            ui.label(RichText::new(t(lang, "params.s_hint")).weak().small());
        });
        ui.add_space(8.0);
        ui.columns(2, |cols| {
            tip(&mut cols[0], t(lang, "params.tip_air_title"), t(lang, "params.tip_air_desc"));
            tip(&mut cols[1], t(lang, "params.tip_smoke_title"), t(lang, "params.tip_smoke_desc"));
        });
    }
}

fn calc_outputs(ui: &mut egui::Ui, lang: Lang, advice: Option<&RouterAdvice>) {
    let Some(a) = advice else { return };
    egui::Grid::new("params_out").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
        ui.label(t(lang, "params.out_dial"));
        ui.horizontal(|ui| {
            ui.label(RichText::new(a.dial.to_string()).size(30.0).strong().color(ORANGE));
            ui.label(RichText::new(a.rpm_text()).monospace().weak());
        });
        ui.end_row();
        ui.label(t(lang, "params.out_feed"));
        ui.label(RichText::new(a.feed_text()).size(20.0).monospace().strong().color(GREEN));
        ui.end_row();
        ui.label(t(lang, "params.out_doc"));
        ui.label(RichText::new(a.doc_text()).size(20.0).monospace().strong());
        ui.end_row();
    });
    ui.add_space(6.0);
    ui.add(egui::Label::new(RichText::new(loc(lang, a.tip)).weak()).wrap());
    for d in a.diagnostics.iter() {
        let color = if d.severity == Severity::Info { Color32::from_rgb(56, 189, 248) } else { ORANGE };
        ui.label(RichText::new(advice_text(lang, d)).strong().color(color));
    }
}

/// Text of a calculator diagnostic in the UI language.
pub fn advice_text(lang: Lang, d: &Diagnostic) -> String {
    let arg = |k: &str| d.args.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str()).unwrap_or("");
    match d.code.as_str() {
        "params.feed_capped" => t(lang, "params.feed_capped").to_owned(),
        "params.doc_capped" => t(lang, "params.doc_capped").replace("{mm}", arg("mm")),
        _ => d.message.clone(),
    }
}

/// The reference table's speed cell: "20,000 ~ 24,000", "15,000", "4 ~ 5" or "3".
pub fn reference_speed(row: &ReferenceRow, display: SpeedDisplay) -> String {
    match display {
        SpeedDisplay::Rpm => range_text(row.rpm, format_thousands),
        SpeedDisplay::Dial => range_text((f64::from(row.dial.0), f64::from(row.dial.1)), js_num),
    }
}

fn range_text(r: (f64, f64), f: impl Fn(f64) -> String) -> String {
    let (a, b) = (f(r.0), f(r.1));
    if a == b { a } else { format!("{a} ~ {b}") }
}

fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::group(ui.style()).inner_margin(12.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}

fn warning_box(ui: &mut egui::Ui, text: &str) {
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(249, 115, 22, 24))
        .stroke(egui::Stroke::new(1.0, Color32::from_rgba_unmultiplied(249, 115, 22, 90)))
        .corner_radius(6.0)
        .inner_margin(10.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(RichText::new(format!("⚠ {text}")).color(ORANGE)).wrap());
        });
}

fn tip(ui: &mut egui::Ui, title: &str, desc: &str) {
    egui::Frame::group(ui.style()).inner_margin(10.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.strong(title);
        ui.add(egui::Label::new(RichText::new(desc).weak()).wrap());
    });
}

// Characters of the Chinese and Japanese text in `beltcam_gcode::params` (material names, bits,
// notes, tips, laser rows). tools/fonts/subset.py only reads this crate's sources, so they are
// listed here to keep them in the bundled font; tests/ui_params.rs checks the list is complete.
// –—、。あいえかがきぎくけげこさしすずせただてでとなにのはへまみめもやらりるれをんアイウェォオカガキクグケスタダチッテト
// ドナニバビフブプベボマミムヤラリルレンー一上下不中事二付代以伸低佳保先克免具出刀刃切刻削前割力加化卡口可合向啟單回垢塗壓
// 失守定宜密實對少屑属層屬岩工布帶平広度廓弱彫快慢或打抑抗抵押拉排推損撕散数料断斷方於旋易暗木材板枚桃植椴楞極標樹櫸櫻止步
// 段比毛氈氧浅深淺減準溶滑濃無焦熔熱燒物玻璃瓦皮目直真着石砂破硬磨箱精紅紋紙織胡能脂脱膜膠與般色荷葉融表裂装調護負貼質走軟
// 転輪轉込送速遅過遞適避邊量金針銅銑鋁鋼鍍鍮鏽閉開關防阻陽集雕雙需面革鞣順風高黃黏黑黒（），
