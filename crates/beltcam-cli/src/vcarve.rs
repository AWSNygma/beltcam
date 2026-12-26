//! `beltcam vcarve`: V-carve, line V-carve and grayscale relief (GORDIX Studio's V-Carve &
//! Relief tool).

use std::path::PathBuf;

use beltcam_core::machine::MachineLimits;
use beltcam_core::{Diagnostics, Path};
use beltcam_import::FileFormat;
use beltcam_vcarve::{CarveRegion, ReliefJob, ReliefMode, Tool, ToolKind, VCarveJob, VCarveMode};
use clap::{Args, ValueEnum};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::common::{
    self, CliResult, Ctx, ImportArgs, Job, OutputArgs, PlacementArgs, Report, Source, TableArgs, file_name, format_of,
    load_drawing, read_bytes, stem,
};

/// Everything `vcarve` can be told; the format of `--settings` and `--print-settings`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VCarveConfig {
    /// Import and placement of the outlines (V-carve). The width also sizes a relief.
    #[serde(flatten)]
    pub source: Source,
    /// Make a grayscale relief of a bitmap instead of a V-carve.
    pub use_relief: bool,
    /// The crate's V-carve job.
    pub vcarve: VCarveJob,
    /// The crate's relief job.
    pub relief: ReliefJob,
}

/// V-carve mode as GORDIX Studio names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum ModeArg {
    /// Carve the cavities (even nesting levels) along the medial axis.
    Normal,
    /// Carve the shapes themselves (odd levels).
    Inverted,
    /// Engrave every path at the fixed depth.
    Line,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum ToolArg {
    Vbit,
    Ball,
    Flat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum ReliefModeArg {
    /// Black is cut deepest.
    Intaglio,
    /// White is cut deepest.
    Relief,
}

#[derive(Args)]
pub struct VCarveArgs {
    /// SVG, DXF or bitmap (traced, or a relief with --relief).
    pub input: PathBuf,
    /// normal (cavities), inverted (shapes) or line (follow the paths). Default normal.
    #[arg(long, value_enum, help_heading = "V-carve")]
    pub mode: Option<ModeArg>,
    /// Carve areas wider than the bit reaches with a flat bottom instead of refusing.
    #[arg(long, help_heading = "V-carve")]
    pub flat_bottom: bool,
    /// Outline smoothing before the medial axis (GORDIX Studio's Simplification). Default 0.1.
    #[arg(long, value_name = "MM", help_heading = "V-carve")]
    pub smoothing: Option<f64>,

    /// Cutter: vbit, ball or flat. Default vbit.
    #[arg(long, value_enum, help_heading = "Tool")]
    pub tool: Option<ToolArg>,
    /// Cutter diameter (mm). Default 6.
    #[arg(long, visible_alias = "tool-diameter", value_name = "MM", help_heading = "Tool")]
    pub diameter: Option<f64>,
    /// V-bit included angle (degrees). Default 90.
    #[arg(long, value_name = "DEG", help_heading = "Tool")]
    pub bit_angle: Option<f64>,
    /// Maximum depth (mm). Default 3.
    #[arg(long, value_name = "MM", help_heading = "Tool")]
    pub depth: Option<f64>,
    /// Sampling step (mm). Default 0.2.
    #[arg(long, value_name = "MM", help_heading = "Tool")]
    pub resolution: Option<f64>,
    /// Cutting feed (mm/min). Default 1000.
    #[arg(long, value_name = "MM/MIN", help_heading = "Tool")]
    pub feed: Option<f64>,
    /// Plunge feed (mm/min). Default 300.
    #[arg(long, visible_alias = "plunge", value_name = "MM/MIN", help_heading = "Tool")]
    pub plunge_feed: Option<f64>,
    /// Height for rapid moves (mm). Default 1.
    #[arg(long, value_name = "MM", help_heading = "Tool")]
    pub safe_z: Option<f64>,

    /// Grayscale relief of a bitmap: depth from brightness.
    #[arg(long, help_heading = "Relief")]
    pub relief: bool,
    /// intaglio (black deepest) or relief (white deepest). Default intaglio.
    #[arg(long, value_enum, help_heading = "Relief")]
    pub relief_mode: Option<ReliefModeArg>,
    /// Distance between passes (mm). Default 1.8.
    #[arg(long, value_name = "MM", help_heading = "Relief")]
    pub stepover: Option<f64>,
    /// Pass direction: 0 along X, 90 along Y, other values diagonal. Default 0.
    #[arg(long, value_name = "DEG", allow_hyphen_values = true, help_heading = "Relief")]
    pub pass_angle: Option<f64>,
    /// Relief height on the material (mm). Default: keeps the image's aspect ratio.
    #[arg(long, value_name = "MM", help_heading = "Relief")]
    pub height: Option<f64>,

    #[command(flatten)]
    pub import: ImportArgs,
    #[command(flatten)]
    pub placement: PlacementArgs,
    #[command(flatten)]
    pub table: TableArgs,
    #[command(flatten)]
    pub out: OutputArgs,
}

impl VCarveArgs {
    fn apply_tool(&self, tool: &mut Tool) {
        if let Some(t) = self.tool {
            tool.kind = match t {
                ToolArg::Vbit => ToolKind::VBit,
                ToolArg::Ball => ToolKind::BallNose,
                ToolArg::Flat => ToolKind::Flat,
            };
        }
        if let Some(d) = self.diameter {
            tool.diameter = d;
        }
        if let Some(a) = self.bit_angle {
            tool.angle_deg = a;
        }
    }

    fn config(&self) -> Result<VCarveConfig, String> {
        let mut c: VCarveConfig = common::load_settings(self.out.settings.as_deref(), Some("vcarve"))?;
        c.source.apply(&self.import, &self.placement);
        if self.relief {
            c.use_relief = true;
        }
        let v = &mut c.vcarve;
        self.apply_tool(&mut v.tool);
        if let Some(m) = self.mode {
            (v.mode, v.region) = match m {
                ModeArg::Normal => (VCarveMode::MedialAxis, CarveRegion::Even),
                ModeArg::Inverted => (VCarveMode::MedialAxis, CarveRegion::Odd),
                ModeArg::Line => (VCarveMode::Line, v.region),
            };
        }
        if self.flat_bottom {
            v.flat_bottom = true;
        }
        let set = |dst: &mut f64, v: Option<f64>| {
            if let Some(v) = v {
                *dst = v;
            }
        };
        set(&mut v.smoothing, self.smoothing);
        set(&mut v.depth, self.depth);
        set(&mut v.resolution, self.resolution);
        set(&mut v.feed, self.feed);
        set(&mut v.plunge_feed, self.plunge_feed);
        set(&mut v.safe_z, self.safe_z);
        let r = &mut c.relief;
        self.apply_tool(&mut r.tool);
        set(&mut r.depth, self.depth);
        set(&mut r.resolution, self.resolution);
        set(&mut r.feed, self.feed);
        set(&mut r.plunge_feed, self.plunge_feed);
        set(&mut r.safe_z, self.safe_z);
        set(&mut r.stepover, self.stepover);
        set(&mut r.angle_deg, self.pass_angle);
        if let Some(m) = self.relief_mode {
            r.mode = match m {
                ReliefModeArg::Intaglio => ReliefMode::Intaglio,
                ReliefModeArg::Relief => ReliefMode::Relief,
            };
        }
        if let Some(h) = self.height {
            r.height = Some(h);
        }
        if let Some(w) = self.placement.width {
            r.width = w;
        }
        if let Some(p) = self.placement.center {
            r.center = p;
        }
        c.source.validate()?;
        Ok(c)
    }
}

pub fn run(ctx: &Ctx, args: &VCarveArgs) -> CliResult {
    let c = args.config()?;
    if args.out.print_settings {
        return common::print_settings(&c);
    }
    let name = file_name(&args.input);
    let bytes = read_bytes(&args.input)?;
    let fail = |e: &beltcam_import::ImportError| {
        let mut r = Report::new("vcarve", Some(&args.input));
        r.diagnostics.push(common::import_error(e));
        Ok(r.emit(ctx, false))
    };
    let mut notes = Vec::new();
    let (result, import, pre, tool_diameter) = if c.use_relief {
        if format_of(&name, &bytes) != Some(FileFormat::Raster) {
            return Err(format!("--relief needs a bitmap (PNG, JPEG, WebP, BMP or GIF); {name} is not one"));
        }
        let img = match beltcam_import::raster::load(&bytes) {
            Ok(i) => i,
            Err(e) => return fail(&e),
        };
        notes.push(format!(
            "input: bitmap {} x {} px, relief {:.2} mm wide",
            img.width(),
            img.height(),
            c.relief.width
        ));
        let result = beltcam_vcarve::relief(&img, &c.relief).map_err(|e| e.to_diagnostic());
        (result, None, Diagnostics::new(), c.relief.tool.diameter)
    } else {
        let loaded = match load_drawing(&c.source, &name, &bytes) {
            Ok(l) => l,
            Err(e) => return fail(&e),
        };
        let paths: Vec<Path> = loaded.drawing.paths.iter().map(|p| p.path.clone()).collect();
        let result = beltcam_vcarve::vcarve(&paths, &c.vcarve).map_err(|e| e.to_diagnostic());
        (result, Some(loaded.info), loaded.drawing.diagnostics, c.vcarve.tool.diameter)
    };
    common::finish(
        ctx,
        &args.table,
        &args.out,
        Job {
            command: "vcarve",
            input: &args.input,
            import,
            pre,
            result,
            tool_diameter: if tool_diameter.is_finite() { tool_diameter.max(0.0) } else { 0.0 },
            limits: MachineLimits::default(),
            default_name: format!("{}.gcode", stem(&name)),
            extra_files: Vec::new(),
            details: json!({ "relief": c.use_relief }),
            notes,
        },
    )
}
