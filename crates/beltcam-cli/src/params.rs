//! `beltcam params`: the Parameters Guide's router calculator and its reference and laser
//! tables.

use std::process::ExitCode;

use beltcam_gcode::params::{
    self, CutterType, LaserProcess, Material, RouterInput, laser_rows, laser_table, recommend, reference_table,
};
use clap::{Args, Subcommand, ValueEnum};
use serde_json::json;

use crate::common::{CliResult, Ctx};

#[derive(Subcommand)]
pub enum ParamsAction {
    /// Feeds and speeds for a material and bit (the page's calculator).
    Router(RouterArgs),
    /// The page's material reference table.
    Reference(LangArgs),
    /// The 10 W laser parameter table.
    Laser(LaserArgs),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Lang {
    En,
    Zh,
    Ja,
}

impl Lang {
    fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Zh => "zh",
            Lang::Ja => "ja",
        }
    }
}

#[derive(Args)]
pub struct LangArgs {
    /// Language of the text: en, zh (Traditional Chinese) or ja.
    #[arg(long, value_enum, default_value = "en")]
    pub lang: Lang,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum MaterialArg {
    Softwood,
    Plywood,
    Hardwood,
    Toolingboard,
    Acrylic,
    Doublecolor,
    Aluminum,
}

impl From<MaterialArg> for Material {
    fn from(m: MaterialArg) -> Material {
        match m {
            MaterialArg::Softwood => Material::Softwood,
            MaterialArg::Plywood => Material::Plywood,
            MaterialArg::Hardwood => Material::Hardwood,
            MaterialArg::Toolingboard => Material::ToolingBoard,
            MaterialArg::Acrylic => Material::Acrylic,
            MaterialArg::Doublecolor => Material::DoubleColor,
            MaterialArg::Aluminum => Material::Aluminum,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum CutterArg {
    Upcut,
    Downcut,
    Straight,
}

#[derive(Args)]
pub struct RouterArgs {
    /// Material to cut.
    #[arg(long, value_enum, default_value = "softwood")]
    pub material: MaterialArg,
    /// Bit diameter (mm). Default: the material's usual bit (6.35 for wood, 3.175 otherwise).
    #[arg(long, value_name = "MM")]
    pub bit: Option<f64>,
    /// Number of flutes (1-4). Default: the material's usual bit.
    #[arg(long, value_name = "N")]
    pub flutes: Option<u8>,
    /// Cutter type. Default: the material's usual bit.
    #[arg(long, value_enum)]
    pub cutter: Option<CutterArg>,
    #[command(flatten)]
    pub lang: LangArgs,
}

#[derive(Args)]
pub struct LaserArgs {
    /// Only the cutting rows.
    #[arg(long, conflicts_with = "engrave")]
    pub cut: bool,
    /// Only the engraving and marking rows.
    #[arg(long)]
    pub engrave: bool,
    #[command(flatten)]
    pub lang: LangArgs,
}

pub fn run(ctx: &Ctx, action: &ParamsAction) -> CliResult {
    match action {
        ParamsAction::Router(a) => router(ctx, a),
        ParamsAction::Reference(a) => reference(ctx, a.lang.code()),
        ParamsAction::Laser(a) => laser(ctx, a),
    }
}

fn print_json(v: &serde_json::Value) -> CliResult {
    println!("{}", serde_json::to_string_pretty(v).map_err(|e| e.to_string())?);
    Ok(ExitCode::SUCCESS)
}

fn router(ctx: &Ctx, a: &RouterArgs) -> CliResult {
    let material: Material = a.material.into();
    let mut input = RouterInput::for_material(material);
    if let Some(d) = a.bit {
        input.diameter = d;
    }
    if let Some(f) = a.flutes {
        input.flutes = f;
    }
    if let Some(c) = a.cutter {
        input.cutter = match c {
            CutterArg::Upcut => CutterType::Upcut,
            CutterArg::Downcut => CutterType::Downcut,
            CutterArg::Straight => CutterType::Straight,
        };
    }
    let advice = recommend(&input).map_err(|e| e.to_string())?;
    if ctx.json {
        return print_json(&json!({ "input": input, "advice": advice }));
    }
    let lang = a.lang.lang.code();
    println!("material: {}", material.name().get(lang));
    println!(
        "bit: {}, {} {}, {}",
        advice.diameter_text(),
        input.flutes,
        if input.flutes == 1 { "flute" } else { "flutes" },
        input.cutter.name().get(lang)
    );
    println!("Makita dial: {} ({})", advice.dial, advice.rpm_text());
    println!("feed: {}", advice.feed_text());
    println!("depth per pass: {}", advice.doc_text());
    println!("tip: {}", advice.tip.get(lang));
    for d in advice.diagnostics.iter() {
        eprintln!("{d}");
    }
    Ok(ExitCode::SUCCESS)
}

fn range(a: f64, b: f64) -> String {
    if a == b { format!("{a}") } else { format!("{a}-{b}") }
}

fn reference(ctx: &Ctx, lang: &str) -> CliResult {
    let rows = reference_table();
    if ctx.json {
        return print_json(&json!(rows));
    }
    for r in rows {
        println!(
            "{} | {} | {} RPM (dial {}) | F{} | DOC {} mm | {}",
            r.name.get(lang),
            r.bit.get(lang),
            range(r.rpm.0, r.rpm.1),
            range(f64::from(r.dial.0), f64::from(r.dial.1)),
            range(r.feed.0, r.feed.1),
            range(r.doc.0, r.doc.1),
            r.note.get(lang)
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn laser(ctx: &Ctx, a: &LaserArgs) -> CliResult {
    let rows: Vec<&params::LaserRow> = if a.cut {
        laser_rows(LaserProcess::Cut).collect()
    } else if a.engrave {
        laser_rows(LaserProcess::Engrave).collect()
    } else {
        laser_table().iter().collect()
    };
    if ctx.json {
        let v: Vec<_> = rows.iter().map(|r| json!({ "row": r, "s": r.s_value() })).collect();
        return print_json(&json!(v));
    }
    let lang = a.lang.lang.code();
    for r in rows {
        println!(
            "{} | {} | {}% (S{}) | {} mm/min | {} {} | air {}",
            r.material.get(lang),
            r.process_name.get(lang),
            r.power_percent,
            r.s_value(),
            r.speed,
            r.passes,
            if r.passes == 1 { "pass" } else { "passes" },
            r.air.get(lang)
        );
    }
    Ok(ExitCode::SUCCESS)
}
