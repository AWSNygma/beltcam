//! `beltcam` command-line tool.
//!
//! Exit codes: 0 = OK, 1 = the input or the result has errors (diagnostics printed; no file
//! is written unless `--force`), 2 = bad arguments, unreadable files or an unusable settings
//! file.

mod adjust;
mod check;
mod common;
mod cut;
mod draw;
mod params;
mod table;
mod vcarve;

use std::process::ExitCode;

use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};

#[derive(Parser)]
#[command(name = "beltcam", version, about = "G-code for the Cubiio GORDIX (unofficial)")]
struct Cli {
    #[command(subcommand)]
    command: Command,
    /// Print the result (summary and diagnostics) as JSON.
    #[arg(long, global = true)]
    json: bool,
}

#[derive(Subcommand)]
enum Command {
    /// Check a G-code file: size, depth, time and problems.
    Check(check::CheckArgs),
    /// Router and laser cutting of DXF, SVG or bitmap outlines (Cut Converter).
    Cut(Box<cut::CutArgs>),
    /// Pen and laser drawing of a bitmap, SVG or DXF (Draw Converter).
    Draw(Box<draw::DrawArgs>),
    /// V-carve outlines, or carve a grayscale relief of a bitmap (V-Carve & Relief).
    Vcarve(Box<vcarve::VCarveArgs>),
    /// Scale, move, rotate, re-layer, re-feed and add tabs to G-code (G-code Adjuster).
    Adjust(Box<adjust::AdjustArgs>),
    /// Router feeds and speeds, and the laser parameter table (Parameters Guide).
    Params {
        #[command(subcommand)]
        action: params::ParamsAction,
    },
    /// Work with table.cfg (the machine's anchor-post measurements).
    Table {
        #[command(subcommand)]
        action: table::TableAction,
    },
}

/// Lets values like `--rotate -90` or `--offset-x -10` parse as numbers instead of flags, on
/// every subcommand at every level.
fn allow_negative_numbers(cmd: clap::Command) -> clap::Command {
    cmd.allow_negative_numbers(true).mut_subcommands(allow_negative_numbers)
}

fn main() -> ExitCode {
    let cli = match Cli::from_arg_matches(&allow_negative_numbers(Cli::command()).get_matches()) {
        Ok(cli) => cli,
        Err(e) => e.exit(),
    };
    let ctx = common::Ctx { json: cli.json };
    let result = match &cli.command {
        Command::Check(a) => check::run(&ctx, a),
        Command::Cut(a) => cut::run(&ctx, a),
        Command::Draw(a) => draw::run(&ctx, a),
        Command::Vcarve(a) => vcarve::run(&ctx, a),
        Command::Adjust(a) => adjust::run(&ctx, a),
        Command::Params { action } => params::run(&ctx, action),
        Command::Table { action } => table::run(&ctx, action),
    };
    match result {
        Ok(code) => code,
        Err(msg) => {
            eprintln!("beltcam: {msg}");
            ExitCode::from(2)
        }
    }
}
