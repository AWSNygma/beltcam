//! The Parameters Guide (`params.html`): router feeds and speeds and the 10 W laser table.
//!
//! [`recommend`] is the page's calculator (`params.html:856-991`): from a material, bit
//! diameter, flute count and cutter type it gives the Makita dial and RPM, a feed range capped
//! at the GORDIX's F2000 and a depth-of-cut range. [`reference_table`] and [`laser_table`] hold
//! the page's fixed tables. Text is given in English, Traditional Chinese and Japanese, as on
//! the page.

use beltcam_core::{Diagnostic, Diagnostics};
use serde::{Deserialize, Serialize};

use crate::fmt::js_to_fixed;

/// The GORDIX's highest XY feed (mm/min); the calculator never recommends more.
pub const MAX_FEED: f64 = 2000.0;
/// Smallest bit diameter on the page's slider (mm).
pub const DIAMETER_MIN: f64 = 1.0;
/// Largest bit diameter on the page's slider (mm).
pub const DIAMETER_MAX: f64 = 7.0;
/// Slider step (mm).
pub const DIAMETER_STEP: f64 = 0.025;
/// The page's diameter buttons: 1/8" (or 3 mm) and 1/4" (or 6 mm).
pub const DIAMETER_PRESETS: [f64; 2] = [3.175, 6.35];
/// Deepest cut per pass the calculator recommends outside aluminium (mm).
pub const MAX_DOC: f64 = 4.0;

/// A text in the page's three languages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Localized {
    /// English.
    pub en: &'static str,
    /// Traditional Chinese.
    pub zh: &'static str,
    /// Japanese.
    pub ja: &'static str,
}

impl Localized {
    /// Text for a language code (`"en"`, `"zh"`, `"ja"`); English for anything else.
    pub fn get(&self, lang: &str) -> &'static str {
        match lang {
            "zh" | "zh-TW" => self.zh,
            "ja" => self.ja,
            _ => self.en,
        }
    }
}

const fn loc(en: &'static str, zh: &'static str, ja: &'static str) -> Localized {
    Localized { en, zh, ja }
}

/// Materials of the calculator, in the page's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Material {
    /// Softwood and MDF.
    Softwood,
    /// Plywood.
    Plywood,
    /// Hardwood (beech, walnut).
    Hardwood,
    #[serde(rename = "toolingboard")]
    /// Tooling board.
    ToolingBoard,
    /// Acrylic and POM.
    Acrylic,
    #[serde(rename = "doublecolor")]
    /// Two-colour engraving laminate and ABS.
    DoubleColor,
    /// Aluminium, brass and copper.
    Aluminum,
}

/// The calculator's base values for a material at its standard bit (`params.html:874-882`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct MaterialSpec {
    /// Lowest feed at the standard bit (mm/min).
    pub base_min_feed: f64,
    /// Highest feed at the standard bit (mm/min).
    pub base_max_feed: f64,
    /// Smallest depth of cut at the standard bit (mm).
    pub base_min_doc: f64,
    /// Largest depth of cut at the standard bit (mm).
    pub base_max_doc: f64,
    /// Spindle speed (RPM).
    pub rpm: f64,
    /// Bit diameter the base values are for (mm).
    pub std_diameter: f64,
    /// Flute count the base values are for.
    pub std_flutes: u8,
}

impl Material {
    /// All materials in the page's order.
    pub const ALL: [Material; 7] = [
        Material::Softwood,
        Material::Plywood,
        Material::Hardwood,
        Material::ToolingBoard,
        Material::Acrylic,
        Material::DoubleColor,
        Material::Aluminum,
    ];

    /// The page's id (`<option value>`).
    pub fn id(self) -> &'static str {
        match self {
            Material::Softwood => "softwood",
            Material::Plywood => "plywood",
            Material::Hardwood => "hardwood",
            Material::ToolingBoard => "toolingboard",
            Material::Acrylic => "acrylic",
            Material::DoubleColor => "doublecolor",
            Material::Aluminum => "aluminum",
        }
    }

    /// Material for a page id.
    pub fn from_id(id: &str) -> Option<Material> {
        Material::ALL.into_iter().find(|m| m.id() == id)
    }

    /// Name as in the calculator's drop-down.
    pub fn name(self) -> Localized {
        match self {
            Material::Softwood => loc("Softwood / MDF", "軟木 / MDF", "針葉樹 / MDF"),
            Material::Plywood => loc("Plywood", "膠合板", "合板"),
            Material::Hardwood => loc("Hardwood", "硬木", "広葉樹"),
            Material::ToolingBoard => loc("Tooling Board", "代木", "ケミカルウッド"),
            Material::Acrylic => loc("Acrylic / POM", "壓克力 / POM", "アクリル / POM"),
            Material::DoubleColor => loc("Engraving Board / ABS", "雙色板 / ABS", "二層板 / ABS"),
            Material::Aluminum => loc("Soft Metals", "軟金屬", "軟質金属"),
        }
    }

    /// The calculator's base values for this material.
    pub fn spec(self) -> MaterialSpec {
        let s = |base_min_feed, base_max_feed, base_min_doc, base_max_doc, rpm, std_diameter, std_flutes| {
            MaterialSpec { base_min_feed, base_max_feed, base_min_doc, base_max_doc, rpm, std_diameter, std_flutes }
        };
        match self {
            Material::Softwood => s(1200.0, 1600.0, 3.0, 4.0, 22000.0, 6.35, 2),
            Material::Plywood => s(1000.0, 1200.0, 3.0, 3.0, 20000.0, 6.35, 2),
            Material::Hardwood => s(800.0, 1000.0, 1.5, 2.0, 18000.0, 6.35, 2),
            Material::ToolingBoard => s(1200.0, 1500.0, 3.0, 4.0, 18000.0, 6.35, 2),
            Material::Acrylic => s(800.0, 1000.0, 2.0, 3.0, 16000.0, 3.175, 1),
            Material::DoubleColor => s(800.0, 1200.0, 0.5, 1.0, 15000.0, 3.175, 1),
            Material::Aluminum => s(800.0, 1200.0, 0.1, 0.3, 13500.0, 3.175, 1),
        }
    }
}

/// Bit flute shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CutterType {
    /// Up-cut spiral: lifts chips out.
    Upcut,
    /// Down-cut spiral: presses chips down.
    Downcut,
    /// Straight flutes.
    Straight,
}

impl CutterType {
    /// Name of the cutter type.
    pub fn name(self) -> Localized {
        match self {
            CutterType::Upcut => loc("Up-cut", "上旋刀", "アップカット"),
            CutterType::Downcut => loc("Down-cut", "下旋刀", "ダウンカット"),
            CutterType::Straight => loc("Straight", "直刀", "ストレート"),
        }
    }
    /// The tip the page shows under the results.
    pub fn tip(self) -> Localized {
        match self {
            CutterType::Downcut => loc(
                "Down-cut presses chips down, protecting the surface from tear-out.",
                "下旋刀向下壓實，保護表層、減少毛邊。",
                "ダウンカットビットは切りくずを下へ押さえ込み、表面のささくれ（バリ）を抑えます。",
            ),
            CutterType::Upcut => loc(
                "Up-cut lifts chips out, running cool and clear of sticking.",
                "上旋刀向上排屑，散熱佳、不易黏刀。",
                "アップカットビットは切りくずを上へ排出するため、熱がこもりにくく、工具に溶着しにくくなります。",
            ),
            CutterType::Straight => loc(
                "Straight bits exert no up or down force.",
                "直刀無上下推力。",
                "ストレートビットは上下方向の力がかかりません。",
            ),
        }
    }
}

/// Calculator input. The default is the page's start state: softwood, 1/4" 2-flute down-cut.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RouterInput {
    /// Material to cut.
    pub material: Material,
    /// Bit diameter in mm (the page's slider allows 1–7).
    pub diameter: f64,
    /// 1 to 4.
    pub flutes: u8,
    /// Flute shape.
    pub cutter: CutterType,
}

impl Default for RouterInput {
    fn default() -> Self {
        RouterInput::for_material(Material::Softwood)
    }
}

impl RouterInput {
    /// The bit the page selects when a material is picked (`onMaterialChange`): 1/8" 1-flute
    /// up-cut for plastics and metal, 1/4" 2-flute down-cut for wood.
    pub fn for_material(material: Material) -> Self {
        match material {
            Material::Acrylic | Material::DoubleColor | Material::Aluminum => {
                RouterInput { material, diameter: 3.175, flutes: 1, cutter: CutterType::Upcut }
            }
            _ => RouterInput { material, diameter: 6.35, flutes: 2, cutter: CutterType::Downcut },
        }
    }
}

/// Why [`recommend`] cannot give a result.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ParamsError {
    #[error("bit diameter {0} is not a number of millimetres")]
    /// The diameter is not a positive number.
    InvalidDiameter(f64),
    #[error("{0} flutes: choose 1 to 4")]
    /// The flute count is not 1 to 4.
    InvalidFlutes(u8),
}

/// Calculator result.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RouterAdvice {
    /// Makita RT0700/RT0701 speed dial, 1–6.
    pub dial: u8,
    /// Spindle speed (RPM).
    pub rpm: f64,
    /// Feed range in mm/min, rounded the way the page shows it.
    pub feed_min: f64,
    /// Highest recommended feed (mm/min).
    pub feed_max: f64,
    /// The maximum feed was limited to F2000.
    pub feed_capped: bool,
    /// Depth of cut per pass in mm (not rounded; see [`RouterAdvice::doc_text`]).
    pub doc_min: f64,
    /// Largest recommended depth of cut (mm).
    pub doc_max: f64,
    /// Diameter used, after limiting to the slider range.
    pub diameter: f64,
    /// Tip for the cutter type.
    pub tip: Localized,
    /// `params.feed_capped`, `params.doc_capped`, `params.diameter_clamped`.
    pub diagnostics: Diagnostics,
}

impl RouterAdvice {
    /// `F1200 ~ F1600`, as on the page.
    pub fn feed_text(&self) -> String {
        format!("F{} ~ F{}", crate::fmt::js_num(self.feed_min), crate::fmt::js_num(self.feed_max))
    }
    /// `3.0 ~ 4.0 mm`, or `3.0 mm` when both ends round to the same value.
    pub fn doc_text(&self) -> String {
        let (a, b) = (js_to_fixed(self.doc_min, 1), js_to_fixed(self.doc_max, 1));
        if a == b { format!("{a} mm") } else { format!("{a} ~ {b} mm") }
    }
    /// `22,000 RPM`.
    pub fn rpm_text(&self) -> String {
        format!("{} RPM", format_thousands(self.rpm))
    }
    /// `6.350 mm`, the slider label.
    pub fn diameter_text(&self) -> String {
        format!("{} mm", js_to_fixed(self.diameter, 3))
    }
}

/// A whole number with comma thousands separators, as the page shows RPM (`22,000`).
pub fn format_thousands(v: f64) -> String {
    let n = if v.is_finite() { v.round() as i64 } else { 0 };
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// The page's feed rounding (`roundFeed`): to 100 above 500, to 50 above 100, else to 10.
pub fn round_feed(v: f64) -> f64 {
    if v > 500.0 {
        (v / 100.0).round() * 100.0
    } else if v > 100.0 {
        (v / 50.0).round() * 50.0
    } else {
        (v / 10.0).round() * 10.0
    }
}

/// Makita dial for an RPM (`params.html:903-916`).
pub fn makita_dial(rpm: f64) -> u8 {
    if rpm < 11000.0 {
        1
    } else if rpm < 14500.0 {
        2
    } else if rpm < 19500.0 {
        3
    } else if rpm < 24500.0 {
        4
    } else if rpm < 28500.0 {
        5
    } else {
        6
    }
}

/// RPM at a Makita RT0700C/RT0701C dial setting (Makita's published table: 10,000, 12,000,
/// 17,000, 22,000, 27,000 and 30,000 RPM). The page's dial thresholds are the midpoints of
/// these values. None for dials outside 1–6.
pub fn makita_rpm(dial: u8) -> Option<f64> {
    [10000.0, 12000.0, 17000.0, 22000.0, 27000.0, 30000.0].get(usize::from(dial).checked_sub(1)?).copied()
}

/// Runs the calculator (`calculateParams`, `params.html:866-991`).
///
/// One fix: the 4.0 mm depth cap also applies to the minimum, and the minimum is never above
/// the maximum (the page showed "4.4 ~ 4.0 mm" for acrylic with a 7 mm bit).
pub fn recommend(input: &RouterInput) -> Result<RouterAdvice, ParamsError> {
    if !input.diameter.is_finite() || input.diameter <= 0.0 {
        return Err(ParamsError::InvalidDiameter(input.diameter));
    }
    if !(1..=4).contains(&input.flutes) {
        return Err(ParamsError::InvalidFlutes(input.flutes));
    }
    let mut diagnostics = Diagnostics::new();
    let diameter = input.diameter.clamp(DIAMETER_MIN, DIAMETER_MAX);
    if diameter != input.diameter {
        diagnostics.push(
            Diagnostic::info(
                "params.diameter_clamped",
                format!(
                    "Bit diameter {} mm is outside the calculator's 1–7 mm range; {} mm is used",
                    crate::fmt::js_num(input.diameter),
                    crate::fmt::js_num(diameter)
                ),
            )
            .arg("from", crate::fmt::js_num(input.diameter))
            .arg("to", crate::fmt::js_num(diameter)),
        );
    }
    let m = input.material;
    let spec = m.spec();
    let d_factor = diameter / spec.std_diameter;
    let z_factor = f64::from(input.flutes) / f64::from(spec.std_flutes);

    let min_rpm = if m == Material::Aluminum { 12000.0 } else { 15000.0 };
    let rpm = spec.rpm.min(30000.0).max(min_rpm);
    let dial = makita_dial(rpm);

    let k = d_factor.powf(0.6) * (0.6 + 0.4 * z_factor);
    let mut feed_min = spec.base_min_feed * k;
    let mut feed_max = spec.base_max_feed * k;
    match input.cutter {
        CutterType::Straight => {
            feed_min *= 0.9;
            feed_max *= 0.9;
        }
        CutterType::Upcut => {
            feed_min *= 1.05;
            feed_max *= 1.05;
        }
        CutterType::Downcut => {}
    }
    let mut feed_capped = false;
    if feed_max > MAX_FEED {
        feed_max = MAX_FEED;
        feed_capped = true;
    }
    if feed_min > 1900.0 {
        feed_min = 1800.0;
    }
    feed_min = feed_min.max(100.0);
    feed_max = feed_max.max(150.0);

    let mut doc_min = spec.base_min_doc * d_factor;
    let mut doc_max = spec.base_max_doc * d_factor;
    if input.cutter == CutterType::Straight {
        doc_min *= 0.9;
        doc_max *= 0.9;
    }
    if m == Material::Aluminum {
        doc_min = doc_min.clamp(0.1, 0.2);
        doc_max = doc_max.clamp(0.1, 0.3);
    } else {
        doc_max = doc_max.min(MAX_DOC);
        doc_min = doc_min.max(0.2);
        if doc_min > doc_max {
            diagnostics.push(
                Diagnostic::info(
                    "params.doc_capped",
                    format!("Depth of cut limited to {} mm per pass", js_to_fixed(doc_max, 1)),
                )
                .arg("mm", js_to_fixed(doc_max, 1)),
            );
            doc_min = doc_max;
        }
    }
    if feed_capped {
        diagnostics.push(Diagnostic::warning("params.feed_capped", "Feed capped at F2000").arg("max", MAX_FEED));
    }
    Ok(RouterAdvice {
        dial,
        rpm,
        feed_min: round_feed(feed_min),
        feed_max: round_feed(feed_max),
        feed_capped,
        doc_min,
        doc_max,
        diameter,
        tip: input.cutter.tip(),
        diagnostics,
    })
}

/// A row of the page's "Material Reference" table (`params.html:221-278`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct ReferenceRow {
    /// Material of the row.
    pub material: Material,
    /// Material name in the table (longer than the drop-down name for some rows).
    pub name: Localized,
    /// The bit the row is for.
    pub bit: Localized,
    /// Bit diameter (mm).
    pub diameter: f64,
    /// Flute count of the bit.
    pub flutes: u8,
    /// Flute shape of the bit.
    pub cutter: CutterType,
    /// Spindle speed range (RPM); equal ends for a single value.
    pub rpm: (f64, f64),
    /// Makita dial range.
    pub dial: (u8, u8),
    /// Feed range (mm/min).
    pub feed: (f64, f64),
    /// Depth of cut range (mm).
    pub doc: (f64, f64),
    /// The row's note.
    pub note: Localized,
}

const BIT_2F_DOWN: Localized =
    loc("1/4\" (or 6mm) 2-Flute Down-cut", "1/4\" (or 6mm) 雙刃下旋", "1/4\" (または6 mm) 2枚刃ダウンカット");
const BIT_1F_UP: Localized =
    loc("1/8\" (or 3mm) 1-Flute Up-cut", "1/8\" (or 3mm) 單刃上旋", "1/8\" (または3 mm) 1枚刃アップカット");

const REFERENCE: [ReferenceRow; 7] = [
    ReferenceRow {
        material: Material::Softwood,
        name: loc("Softwood / MDF", "軟木 / MDF", "針葉樹 / MDF"),
        bit: BIT_2F_DOWN,
        diameter: 6.35,
        flutes: 2,
        cutter: CutterType::Downcut,
        rpm: (20000.0, 24000.0),
        dial: (4, 5),
        feed: (1200.0, 1600.0),
        doc: (3.0, 4.0),
        note: loc(
            "Low resistance, fast chip evacuation. Feed too slow will scorch.",
            "阻力低、排屑快。走速過慢易燒焦。",
            "切削抵抗が低く、切りくずを排出しやすい材料です。送りが遅すぎると焦げることがあります。",
        ),
    },
    ReferenceRow {
        material: Material::Plywood,
        name: loc("Plywood", "膠合板", "合板"),
        bit: BIT_2F_DOWN,
        diameter: 6.35,
        flutes: 2,
        cutter: CutterType::Downcut,
        rpm: (18000.0, 22000.0),
        dial: (3, 4),
        feed: (1000.0, 1200.0),
        doc: (3.0, 3.0),
        note: loc(
            "Climb milling reduces tear-out.",
            "順銑可減少木層撕裂。",
            "下向き削り（クライムミリング）にすると、木層のささくれを抑えられます。",
        ),
    },
    ReferenceRow {
        material: Material::Hardwood,
        name: loc("Hardwood (Beech / Walnut)", "硬木 (櫸木 / 胡桃木)", "広葉樹 (ブナ / ウォールナット)"),
        bit: BIT_2F_DOWN,
        diameter: 6.35,
        flutes: 2,
        cutter: CutterType::Downcut,
        rpm: (16000.0, 20000.0),
        dial: (3, 4),
        feed: (800.0, 1000.0),
        doc: (1.5, 2.0),
        note: loc(
            "Shallow passes to spare the belts and the bit.",
            "保守下刀，避免皮帶過度拉伸與斷刀。",
            "ベルトや工具への負荷を抑えるため、浅く切り込みます。",
        ),
    },
    ReferenceRow {
        material: Material::ToolingBoard,
        name: loc("Tooling Board", "代木", "ケミカルウッド"),
        bit: BIT_2F_DOWN,
        diameter: 6.35,
        flutes: 2,
        cutter: CutterType::Downcut,
        rpm: (16000.0, 20000.0),
        dial: (3, 4),
        feed: (1200.0, 1500.0),
        doc: (3.0, 4.0),
        note: loc("No grain direction, smooth edges.", "無木紋方向，切口平滑。", "木目がなく、切断面が滑らかです。"),
    },
    ReferenceRow {
        material: Material::Acrylic,
        name: loc("Acrylic / POM", "壓克力 / POM", "アクリル / POM"),
        bit: BIT_1F_UP,
        diameter: 3.175,
        flutes: 1,
        cutter: CutterType::Upcut,
        rpm: (15000.0, 17000.0),
        dial: (3, 3),
        feed: (800.0, 1000.0),
        doc: (2.0, 3.0),
        note: loc(
            "Do not feed too slowly, or the plastic melts onto the bit.",
            "走速不宜過慢，以免熔化黏刀。",
            "送りが遅すぎると樹脂が溶けて工具に付着するため、適切な速度で加工してください。",
        ),
    },
    ReferenceRow {
        material: Material::DoubleColor,
        name: loc("Engraving Plastic / ABS", "雙色板 / ABS", "二層板 / ABS"),
        bit: BIT_1F_UP,
        diameter: 3.175,
        flutes: 1,
        cutter: CutterType::Upcut,
        rpm: (15000.0, 15000.0),
        dial: (3, 3),
        feed: (800.0, 1200.0),
        doc: (0.5, 1.0),
        note: loc(
            "Moderate speed and a steady feed prevent melting.",
            "轉速適中、走速不中斷，防止熔化黏刀。",
            "適度な回転数と一定の送り速度で、溶融を防ぎます。",
        ),
    },
    ReferenceRow {
        material: Material::Aluminum,
        name: loc(
            "Soft Metals (Aluminum / Brass / Copper)",
            "軟金屬 (鋁 / 黃銅 / 紅銅)",
            "軟質金属 (アルミ / 真鍮 / 銅)",
        ),
        bit: BIT_1F_UP,
        diameter: 3.175,
        flutes: 1,
        cutter: CutterType::Upcut,
        rpm: (12000.0, 15000.0),
        dial: (2, 3),
        feed: (800.0, 1200.0),
        doc: (0.1, 0.3),
        note: loc(
            "Shallow passes prevent breakage and lost steps. Keep at Dial 2 or above.",
            "淺下刀防斷刀與失步。轉速不低於刻度 2。",
            "浅く切り込んで工具の破損や脱調を防ぎます。ダイヤルは2以上にしてください。",
        ),
    },
];

/// The page's material reference table, in its order.
pub fn reference_table() -> &'static [ReferenceRow] {
    &REFERENCE
}

/// Laser table filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LaserProcess {
    /// Cutting rows.
    Cut,
    /// Engraving and marking rows.
    Engrave,
}

/// A row of the 10 W 450 nm laser table (`params.html:594-612`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct LaserRow {
    /// Material of the row.
    pub material: Localized,
    /// The page's finer process name ("Cutting", "Engraving", "Marking").
    pub process_name: Localized,
    /// Which filter tab the row is under.
    pub process: LaserProcess,
    /// Power as the page gives it, in percent.
    pub power_percent: u8,
    /// Speed in mm/min.
    pub speed: f64,
    /// Number of passes.
    pub passes: u8,
    /// Air assist setting.
    pub air: Localized,
}

impl LaserRow {
    /// The `S` value for this row's power (0–255).
    pub fn s_value(&self) -> f64 {
        percent_to_s(f64::from(self.power_percent))
    }
}

/// Laser power in percent to the GORDIX's `S` scale 0–255, rounded to a whole number.
pub fn percent_to_s(percent: f64) -> f64 {
    if !percent.is_finite() {
        return 0.0;
    }
    (percent.clamp(0.0, 100.0) * 255.0 / 100.0).round()
}

/// `S` (0–255) to percent.
pub fn s_to_percent(s: f64) -> f64 {
    if !s.is_finite() {
        return 0.0;
    }
    s.clamp(0.0, 255.0) * 100.0 / 255.0
}

const CUTTING: Localized = loc("Cutting", "精準切割", "切断");
const AIR_ON: Localized = loc("On", "開啟", "オン");
const AIR_LOW: Localized = loc("Off / Low", "關閉 / 低風量", "オフ / 弱");
const AIR_OFF: Localized = loc("Off", "關閉", "オフ");
const AIR_NONE: Localized = loc("—", "—", "—");

const fn row(
    material: Localized,
    process_name: Localized,
    process: LaserProcess,
    power_percent: u8,
    speed: f64,
    passes: u8,
    air: Localized,
) -> LaserRow {
    LaserRow { material, process_name, process, power_percent, speed, passes, air }
}

const LASER: [LaserRow; 18] = [
    row(loc("3mm MDF Board", "3mm MDF 密集板", "3 mm MDFボード"), CUTTING, LaserProcess::Cut, 95, 200.0, 3, AIR_ON),
    row(
        loc("MDF Board", "MDF 密集板", "MDFボード"),
        loc("Engraving", "表面雕刻", "彫刻"),
        LaserProcess::Engrave,
        30,
        1500.0,
        1,
        AIR_LOW,
    ),
    row(
        loc("3mm Basswood Plywood", "3mm 椴木膠合板", "3 mm バスウッド合板"),
        CUTTING,
        LaserProcess::Cut,
        90,
        350.0,
        2,
        AIR_ON,
    ),
    row(
        loc("5mm Basswood Plywood", "5mm 椴木膠合板", "5 mm バスウッド合板"),
        CUTTING,
        LaserProcess::Cut,
        95,
        150.0,
        3,
        AIR_ON,
    ),
    row(
        loc("Basswood Plywood", "椴木膠合板", "バスウッド合板"),
        loc("Engraving", "一般雕刻", "彫刻"),
        LaserProcess::Engrave,
        25,
        1500.0,
        1,
        AIR_LOW,
    ),
    row(
        loc("3mm Cherry Solid Wood", "3mm 櫻桃木實木", "3 mm チェリー無垢材"),
        CUTTING,
        LaserProcess::Cut,
        90,
        240.0,
        2,
        AIR_ON,
    ),
    row(
        loc("Cherry/Walnut Solid Wood", "櫻桃木/胡桃木實木", "チェリー / ウォールナット無垢材"),
        loc("Engraving", "高對比雕刻", "彫刻"),
        LaserProcess::Engrave,
        35,
        1200.0,
        1,
        AIR_OFF,
    ),
    row(
        loc("3mm Dark Acrylic", "3mm 壓克力(深色)", "3 mm 濃色アクリル"),
        CUTTING,
        LaserProcess::Cut,
        95,
        250.0,
        2,
        AIR_ON,
    ),
    row(
        loc("Dark Acrylic", "壓克力(深色)", "濃色アクリル"),
        loc("Engraving", "磨砂雕刻", "彫刻"),
        LaserProcess::Engrave,
        20,
        1600.0,
        1,
        AIR_OFF,
    ),
    row(
        loc("Cardboard Box", "瓦楞紙 / 快遞紙箱", "段ボール"),
        loc("Cutting", "輪廓切割", "切断"),
        LaserProcess::Cut,
        70,
        800.0,
        1,
        AIR_ON,
    ),
    row(
        loc("Black Cardstock (250g)", "黑卡紙 (250g)", "黒色カード紙 (250 g)"),
        loc("Cutting", "高速切割", "切断"),
        LaserProcess::Cut,
        80,
        1200.0,
        1,
        AIR_ON,
    ),
    row(
        loc("Vegetable Tanned Leather", "植鞣皮革", "植物タンニンなめし革"),
        loc("Cutting", "輪廓切割", "切断"),
        LaserProcess::Cut,
        80,
        600.0,
        1,
        AIR_ON,
    ),
    row(
        loc("Vegetable Tanned Leather", "植鞣皮革", "植物タンニンなめし革"),
        loc("Engraving", "表面雕刻", "彫刻"),
        LaserProcess::Engrave,
        25,
        1500.0,
        1,
        AIR_LOW,
    ),
    row(
        loc("Felt (2mm)", "不織布 / 毛氈 (2mm)", "フェルト (2 mm)"),
        loc("Cutting", "高速切割", "切断"),
        LaserProcess::Cut,
        75,
        700.0,
        1,
        AIR_ON,
    ),
    row(
        loc("Anodized Aluminum", "陽極氧化鋁表面", "アルマイト加工アルミ"),
        loc("Marking", "表面打標", "マーキング"),
        LaserProcess::Engrave,
        60,
        1800.0,
        1,
        AIR_NONE,
    ),
    row(
        loc("304 Stainless Steel (Bare)", "304 不鏽鋼 (無鍍膜/需慢速)", "304ステンレス鋼（無塗装）"),
        loc("Marking", "高能雕刻/打標", "マーキング"),
        LaserProcess::Engrave,
        95,
        600.0,
        1,
        AIR_NONE,
    ),
    row(
        loc("Slate / Dark Stone", "岩板 / 深色石材", "スレート / 暗色石材"),
        loc("Engraving", "高對比雕刻", "彫刻"),
        LaserProcess::Engrave,
        80,
        1400.0,
        1,
        AIR_NONE,
    ),
    row(
        loc("Glass (Pre-treated Black)", "平板玻璃 (需事先塗黑或貼貼紙)", "ガラス（事前に黒く塗装）"),
        loc("Engraving", "磨砂打標", "彫刻"),
        LaserProcess::Engrave,
        90,
        1000.0,
        1,
        AIR_NONE,
    ),
];

/// All laser rows in the page's order.
pub fn laser_table() -> &'static [LaserRow] {
    &LASER
}

/// Laser rows for one filter tab, in the page's order.
pub fn laser_rows(process: LaserProcess) -> impl Iterator<Item = &'static LaserRow> {
    LASER.iter().filter(move |r| r.process == process)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn out(m: Material, d: f64, z: u8, c: CutterType) -> (u8, String, String, String, bool) {
        let a = recommend(&RouterInput { material: m, diameter: d, flutes: z, cutter: c }).unwrap();
        (a.dial, a.rpm_text(), a.feed_text(), a.doc_text(), a.feed_capped)
    }

    #[test]
    fn page_defaults_per_material() {
        let want = [
            (Material::Softwood, 4, "22,000 RPM", "F1200 ~ F1600", "3.0 ~ 4.0 mm"),
            (Material::Plywood, 4, "20,000 RPM", "F1000 ~ F1200", "3.0 mm"),
            (Material::Hardwood, 3, "18,000 RPM", "F800 ~ F1000", "1.5 ~ 2.0 mm"),
            (Material::ToolingBoard, 3, "18,000 RPM", "F1200 ~ F1500", "3.0 ~ 4.0 mm"),
            (Material::Acrylic, 3, "16,000 RPM", "F800 ~ F1100", "2.0 ~ 3.0 mm"),
            (Material::DoubleColor, 3, "15,000 RPM", "F800 ~ F1300", "0.5 ~ 1.0 mm"),
            (Material::Aluminum, 2, "13,500 RPM", "F800 ~ F1300", "0.1 ~ 0.3 mm"),
        ];
        for (m, dial, rpm, feed, doc) in want {
            let i = RouterInput::for_material(m);
            let r = out(m, i.diameter, i.flutes, i.cutter);
            assert_eq!(r, (dial, rpm.into(), feed.into(), doc.into(), false), "{m:?}");
        }
    }

    #[test]
    fn flutes_cutters_and_extremes() {
        use CutterType::*;
        use Material::*;
        assert_eq!(out(Softwood, 6.35, 1, Downcut).2, "F1000 ~ F1300");
        assert_eq!(out(Softwood, 6.35, 3, Downcut).2, "F1400 ~ F1900");
        let r = out(Softwood, 6.35, 4, Downcut);
        assert_eq!((r.2.as_str(), r.4), ("F1700 ~ F2000", true));
        assert_eq!(out(Softwood, 6.35, 2, Straight).2, "F1100 ~ F1400");
        assert_eq!(out(Softwood, 6.35, 2, Straight).3, "2.7 ~ 3.6 mm");
        assert_eq!(out(Softwood, 6.35, 2, Upcut).2, "F1300 ~ F1700");
        assert_eq!(out(Softwood, 3.175, 2, Downcut).2, "F800 ~ F1100");
        assert_eq!(out(Softwood, 3.175, 2, Downcut).3, "1.5 ~ 2.0 mm");
        assert_eq!(out(Hardwood, 1.0, 1, Straight).2, "F200 ~ F250");
        assert_eq!(out(Hardwood, 1.0, 1, Straight).3, "0.2 ~ 0.3 mm");
        assert_eq!(out(DoubleColor, 1.0, 1, Upcut).3, "0.2 ~ 0.3 mm");
        assert_eq!(out(Aluminum, 1.0, 1, Upcut).3, "0.1 mm");
        assert_eq!(out(Aluminum, 7.0, 1, Upcut).3, "0.2 ~ 0.3 mm");
        assert_eq!(out(Acrylic, 7.0, 4, Upcut).2, "F1800 ~ F2000");
        // Fixed: the page showed "4.4 ~ 4.0 mm".
        assert_eq!(out(Acrylic, 7.0, 1, Upcut).3, "4.0 mm");
    }

    #[test]
    fn errors_and_clamps() {
        let bad = |d, z| recommend(&RouterInput { diameter: d, flutes: z, ..Default::default() });
        assert!(matches!(bad(f64::NAN, 2), Err(ParamsError::InvalidDiameter(_))));
        assert!(matches!(bad(6.35, 0), Err(ParamsError::InvalidFlutes(0))));
        assert!(matches!(bad(6.35, 5), Err(ParamsError::InvalidFlutes(5))));
        let a = bad(12.0, 2).unwrap();
        assert_eq!(a.diameter, 7.0);
        assert_eq!(a.diagnostics.with_code("params.diameter_clamped").count(), 1);
    }

    #[test]
    fn dial_and_laser() {
        for d in 1..=6 {
            assert_eq!(makita_dial(makita_rpm(d).unwrap()), d);
        }
        assert_eq!(makita_rpm(0), None);
        assert_eq!(makita_rpm(7), None);
        assert_eq!(percent_to_s(95.0), 242.0);
        assert_eq!(percent_to_s(100.0), 255.0);
        assert_eq!(percent_to_s(150.0), 255.0);
        assert!((s_to_percent(255.0) - 100.0).abs() < 1e-12);
        assert_eq!(laser_rows(LaserProcess::Cut).count(), 9);
        assert_eq!(laser_rows(LaserProcess::Engrave).count(), 9);
        let first = laser_rows(LaserProcess::Cut).next().unwrap();
        assert_eq!(
            (first.material.en, first.power_percent, first.speed, first.passes, first.air.en),
            ("3mm MDF Board", 95, 200.0, 3, "On")
        );
        assert!(laser_table().iter().all(|r| r.speed <= MAX_FEED && r.passes >= 1));
        // Wood reference rows equal the calculator at the row's bit.
        for r in reference_table().iter().take(4) {
            let a = recommend(&RouterInput {
                material: r.material,
                diameter: r.diameter,
                flutes: r.flutes,
                cutter: r.cutter,
            })
            .unwrap();
            assert_eq!((a.feed_min, a.feed_max), r.feed);
            assert_eq!((a.doc_min, a.doc_max), r.doc);
        }
    }
}
