//! `beltcam cut`: router and laser cutting of the outlines in a DXF, SVG or bitmap
//! (GORDIX Studio's Cut Converter).

use std::collections::BTreeMap;
use std::path::PathBuf;

use beltcam_core::machine::MachineLimits;
use beltcam_core::{Diagnostic, Diagnostics};
use beltcam_cut::{CutError, CutJob, CutSettings, Operation, Part, PartJob, PartKind, build_parts};
use clap::{Args, ValueEnum};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::common::{
    self, CliResult, Ctx, ImportArgs, Job, OutputArgs, PlacementArgs, Report, Source, TableArgs, file_name,
    load_drawing, read_bytes, stem,
};

/// What to do with a part. `auto` cuts outer outlines outside and holes inside, and leaves
/// open paths alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum OpChoice {
    #[default]
    Auto,
    Laser,
    Outside,
    Inside,
    Pocket,
    None,
}

impl OpChoice {
    fn resolve(self, part: &Part) -> Operation {
        match self {
            OpChoice::Auto => part.suggested_operation(),
            OpChoice::Laser => Operation::Laser,
            OpChoice::Outside => Operation::Outside,
            OpChoice::Inside => Operation::Inside,
            OpChoice::Pocket => Operation::Pocket,
            OpChoice::None => Operation::None,
        }
    }
}

/// Everything `cut` can be told; the format of `--settings` and `--print-settings`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CutConfig {
    #[serde(flatten)]
    pub source: Source,
    /// Operation for parts not named in `part_operations` or `layer_operations`.
    pub operation: OpChoice,
    /// Operation per layer name.
    pub layer_operations: BTreeMap<String, OpChoice>,
    /// Operation per part number (1-based, as `--list-parts` shows).
    pub part_operations: BTreeMap<usize, OpChoice>,
    /// Tool, depth, feeds and tabs for every part without its own entry in `job.parts`.
    pub settings: CutSettings,
    /// The crate's job. If `job.parts` is given, entry i is the starting point for part i + 1.
    pub job: CutJob,
}

#[derive(Args)]
pub struct CutArgs {
    /// DXF, SVG or bitmap (PNG, JPEG, WebP, BMP, GIF).
    pub input: PathBuf,
    /// Operation for every part (default auto: outer outlines outside, holes inside).
    #[arg(long, value_enum, help_heading = "Operations")]
    pub op: Option<OpChoice>,
    /// Operation for one layer, e.g. --layer-op Engrave=laser (repeatable).
    #[arg(long, value_name = "LAYER=OP", value_parser = parse_assign::<String>, help_heading = "Operations")]
    pub layer_op: Vec<(String, OpChoice)>,
    /// Operation for one part number, e.g. --part 3=pocket (repeatable; see --list-parts).
    #[arg(long, value_name = "N=OP", value_parser = parse_assign::<usize>, help_heading = "Operations")]
    pub part: Vec<(usize, OpChoice)>,
    /// Print the part list (number, kind, layer, size, nesting) and exit.
    #[arg(long, help_heading = "Operations")]
    pub list_parts: bool,

    /// Router bit diameter (mm). Default 6.35.
    #[arg(long, visible_alias = "tool", value_name = "MM", help_heading = "Tool")]
    pub tool_diameter: Option<f64>,
    /// Total cutting depth (mm). Default 3.
    #[arg(long, value_name = "MM", help_heading = "Tool")]
    pub depth: Option<f64>,
    /// Depth of each pass (mm). Default 1.
    #[arg(long, visible_alias = "step", value_name = "MM", help_heading = "Tool")]
    pub step_down: Option<f64>,
    /// Cutting feed, also the laser speed (mm/min). Default 1000.
    #[arg(long, value_name = "MM/MIN", help_heading = "Tool")]
    pub feed: Option<f64>,
    /// Plunge feed (mm/min). Default 300.
    #[arg(long, visible_alias = "plunge", value_name = "MM/MIN", help_heading = "Tool")]
    pub plunge_feed: Option<f64>,
    /// Pocket overlap as a fraction of the bit diameter (0.1-0.9). Default 0.5.
    #[arg(long, value_name = "FRACTION", help_heading = "Tool")]
    pub overlap: Option<f64>,
    /// Leave holding tabs on router cuts.
    #[arg(long, help_heading = "Tool")]
    pub tabs: bool,
    /// Tab length (3-8 mm). Default 5.
    #[arg(long, value_name = "MM", help_heading = "Tool")]
    pub tab_width: Option<f64>,
    /// Tab height above the cut bottom (2-6 mm). Default 3.
    #[arg(long, value_name = "MM", help_heading = "Tool")]
    pub tab_height: Option<f64>,
    /// Laser power S for laser cuts (0 to --laser-max-s). Default 255.
    #[arg(long, value_name = "S", help_heading = "Tool")]
    pub power: Option<f64>,
    /// Smallest distance between toolpath points (mm, at least 0.1). Default 0.1.
    #[arg(long, value_name = "MM", help_heading = "Tool")]
    pub resolution: Option<f64>,

    /// Height for rapid moves above the material (mm). Default 2.
    #[arg(long, value_name = "MM", help_heading = "Job")]
    pub safe_z: Option<f64>,
    /// Highest laser power allowed (0-255). Default 255.
    #[arg(long, value_name = "S", help_heading = "Job")]
    pub laser_max_s: Option<f64>,
    /// Stay at depth between pocket paths over already-cleared material.
    #[arg(long, help_heading = "Job")]
    pub stay_down_links: bool,

    #[command(flatten)]
    pub import: ImportArgs,
    #[command(flatten)]
    pub placement: PlacementArgs,
    #[command(flatten)]
    pub table: TableArgs,
    #[command(flatten)]
    pub out: OutputArgs,
}

/// Parses `KEY=OP`.
fn parse_assign<K: std::str::FromStr>(s: &str) -> Result<(K, OpChoice), String> {
    let (k, v) = s.rsplit_once('=').ok_or_else(|| format!("expected KEY=OP, got {s:?}"))?;
    let key = k.parse::<K>().map_err(|_| format!("bad key {k:?} in {s:?}"))?;
    let op = OpChoice::from_str(v, true)
        .map_err(|_| format!("unknown operation {v:?} (use auto, laser, outside, inside, pocket or none)"))?;
    Ok((key, op))
}

impl CutArgs {
    fn apply_settings(&self, s: &mut CutSettings) {
        let set = |dst: &mut f64, v: Option<f64>| {
            if let Some(v) = v {
                *dst = v;
            }
        };
        set(&mut s.tool_diameter, self.tool_diameter);
        set(&mut s.depth, self.depth);
        set(&mut s.step_down, self.step_down);
        set(&mut s.feed, self.feed);
        set(&mut s.plunge_feed, self.plunge_feed);
        set(&mut s.overlap, self.overlap);
        set(&mut s.tab_width, self.tab_width);
        set(&mut s.tab_height, self.tab_height);
        set(&mut s.laser_power, self.power);
        set(&mut s.resolution, self.resolution);
        if self.tabs {
            s.use_tabs = true;
        }
    }

    fn config(&self) -> Result<CutConfig, String> {
        let mut c: CutConfig = common::load_settings(self.out.settings.as_deref(), Some("job"))?;
        c.source.apply(&self.import, &self.placement);
        if let Some(op) = self.op {
            c.operation = op;
        }
        c.layer_operations.extend(self.layer_op.iter().cloned());
        c.part_operations.extend(self.part.iter().copied());
        self.apply_settings(&mut c.settings);
        for p in &mut c.job.parts {
            self.apply_settings(&mut p.settings);
        }
        if let Some(v) = self.safe_z {
            c.job.safe_z = v;
        }
        if let Some(v) = self.laser_max_s {
            c.job.laser_s_max = v;
        }
        if self.stay_down_links {
            c.job.stay_down_links = true;
        }
        c.source.validate()?;
        Ok(c)
    }
}

/// The job for the parts: per part, its operation from the part, layer or global choice, and
/// its settings. Pocket parts chosen together are pocketed together (islands are kept).
fn part_jobs(c: &CutConfig, parts: &[Part]) -> Vec<PartJob> {
    let layers: Vec<&String> = c.layer_operations.keys().collect();
    parts
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let explicit = c.job.parts.get(i);
            let mut pj = explicit.cloned().unwrap_or_else(|| PartJob::with(Operation::None, c.settings.clone()));
            if let Some(op) = c.part_operations.get(&p.id) {
                pj.operation = op.resolve(p);
                pj.pocket_group = 1_000_000 + p.id as u32;
            } else if let Some(op) = c.layer_operations.get(&p.layer) {
                pj.operation = op.resolve(p);
                pj.pocket_group = 1 + layers.iter().position(|l| **l == p.layer).unwrap_or(0) as u32;
            } else if explicit.is_none() {
                pj.operation = c.operation.resolve(p);
            }
            pj
        })
        .collect()
}

/// The operation as `--op` names it.
fn op_name(op: Operation) -> &'static str {
    match op {
        Operation::None => "none",
        Operation::Laser => "laser",
        Operation::Outside => "outside",
        Operation::Inside => "inside",
        Operation::Pocket => "pocket",
    }
}

fn kind_name(k: PartKind) -> &'static str {
    match k {
        PartKind::Outer => "outer",
        PartKind::Hole => "hole",
        PartKind::Open => "open",
    }
}

fn cut_error(e: &CutError) -> Diagnostic {
    let code = match e {
        CutError::NothingToCut => "cut.nothing_to_cut",
        CutError::JobLength { .. } => "cut.job_length",
        CutError::InvalidSetting { .. } => "cut.invalid_setting",
        CutError::TooManyPasses { .. } => "cut.too_many_passes",
        CutError::InvalidJob { .. } => "cut.invalid_job",
        CutError::BadGeometry { .. } => "cut.bad_geometry",
        CutError::TooLarge { .. } => "cut.too_large",
        CutError::Writer(_) => "cut.writer",
    };
    Diagnostic::error(code, e.to_string())
}

pub fn run(ctx: &Ctx, args: &CutArgs) -> CliResult {
    let c = args.config()?;
    if args.out.print_settings {
        return common::print_settings(&c);
    }
    let name = file_name(&args.input);
    let bytes = read_bytes(&args.input)?;
    let loaded = match load_drawing(&c.source, &name, &bytes) {
        Ok(l) => l,
        Err(e) => {
            let mut r = Report::new("cut", Some(&args.input));
            r.diagnostics.push(common::import_error(&e));
            return Ok(r.emit(ctx, false));
        }
    };
    let parts = build_parts(&loaded.drawing);
    let mut job = c.job.clone();
    job.parts = part_jobs(&c, &parts);
    let part_list: Vec<_> = parts
        .iter()
        .zip(&job.parts)
        .map(|(p, pj)| {
            json!({
                "id": p.id, "kind": kind_name(p.kind), "layer": p.layer,
                "width_mm": p.bounds.width(), "height_mm": p.bounds.height(),
                "nesting_depth": p.nesting_depth, "operation": op_name(pj.operation),
            })
        })
        .collect();
    let part_lines: Vec<String> = parts
        .iter()
        .zip(&job.parts)
        .map(|(p, pj)| {
            format!(
                "part {:>3}  {:<5}  {:>8.2} x {:<8.2} mm  depth {}  layer {:?}  -> {}",
                p.id,
                kind_name(p.kind),
                p.bounds.width(),
                p.bounds.height(),
                p.nesting_depth,
                p.layer,
                op_name(pj.operation)
            )
        })
        .collect();
    if args.list_parts {
        let mut r = Report::new("cut", Some(&args.input));
        r.import = Some(loaded.info);
        r.details = json!({ "parts": part_list });
        r.notes = part_lines;
        r.diagnostics = loaded.drawing.diagnostics;
        return Ok(r.emit(ctx, false));
    }
    let tool_diameter = parts
        .iter()
        .zip(&job.parts)
        .filter(|(_, pj)| pj.operation.is_milling())
        .map(|(_, pj)| pj.settings.tool_diameter)
        .filter(|d| d.is_finite())
        .fold(0.0, f64::max);
    let result = beltcam_cut::generate(&parts, &job).map_err(|e| cut_error(&e));
    let used = job.parts.iter().filter(|p| p.operation != Operation::None).count();
    let notes = vec![format!("parts: {} ({used} cut)", parts.len())];
    let limits = MachineLimits {
        laser_s_max: if job.laser_s_max.is_finite() { job.laser_s_max } else { 255.0 },
        ..MachineLimits::default()
    };
    let pre: Diagnostics = loaded.drawing.diagnostics.clone();
    common::finish(
        ctx,
        &args.table,
        &args.out,
        Job {
            command: "cut",
            input: &args.input,
            import: Some(loaded.info),
            pre,
            result,
            tool_diameter,
            limits,
            default_name: format!("{}.gcode", stem(&name)),
            extra_files: Vec::new(),
            details: json!({ "parts": part_list }),
            notes,
        },
    )
}
