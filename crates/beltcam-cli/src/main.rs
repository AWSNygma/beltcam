//! `beltcam` command-line tool.
//!
//! Exit codes: 0 = OK, 1 = the input has errors (diagnostics printed), 2 = bad arguments or
//! unreadable files.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use beltcam_core::Diagnostics;
use beltcam_core::machine::{TABLE_COUNT, TableConfig};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "beltcam", version, about = "G-code for the Cubiio GORDIX (unofficial)")]
struct Cli {
    #[command(subcommand)]
    command: Command,
    /// Print diagnostics as JSON instead of text.
    #[arg(long, global = true)]
    json: bool,
}

#[derive(Subcommand)]
enum Command {
    /// Work with table.cfg (the machine's anchor-post measurements).
    Table {
        #[command(subcommand)]
        action: TableAction,
    },
}

#[derive(Subcommand)]
enum TableAction {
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

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(&cli) {
        Ok(code) => code,
        Err(msg) => {
            eprintln!("beltcam: {msg}");
            ExitCode::from(2)
        }
    }
}

fn run(cli: &Cli) -> Result<ExitCode, String> {
    match &cli.command {
        Command::Table { action: TableAction::Check { file } } => {
            let text = read_text(file)?;
            let (cfg, mut diags) = TableConfig::parse(&text);
            for (i, t) in cfg.tables.iter().enumerate() {
                for mut d in t.validate() {
                    d.message = format!("TABLE{}: {}", i + 1, d.message);
                    diags.push(d);
                }
            }
            if !cli.json {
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
            Ok(report(&diags, cli.json))
        }
        Command::Table { action: TableAction::Defaults { output } } => {
            let text = TableConfig::default().to_cfg();
            write_or_print(output.as_deref(), text.as_bytes())?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn read_text(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn write_or_print(path: Option<&Path>, bytes: &[u8]) -> Result<(), String> {
    match path {
        Some(p) => std::fs::write(p, bytes).map_err(|e| format!("cannot write {}: {e}", p.display())),
        None => {
            use std::io::Write;
            std::io::stdout().write_all(bytes).map_err(|e| e.to_string())
        }
    }
}

/// Prints diagnostics and returns exit code 1 if any is an error.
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
