//! `beltcam adjust`: scale, move, rotate, re-layer, re-feed and add tabs to a G-code file
//! (GORDIX Studio's G-code Adjuster).

use std::path::PathBuf;

use beltcam_core::Diagnostic;
use beltcam_core::machine::MachineLimits;
use beltcam_gcode::{AdjustError, AdjustOptions, DepthAdjust, FeedAdjust, TabOptions, adjust_report, detect};
use clap::Args;
use serde_json::json;

use crate::common::{self, CliResult, Ctx, Job, OutputArgs, TableArgs, file_name, read_text, stem};

#[derive(Args)]
pub struct AdjustArgs {
    /// G-code file to adjust.
    pub input: PathBuf,

    /// XY scale factor (Z and F are not scaled).
    #[arg(long, value_name = "FACTOR", allow_hyphen_values = true, help_heading = "Transform")]
    pub scale: Option<f64>,
    /// Separate Y scale (e.g. to correct belt stretch).
    #[arg(long, value_name = "FACTOR", allow_hyphen_values = true, help_heading = "Transform")]
    pub scale_y: Option<f64>,
    /// X offset (mm), added after rotation and scale.
    #[arg(long, value_name = "MM", allow_hyphen_values = true, help_heading = "Transform")]
    pub offset_x: Option<f64>,
    /// Y offset (mm).
    #[arg(long, value_name = "MM", allow_hyphen_values = true, help_heading = "Transform")]
    pub offset_y: Option<f64>,
    /// Rotation about the origin (degrees, counter-clockwise).
    #[arg(long, value_name = "DEG", allow_hyphen_values = true, help_heading = "Transform")]
    pub rotate: Option<f64>,
    /// Centre the cut on the origin (replaces the offsets).
    #[arg(long, help_heading = "Transform")]
    pub auto_center: bool,
    /// Drop G0/G1 moves shorter than this (mm). Default 0.1.
    #[arg(long, value_name = "MM", help_heading = "Transform")]
    pub resolution: Option<f64>,

    /// Re-cut every contour to this total depth (mm). Layers default to the detected ones.
    #[arg(long, value_name = "MM", help_heading = "Depth and feed")]
    pub depth: Option<f64>,
    /// Number of depth layers (1-1000). The depth defaults to the detected one.
    #[arg(long, value_name = "N", help_heading = "Depth and feed")]
    pub layers: Option<u32>,
    /// New XY feed (mm/min). The plunge feed defaults to the detected one.
    #[arg(long, value_name = "MM/MIN", help_heading = "Depth and feed")]
    pub feed_xy: Option<f64>,
    /// New plunge (Z) feed (mm/min). The XY feed defaults to the detected one.
    #[arg(long, value_name = "MM/MIN", help_heading = "Depth and feed")]
    pub feed_z: Option<f64>,
    /// Every Z above 0 becomes this height (0.1-5 mm).
    #[arg(long, value_name = "MM", help_heading = "Depth and feed")]
    pub retract: Option<f64>,

    /// Add holding tabs at the final depth.
    #[arg(long, help_heading = "Tabs")]
    pub tabs: bool,
    /// Tab length (3-8 mm). Default 5. Implies --tabs.
    #[arg(long, value_name = "MM", help_heading = "Tabs")]
    pub tab_width: Option<f64>,
    /// Tab height above the final depth (2-6 mm). Default 3. Implies --tabs.
    #[arg(long, value_name = "MM", help_heading = "Tabs")]
    pub tab_height: Option<f64>,

    /// Write G2/G3 arcs as G1 segments.
    #[arg(long, help_heading = "Arcs")]
    pub flatten_arcs: bool,
    /// Largest deviation of flattened arcs (mm). Default 0.01.
    #[arg(long, value_name = "MM", help_heading = "Arcs")]
    pub arc_tolerance: Option<f64>,

    /// Router bit diameter for the working-area check (mm; 0 for laser and pen).
    #[arg(long, value_name = "MM", default_value_t = 6.35, help_heading = "Machine")]
    pub tool_diameter: f64,
    #[command(flatten)]
    pub table: TableArgs,
    #[command(flatten)]
    pub out: OutputArgs,
}

impl AdjustArgs {
    fn options(&self, text: &str) -> Result<AdjustOptions, String> {
        let mut o: AdjustOptions = common::load_settings(self.out.settings.as_deref(), None)?;
        let set = |dst: &mut f64, v: Option<f64>| {
            if let Some(v) = v {
                *dst = v;
            }
        };
        set(&mut o.scale, self.scale);
        if self.scale_y.is_some() {
            o.scale_y = self.scale_y;
        }
        set(&mut o.offset_x, self.offset_x);
        set(&mut o.offset_y, self.offset_y);
        set(&mut o.rotation_deg, self.rotate);
        if self.auto_center {
            o.auto_center = true;
        }
        set(&mut o.resolution, self.resolution);
        set(&mut o.arc_tolerance, self.arc_tolerance);
        if self.flatten_arcs {
            o.flatten_arcs = true;
        }
        if self.retract.is_some() {
            o.retract_height = self.retract;
        }
        if self.depth.is_some() || self.layers.is_some() || self.feed_xy.is_some() || self.feed_z.is_some() {
            // Like the page: the fields start at the values detected in the file.
            let d = detect(text);
            if self.depth.is_some() || self.layers.is_some() {
                let base = o.depth.clone().unwrap_or(DepthAdjust {
                    target_depth: if d.depth > 0.0 { d.depth } else { DepthAdjust::default().target_depth },
                    layers: d.layers,
                });
                o.depth = Some(DepthAdjust {
                    target_depth: self.depth.unwrap_or(base.target_depth),
                    layers: self.layers.unwrap_or(base.layers),
                });
            }
            if self.feed_xy.is_some() || self.feed_z.is_some() {
                let base = o.feed.clone().unwrap_or(FeedAdjust { xy: d.xy_feed, z: d.plunge_feed });
                o.feed = Some(FeedAdjust { xy: self.feed_xy.unwrap_or(base.xy), z: self.feed_z.unwrap_or(base.z) });
            }
        }
        if self.tabs || self.tab_width.is_some() || self.tab_height.is_some() {
            let base = o.tabs.clone().unwrap_or_default();
            o.tabs = Some(TabOptions {
                width: self.tab_width.unwrap_or(base.width),
                height: self.tab_height.unwrap_or(base.height),
            });
        }
        Ok(o)
    }
}

fn adjust_error(e: &AdjustError) -> Diagnostic {
    let code = match e {
        AdjustError::EmptyInput => "gcode.adjust.empty_input",
        AdjustError::InvalidOption { .. } => "gcode.adjust.invalid_option",
        AdjustError::Invalid(_) => "gcode.adjust.invalid_number",
    };
    Diagnostic::error(code, e.to_string())
}

pub fn run(ctx: &Ctx, args: &AdjustArgs) -> CliResult {
    if !(args.tool_diameter.is_finite() && args.tool_diameter >= 0.0) {
        return Err(format!("--tool-diameter {} must be 0 or more", args.tool_diameter));
    }
    let text = if args.out.print_settings && !args.input.exists() { String::new() } else { read_text(&args.input)? };
    let opts = args.options(&text)?;
    if args.out.print_settings {
        return common::print_settings(&opts);
    }
    let mut notes = Vec::new();
    let mut details = serde_json::Value::Null;
    let result = adjust_report(&text, &opts).map_err(|e| adjust_error(&e)).map(|a| {
        let s = &a.summary;
        let d = &s.detected;
        notes.push(format!(
            "detected: depth {:.3} mm, step {:.3} mm, {} layers, XY feed {}, plunge feed {}{}",
            d.depth,
            d.step_down,
            d.layers,
            d.xy_feed,
            d.plunge_feed,
            if d.converted_from_inch { ", converted from inches" } else { "" }
        ));
        notes.push(format!("offset applied: X {:.3} Y {:.3}, tabs added: {}", s.offset_x, s.offset_y, s.tabs_added));
        details = json!({ "adjust": s });
        a.output
    });
    let name = file_name(&args.input);
    let base = stem(&name);
    common::finish(
        ctx,
        &args.table,
        &args.out,
        Job {
            command: "adjust",
            input: &args.input,
            import: None,
            pre: Default::default(),
            result,
            tool_diameter: args.tool_diameter,
            limits: MachineLimits::default(),
            default_name: format!("{}_re.gcode", if base == name { "output".to_string() } else { base }),
            extra_files: Vec::new(),
            details,
            notes,
        },
    )
}
