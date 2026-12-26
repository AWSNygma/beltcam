//! `beltcam table`: check and write `table.cfg`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use beltcam_core::Diagnostics;
use beltcam_core::machine::{TABLE_COUNT, TableConfig};
use clap::Subcommand;

use crate::common::{CliResult, Ctx, read_text, write_or_print};

#[derive(Subcommand)]
pub enum TableAction {
    /// Check a table.cfg and print each table's working area.
    Check {
        /// Path to table.cfg
        file: PathBuf,
    },
    /// Write GORDIX Studio's default table.cfg.
    Defaults {
        /// Where to write it (prints to stdout when omitted).
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
}

pub fn run(ctx: &Ctx, action: &TableAction) -> CliResult {
    match action {
        TableAction::Check { file } => check(ctx, file),
        TableAction::Defaults { output } => {
            let text = TableConfig::default().to_cfg();
            write_or_print(output.as_deref(), text.as_bytes())?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn check(ctx: &Ctx, file: &Path) -> CliResult {
    let text = read_text(file)?;
    let (cfg, mut diags) = TableConfig::parse(&text);
    for (i, t) in cfg.tables.iter().enumerate() {
        for mut d in t.validate() {
            d.message = format!("TABLE{}: {}", i + 1, d.message);
            diags.push(d);
        }
    }
    if !ctx.json {
        for i in 1..=TABLE_COUNT {
            let Some(t) = cfg.table(i) else { continue };
            let a = t.work_area();
            println!(
                "TABLE{i}: N {} S {} W {} E {} D {}  scale X {:.4} Y {:.4}  working area {:.0} x {:.0} mm (X ±{:.0}, Y ±{:.0})",
                t.n,
                t.s,
                t.w,
                t.e,
                t.d,
                t.scale_x,
                t.scale_y,
                a.width(),
                a.height(),
                a.max.x,
                a.max.y
            );
        }
    }
    Ok(report(&diags, ctx.json))
}

/// Prints diagnostics (a JSON array with `--json`) and returns exit code 1 if any is an error.
fn report(diags: &Diagnostics, json: bool) -> ExitCode {
    if json {
        println!("{}", serde_json::to_string_pretty(diags).unwrap_or_else(|_| "[]".into()));
    } else {
        for d in diags.iter() {
            eprintln!("{d}");
        }
    }
    if diags.has_errors() { ExitCode::from(1) } else { ExitCode::SUCCESS }
}
