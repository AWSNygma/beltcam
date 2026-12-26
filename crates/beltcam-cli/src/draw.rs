//! `beltcam draw`: pen and laser drawing of a bitmap, SVG or DXF (GORDIX Studio's Draw
//! Converter).

use std::path::PathBuf;

use beltcam_core::machine::MachineLimits;
use beltcam_core::{Diagnostic, Diagnostics, Point};
use beltcam_draw::{DrawError, DrawImage, DrawInput, DrawJob, OutputFormat, ShapeRef, Tool, output_file_name};
use beltcam_import::FileFormat;
use clap::Args;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::common::{
    self, CliResult, Ctx, ImportArgs, Job, OutputArgs, PlacementArgs, Report, Source, TableArgs, file_name, format_of,
    load_drawing, parse_point, read_bytes,
};

/// Everything `draw` can be told; the format of `--settings` and `--print-settings`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DrawConfig {
    /// Vector import and placement (rotation, mirror, scale). `width` is ignored here; the
    /// job's `width` scales the output.
    #[serde(flatten)]
    pub source: Source,
    /// Width of a bitmap on the table before `job.width` (mm). Default 100, GORDIX Studio's
    /// "Output Width".
    pub image_width: f64,
    /// The crate's job.
    pub job: DrawJob,
}

impl Default for DrawConfig {
    fn default() -> Self {
        Self { source: Source::default(), image_width: 100.0, job: DrawJob::default() }
    }
}

#[derive(Args)]
pub struct DrawArgs {
    /// Bitmap (PNG, JPEG, WebP, BMP, GIF), SVG or DXF.
    pub input: PathBuf,
    /// Also write the drawing as SVG (default name: the G-code name with .svg).
    #[arg(long, value_name = "OUT.svg", num_args = 0..=1, help_heading = "Output")]
    pub svg: Option<Option<PathBuf>>,

    /// Use a pen in the GORDIX pen holder with this body diameter (0-13 mm); default laser.
    #[arg(long, value_name = "MM", conflicts_with = "laser", help_heading = "Tool")]
    pub pen: Option<f64>,
    /// Use the laser (the default).
    #[arg(long, help_heading = "Tool")]
    pub laser: bool,
    /// Drawing feed (mm/min). Default 1500.
    #[arg(long, value_name = "MM/MIN", help_heading = "Tool")]
    pub feed: Option<f64>,
    /// Segment length for curves and grayscale moves (mm). Default 1.
    #[arg(long, value_name = "MM", help_heading = "Tool")]
    pub resolution: Option<f64>,

    /// Bitmaps: smoothing 0 (raw) to 6. Default 3.
    #[arg(long, value_name = "0-6", help_heading = "Bitmap")]
    pub smoothing: Option<u8>,
    /// Bitmaps: drop outlines up to this long (px). Default 10.
    #[arg(long, value_name = "PX", help_heading = "Bitmap")]
    pub noise: Option<u32>,
    /// Bitmaps: draw thin strokes as one centreline.
    #[arg(long, help_heading = "Bitmap")]
    pub single_line: bool,
    /// Widest stroke drawn as a centreline (1-1000 px). Default 12.
    #[arg(long, value_name = "PX", help_heading = "Bitmap")]
    pub single_line_width: Option<u32>,
    /// Bitmaps: width on the table before --width (mm). Default 100.
    #[arg(long, value_name = "MM", help_heading = "Bitmap")]
    pub image_width: Option<f64>,

    /// Hatch-fill closed shapes.
    #[arg(long, help_heading = "Fill")]
    pub fill: bool,
    /// Hatch angle in degrees (0, 45, 90, 135 or any). Default 0.
    #[arg(long, value_name = "DEG", allow_hyphen_values = true, help_heading = "Fill")]
    pub fill_angle: Option<f64>,
    /// Hatch line spacing (mm). Default 1.
    #[arg(long, value_name = "MM", help_heading = "Fill")]
    pub fill_spacing: Option<f64>,
    /// Grayscale power hatch: laser power follows the image's grey level (bitmaps).
    #[arg(long, help_heading = "Fill")]
    pub grayscale: bool,
    /// Power for white in grayscale hatch (0-255). Default 0.
    #[arg(long, value_name = "S", help_heading = "Fill")]
    pub s_min: Option<u8>,
    /// Power for black in grayscale hatch (0-255). Default 255.
    #[arg(long, value_name = "S", help_heading = "Fill")]
    pub s_max: Option<u8>,
    /// Start with no shape filled (then --toggle the ones to fill).
    #[arg(long, help_heading = "Fill")]
    pub fill_none: bool,
    /// Flip the fill of the innermost shape at X,Y (input mm; repeatable).
    #[arg(long, value_name = "X,Y", value_parser = parse_point, allow_hyphen_values = true, help_heading = "Fill")]
    pub toggle: Vec<Point>,
    /// Flip the fill of input path N (0-based, vector input; repeatable).
    #[arg(long, value_name = "N", help_heading = "Fill")]
    pub toggle_path: Vec<usize>,

    /// Keep GORDIX Studio's path order (no pen-up travel optimisation).
    #[arg(long, help_heading = "Travel")]
    pub no_optimize: bool,
    /// Path ends closer than this are merged when optimising (mm). Default 0.05.
    #[arg(long, value_name = "MM", help_heading = "Travel")]
    pub merge_tolerance: Option<f64>,
    /// Keep the input's coordinates instead of centring the job on X0 Y0 (same as
    /// --keep-position).
    #[arg(long, conflicts_with = "center", help_heading = "Placement")]
    pub no_center: bool,

    #[command(flatten)]
    pub import: ImportArgs,
    #[command(flatten)]
    pub placement: PlacementArgs,
    #[command(flatten)]
    pub table: TableArgs,
    #[command(flatten)]
    pub out: OutputArgs,
}

impl DrawArgs {
    fn config(&self) -> Result<DrawConfig, String> {
        let mut c: DrawConfig = common::load_settings(self.out.settings.as_deref(), Some("job"))?;
        let mut pl = self.placement.clone();
        let width = pl.width.take();
        c.source.apply(&self.import, &pl);
        let j = &mut c.job;
        if let Some(w) = width {
            j.width = Some(w);
        }
        if let Some(d) = self.pen {
            j.tool = Tool::Pen { body_diameter_mm: d };
        }
        if self.laser {
            j.tool = Tool::Laser;
        }
        if let Some(v) = self.feed {
            j.feed = v;
        }
        if let Some(v) = self.resolution {
            j.resolution_mm = v;
        }
        if let Some(v) = self.smoothing {
            j.smoothing = v;
        }
        if let Some(v) = self.import.threshold {
            j.trace.threshold = v;
        }
        if let Some(v) = self.noise {
            j.trace.noise_px = v;
        }
        if self.single_line {
            j.trace.single_line = true;
        }
        if let Some(v) = self.single_line_width {
            j.trace.single_line_max_width_px = v;
        }
        if self.fill {
            j.fill.enabled = true;
        }
        if let Some(v) = self.fill_angle {
            j.fill.angle_deg = v;
        }
        if let Some(v) = self.fill_spacing {
            j.fill.spacing_mm = v;
        }
        if self.grayscale {
            j.fill.grayscale = true;
        }
        if let Some(v) = self.s_min {
            j.fill.s_min = v;
        }
        if let Some(v) = self.s_max {
            j.fill.s_max = v;
        }
        if self.fill_none {
            j.fill.selection.filled_by_default = false;
        }
        j.fill.selection.toggled.extend(self.toggle.iter().map(|p| ShapeRef::At(*p)));
        j.fill.selection.toggled.extend(self.toggle_path.iter().map(|i| ShapeRef::Path(*i)));
        if self.no_optimize {
            j.travel.optimize = false;
        }
        if let Some(v) = self.merge_tolerance {
            j.travel.merge_tolerance_mm = v;
        }
        // The job centres itself on X0 Y0 unless the drawing is placed explicitly.
        if self.no_center {
            c.source.keep_position = true;
        }
        if self.placement.center.is_some() {
            c.source.keep_position = false;
        }
        if self.no_center || self.placement.center.is_some() || self.placement.keep_position {
            c.job.center_on_origin = false;
        }
        if let Some(v) = self.image_width {
            c.image_width = v;
        }
        if !(c.image_width.is_finite() && c.image_width > 0.0) {
            return Err(format!("image width {} must be a number of millimetres greater than 0", c.image_width));
        }
        c.source.width = None;
        c.source.validate()?;
        Ok(c)
    }
}

fn draw_error(e: &DrawError) -> Diagnostic {
    let code = match e {
        DrawError::NoInput => "draw.no_input",
        DrawError::NothingToDraw => "draw.nothing_to_draw",
        DrawError::InvalidImage { .. } => "draw.invalid_image",
        DrawError::InvalidOption { .. } => "draw.invalid_option",
        DrawError::Gcode(_) => "draw.gcode",
    };
    Diagnostic::error(code, e.to_string())
}

pub fn run(ctx: &Ctx, args: &DrawArgs) -> CliResult {
    let c = args.config()?;
    if args.out.print_settings {
        return common::print_settings(&c);
    }
    let name = file_name(&args.input);
    let bytes = read_bytes(&args.input)?;
    let mut pre = Diagnostics::new();
    let mut notes = Vec::new();
    let (input, import) = if format_of(&name, &bytes) == Some(FileFormat::Raster) {
        let pixels = match beltcam_import::raster::load(&bytes) {
            Ok(p) => p,
            Err(e) => return Ok(import_failed(ctx, args, &e)),
        };
        let p = &c.source.placement;
        if p.rotate_deg != 0.0 || p.mirror_x {
            pre.push(Diagnostic::warning(
                "cli.draw.bitmap_placement",
                "Rotation and mirroring apply to SVG and DXF input only; the bitmap is drawn as it is.",
            ));
        }
        let mut img = DrawImage::new(pixels, c.image_width * p.scale);
        img.center = p.center;
        notes.push(format!(
            "input: bitmap {} x {} px, {:.2} x {:.2} mm",
            img.pixels.width(),
            img.pixels.height(),
            img.width_mm,
            img.height_mm()
        ));
        (DrawInput { paths: Vec::new(), image: Some(img) }, None)
    } else {
        let loaded = match load_drawing(&c.source, &name, &bytes) {
            Ok(l) => l,
            Err(e) => return Ok(import_failed(ctx, args, &e)),
        };
        pre.extend(loaded.drawing.diagnostics.clone());
        (DrawInput { paths: loaded.drawing.paths, image: None }, Some(loaded.info))
    };
    let gcode_name = output_file_name(&name, &c.job, OutputFormat::Gcode);
    let mut extra_files = Vec::new();
    let mut details = Value::Null;
    let result = beltcam_draw::plan(&input, &c.job).map_err(|e| draw_error(&e)).and_then(|plan| {
        let filled = plan.contours.iter().filter(|s| s.filled).count();
        notes.push(format!("contours: {} ({filled} filled), hatch lines: {}", plan.contours.len(), plan.hatch.len()));
        details = json!({ "contours": plan.contours.len(), "filled": filled, "hatch_lines": plan.hatch.len() });
        if let Some(svg) = &args.svg {
            let path = svg.clone().unwrap_or_else(|| {
                let base =
                    args.out.output.clone().filter(|p| p.as_os_str() != "-").unwrap_or(gcode_name.clone().into());
                base.with_extension("svg")
            });
            extra_files.push((path, plan.to_svg()));
        }
        plan.to_gcode().map_err(|e| draw_error(&e))
    });
    common::finish(
        ctx,
        &args.table,
        &args.out,
        Job {
            command: "draw",
            input: &args.input,
            import,
            pre,
            result,
            tool_diameter: 0.0,
            limits: MachineLimits::default(),
            default_name: gcode_name,
            extra_files,
            details,
            notes,
        },
    )
}

fn import_failed(ctx: &Ctx, args: &DrawArgs, e: &beltcam_import::ImportError) -> std::process::ExitCode {
    let mut r = Report::new("draw", Some(&args.input));
    r.diagnostics.push(common::import_error(e));
    r.emit(ctx, false)
}
