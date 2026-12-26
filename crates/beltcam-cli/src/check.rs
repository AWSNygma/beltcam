//! `beltcam check`: parse, lint and estimate a G-code file.

use std::path::PathBuf;

use beltcam_core::machine::MachineLimits;
use beltcam_gcode::{LintContext, analyze};
use clap::Args;
use serde_json::json;

use crate::common::{CliResult, Ctx, Report, Summary, TableArgs, read_text};

#[derive(Args)]
pub struct CheckArgs {
    /// G-code file to check.
    pub file: PathBuf,
    /// Router bit diameter in mm; cuts must keep the whole bit inside the working area. Use 0
    /// for laser and pen files.
    #[arg(long, value_name = "MM", default_value_t = 6.35)]
    pub tool_diameter: f64,
    #[command(flatten)]
    pub table: TableArgs,
}

pub fn run(ctx: &Ctx, args: &CheckArgs) -> CliResult {
    if !(args.tool_diameter.is_finite() && args.tool_diameter >= 0.0) {
        return Err(format!("--tool-diameter {} must be 0 or more", args.tool_diameter));
    }
    let text = read_text(&args.file)?;
    let (table, table_diags) = args.table.load()?;
    let lint = LintContext {
        table: Some(table),
        tool_diameter: args.tool_diameter,
        material_thickness: args.table.material_thickness,
        limits: MachineLimits::default(),
    };
    let analysis = analyze(&text, &lint, &table_diags);
    let mut report = Report::new("check", Some(&args.file));
    report.summary = Some(Summary::new(&analysis, args.table.table, &table));
    let units: Vec<&str> = analysis.parsed.units_seen.iter().map(|u| u.symbol()).collect();
    let codes: Vec<&String> = analysis.parsed.codes_seen.keys().collect();
    if !units.is_empty() {
        report.notes.push(format!("units: {}", units.join(", ")));
    }
    if !codes.is_empty() {
        report.notes.push(format!("codes: {}", codes.iter().map(|c| c.as_str()).collect::<Vec<_>>().join(" ")));
    }
    report.details = json!({
        "units_seen": units,
        "codes_seen": analysis.parsed.codes_seen,
        "program_end": analysis.parsed.program_end,
        "tool_on_at_end": analysis.parsed.tool_on_at_end,
        "estimate": analysis.estimate,
    });
    report.diagnostics = analysis.diagnostics;
    Ok(report.emit(ctx, false))
}
