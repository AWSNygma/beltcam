//! What every subcommand shares: argument groups, `--settings` files, importing and placing a
//! drawing, checking a finished program against the table, writing files and printing the
//! report.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use beltcam_core::machine::{MachineLimits, Table, TableConfig};
use beltcam_core::{Diagnostic, Diagnostics, Drawing, JobOutput, Placement, Point, Units};
use beltcam_gcode::{Analysis, LintContext, analyze};
use beltcam_import::{FileFormat, ImportError, ImportOptions, TraceScale};
use clap::{Args, ValueEnum};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Global options.
pub struct Ctx {
    pub json: bool,
}

/// Exit code 2: bad arguments, unreadable files or an unusable settings file.
pub type CliResult = Result<ExitCode, String>;

// ---------------------------------------------------------------------------------------------
// Argument groups

/// The table the job is checked against.
#[derive(Args, Debug, Clone)]
pub struct TableArgs {
    /// table.cfg with the machine's measurements. Default: GORDIX Studio's default tables.
    #[arg(long, value_name = "FILE", help_heading = "Machine")]
    pub table_cfg: Option<PathBuf>,
    /// Table number in table.cfg to check the job against (1-5).
    #[arg(long, value_name = "N", default_value_t = 1, value_parser = clap::value_parser!(u8).range(1..=5), help_heading = "Machine")]
    pub table: u8,
    /// Material thickness in mm; cuts below the material are reported.
    #[arg(long, value_name = "MM", help_heading = "Machine")]
    pub material_thickness: Option<f64>,
}

impl TableArgs {
    /// The selected table, and diagnostics from reading table.cfg.
    pub fn load(&self) -> Result<(Table, Diagnostics), String> {
        let (cfg, mut diags) = match &self.table_cfg {
            Some(path) => TableConfig::parse(&read_text(path)?),
            None => (TableConfig::default(), Diagnostics::new()),
        };
        let table = *cfg.table(usize::from(self.table)).ok_or_else(|| format!("no table {}", self.table))?;
        for mut d in table.validate() {
            d.message = format!("TABLE{}: {}", self.table, d.message);
            diags.push(d);
        }
        Ok((table, diags))
    }
}

/// Where the result goes and where settings come from.
#[derive(Args, Debug, Clone)]
pub struct OutputArgs {
    /// Output file ("-" for stdout). Default: GORDIX Studio's file name, in the current folder.
    #[arg(short, long, value_name = "FILE", help_heading = "Output")]
    pub output: Option<PathBuf>,
    /// Write the file even when the checks find errors (the exit code is still 1).
    #[arg(long, help_heading = "Output")]
    pub force: bool,
    /// Load settings from a JSON file (see --print-settings for the format). Flags override it.
    #[arg(long, value_name = "FILE.json", help_heading = "Output")]
    pub settings: Option<PathBuf>,
    /// Print the effective settings as JSON and exit without generating anything.
    #[arg(long, help_heading = "Output")]
    pub print_settings: bool,
}

/// Size, rotation and position of an imported drawing.
#[derive(Args, Debug, Clone, Default)]
pub struct PlacementArgs {
    /// Scale the drawing to this total width in mm (default: true size; bitmaps 100 mm).
    #[arg(long, value_name = "MM", conflicts_with = "scale", help_heading = "Placement")]
    pub width: Option<f64>,
    /// Scale factor (1 = true size).
    #[arg(long, value_name = "FACTOR", help_heading = "Placement")]
    pub scale: Option<f64>,
    /// Rotate counter-clockwise by this many degrees.
    #[arg(long, value_name = "DEG", allow_hyphen_values = true, help_heading = "Placement")]
    pub rotate: Option<f64>,
    /// Mirror left to right.
    #[arg(long, help_heading = "Placement")]
    pub mirror: bool,
    /// Where the centre of the drawing goes (work coordinates, table centre = 0,0).
    #[arg(long, value_name = "X,Y", value_parser = parse_point, allow_hyphen_values = true, conflicts_with = "keep_position", help_heading = "Placement")]
    pub center: Option<Point>,
    /// Leave the drawing where the file puts it instead of centring it on the table.
    #[arg(long, help_heading = "Placement")]
    pub keep_position: bool,
}

/// How files are read.
#[derive(Args, Debug, Clone, Default)]
pub struct ImportArgs {
    /// Bitmaps: pixels darker than this grey level (0-255) are ink. Default 128.
    #[arg(long, value_name = "0-255", help_heading = "Import")]
    pub threshold: Option<u8>,
    /// DXF/SVG: largest distance in mm between a curve and its polyline. Default 0.01.
    #[arg(long, value_name = "MM", help_heading = "Import")]
    pub tolerance: Option<f64>,
    /// DXF: read the file in these units instead of its $INSUNITS.
    #[arg(long, value_enum, help_heading = "Import")]
    pub units: Option<UnitArg>,
    /// Do not join open paths whose ends meet (e.g. a rectangle drawn as four lines).
    #[arg(long, help_heading = "Import")]
    pub no_join: bool,
    /// Ends closer than this (mm) are joined. Default 0.01.
    #[arg(long, value_name = "MM", conflicts_with = "no_join", help_heading = "Import")]
    pub join_tolerance: Option<f64>,
}

/// Length units accepted by `--units`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum UnitArg {
    Mm,
    Cm,
    M,
    In,
    Ft,
    Pt,
    Px,
}

impl From<UnitArg> for Units {
    fn from(u: UnitArg) -> Units {
        match u {
            UnitArg::Mm => Units::Millimetre,
            UnitArg::Cm => Units::Centimetre,
            UnitArg::M => Units::Metre,
            UnitArg::In => Units::Inch,
            UnitArg::Ft => Units::Foot,
            UnitArg::Pt => Units::Point,
            UnitArg::Px => Units::Pixel,
        }
    }
}

/// Parses `X,Y` (mm).
pub fn parse_point(s: &str) -> Result<Point, String> {
    let (x, y) = s.split_once(',').ok_or_else(|| format!("expected X,Y, got {s:?}"))?;
    let num = |v: &str| v.trim().parse::<f64>().ok().filter(|v| v.is_finite());
    match (num(x), num(y)) {
        (Some(x), Some(y)) => Ok(Point::new(x, y)),
        _ => Err(format!("expected two numbers X,Y, got {s:?}")),
    }
}

// ---------------------------------------------------------------------------------------------
// Imported drawings

/// How a file becomes a placed drawing. Part of the cut, draw and V-carve settings files.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Source {
    /// Importer options (DXF, SVG, bitmap tracing).
    pub import: ImportOptions,
    /// Scale, rotation, mirror and centre of the drawing on the table.
    pub placement: Placement,
    /// Total width in mm. Overrides `placement.scale`; for bitmaps, the width they are traced at.
    pub width: Option<f64>,
    /// Join open paths whose ends are this close (mm); null leaves them as they are.
    pub join_tolerance: Option<f64>,
    /// Keep the file's coordinates (`placement.center` is ignored; scale, rotation and
    /// mirror apply about the drawing's centre).
    pub keep_position: bool,
}

impl Default for Source {
    fn default() -> Self {
        Self {
            import: ImportOptions::default(),
            placement: Placement::default(),
            width: None,
            join_tolerance: Some(beltcam_cut::part::CLOSE_TOLERANCE),
            keep_position: false,
        }
    }
}

impl Source {
    pub fn apply(&mut self, imp: &ImportArgs, pl: &PlacementArgs) {
        if let Some(t) = imp.threshold {
            self.import.trace.threshold = t;
        }
        if let Some(t) = imp.tolerance {
            self.import.dxf.tolerance = t;
            self.import.svg.tolerance = t;
        }
        if let Some(u) = imp.units {
            self.import.dxf.force_units = Some(u.into());
        }
        if imp.no_join {
            self.join_tolerance = None;
        }
        if let Some(t) = imp.join_tolerance {
            self.join_tolerance = Some(t);
        }
        if let Some(w) = pl.width {
            self.width = Some(w);
        }
        if let Some(s) = pl.scale {
            self.placement.scale = s;
            self.width = None;
        }
        if let Some(r) = pl.rotate {
            self.placement.rotate_deg = r;
        }
        if pl.mirror {
            self.placement.mirror_x = true;
        }
        if let Some(c) = pl.center {
            self.placement.center = c;
            self.keep_position = false;
        }
        if pl.keep_position {
            self.keep_position = true;
        }
    }

    /// Checks the numbers a JSON file or a flag may have set to something unusable.
    pub fn validate(&self) -> Result<(), String> {
        if let Some(w) = self.width
            && !(w.is_finite() && w > 0.0)
        {
            return Err(format!("width {w} must be a number of millimetres greater than 0"));
        }
        let s = self.placement.scale;
        if !(s.is_finite() && s > 0.0) {
            return Err(format!("scale {s} must be a number greater than 0"));
        }
        if !self.placement.rotate_deg.is_finite() || !self.placement.center.is_finite() {
            return Err("rotation and centre must be finite numbers".into());
        }
        Ok(())
    }
}

/// What was read from the input file, for the report.
#[derive(Clone, Debug, Serialize)]
pub struct ImportInfo {
    pub format: String,
    pub paths: usize,
    /// Size as the file declares it (bitmaps: as traced), before placement.
    pub width_mm: f64,
    pub height_mm: f64,
    /// Units the file declared (None: not declared, millimetres assumed).
    pub units: Option<String>,
    /// Open paths joined into longer ones.
    pub joined: usize,
    /// Size on the table after placement.
    pub placed_width_mm: f64,
    pub placed_height_mm: f64,
}

impl ImportInfo {
    fn line(&self) -> String {
        let units = match (&self.units, self.format.as_str()) {
            (Some(u), _) => u.as_str(),
            (None, "Raster") => "bitmap, traced",
            (None, _) => "not declared, mm assumed",
        };
        let mut s = format!(
            "input: {} {}, {:.2} x {:.2} mm (units: {units})",
            self.paths,
            if self.paths == 1 { "path" } else { "paths" },
            self.width_mm,
            self.height_mm
        );
        if (self.placed_width_mm - self.width_mm).abs() > 1e-6 || (self.placed_height_mm - self.height_mm).abs() > 1e-6
        {
            s += &format!(", placed {:.2} x {:.2} mm", self.placed_width_mm, self.placed_height_mm);
        }
        if self.joined > 0 {
            s += &format!(", {} joins", self.joined);
        }
        s
    }
}

/// A drawing read from a file and placed on the table.
pub struct Loaded {
    pub drawing: Drawing,
    pub info: ImportInfo,
}

/// The file's format, or None when it is not a supported file.
pub fn format_of(name: &str, bytes: &[u8]) -> Option<FileFormat> {
    beltcam_import::detect_format(name, bytes)
}

/// Imports a DXF, SVG or bitmap and places it as `src` says. The drawing's diagnostics are the
/// importer's.
pub fn load_drawing(src: &Source, name: &str, bytes: &[u8]) -> Result<Loaded, ImportError> {
    let format = format_of(name, bytes);
    let raster = format == Some(FileFormat::Raster);
    let mut opts = src.import.clone();
    if raster && let Some(w) = src.width {
        opts.trace.scale = TraceScale::TargetWidth(w);
    }
    let mut drawing = beltcam_import::import_auto(name, bytes, &opts)?;
    let mut joined = 0;
    if let Some(tol) = src.join_tolerance {
        joined = drawing.join_open_paths(tol);
    }
    let before = drawing.bounds();
    let mut placement = src.placement;
    if !raster && let Some(w) = src.width {
        placement.scale = Placement::scale_for_width(before.width(), w);
    }
    if src.keep_position && !before.is_empty() {
        placement.center = before.center();
    }
    let placed = if drawing.is_empty() { drawing.clone() } else { placement.apply(&drawing) };
    let after = placed.bounds();
    let size = |b: beltcam_core::Bounds| if b.is_empty() { (0.0, 0.0) } else { (b.width(), b.height()) };
    let info = ImportInfo {
        format: format.map_or_else(|| "unknown".into(), |f| format!("{f:?}")),
        paths: placed.paths.len(),
        width_mm: size(before).0,
        height_mm: size(before).1,
        units: drawing.source_units.map(|u| u.symbol().to_string()),
        joined,
        placed_width_mm: size(after).0,
        placed_height_mm: size(after).1,
    };
    Ok(Loaded { drawing: placed, info })
}

/// An import error as a diagnostic.
pub fn import_error(e: &ImportError) -> Diagnostic {
    Diagnostic::error(e.code(), e.to_string())
}

// ---------------------------------------------------------------------------------------------
// Settings files

/// Builds the settings: defaults, then the JSON file (if any), merged key by key.
///
/// `bare_key`: when the file's top-level keys are not settings keys, the file is taken as the
/// value of this key (so a file holding just the crate's job struct works too). Keys that the
/// settings do not have are an error, so typos do not go unnoticed.
pub fn load_settings<T>(path: Option<&Path>, bare_key: Option<&str>) -> Result<T, String>
where
    T: Serialize + DeserializeOwned + Default,
{
    let Some(path) = path else { return Ok(T::default()) };
    let text = read_text(path)?;
    let bad = |msg: String| format!("invalid settings file {}: {msg}", path.display());
    let mut user: Value = serde_json::from_str(&text).map_err(|e| bad(e.to_string()))?;
    let defaults = serde_json::to_value(T::default()).map_err(|e| bad(e.to_string()))?;
    let Value::Object(user_obj) = &user else { return Err(bad("expected a JSON object".into())) };
    if let (Some(key), Value::Object(def_obj)) = (bare_key, &defaults)
        && !user_obj.is_empty()
        && user_obj.keys().all(|k| !def_obj.contains_key(k))
    {
        user = Value::Object([(key.to_string(), user)].into_iter().collect());
    }
    let merged = merge(defaults, &user);
    let value: T = serde_json::from_value(merged).map_err(|e| bad(e.to_string()))?;
    let back = serde_json::to_value(&value).map_err(|e| bad(e.to_string()))?;
    let mut unknown = Vec::new();
    unknown_keys(&user, &back, String::new(), &mut unknown);
    if !unknown.is_empty() {
        return Err(bad(format!("unknown setting {}", unknown.join(", "))));
    }
    Ok(value)
}

/// `user` merged into `base`: objects key by key, everything else replaced. A one-key object
/// whose key starts with a capital letter is an enum variant and replaces the base value.
fn merge(base: Value, user: &Value) -> Value {
    match (base, user) {
        (Value::Object(mut b), Value::Object(u)) if !is_variant(u) => {
            for (k, v) in u {
                let old = b.remove(k).unwrap_or(Value::Null);
                b.insert(k.clone(), merge(old, v));
            }
            Value::Object(b)
        }
        (_, u) => u.clone(),
    }
}

fn is_variant(o: &serde_json::Map<String, Value>) -> bool {
    o.len() == 1 && o.keys().next().is_some_and(|k| k.starts_with(|c: char| c.is_ascii_uppercase()))
}

fn unknown_keys(user: &Value, known: &Value, at: String, out: &mut Vec<String>) {
    match (user, known) {
        (Value::Object(u), Value::Object(k)) => {
            for (key, v) in u {
                let p = if at.is_empty() { key.clone() } else { format!("{at}.{key}") };
                match k.get(key) {
                    Some(kv) => unknown_keys(v, kv, p, out),
                    None => out.push(format!("\"{p}\"")),
                }
            }
        }
        (Value::Array(u), Value::Array(k)) => {
            for (i, (a, b)) in u.iter().zip(k).enumerate() {
                unknown_keys(a, b, format!("{at}[{i}]"), out);
            }
        }
        _ => {}
    }
}

/// Prints settings for `--print-settings`.
pub fn print_settings<T: Serialize>(settings: &T) -> CliResult {
    println!("{}", serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?);
    Ok(ExitCode::SUCCESS)
}

// ---------------------------------------------------------------------------------------------
// Files

pub fn read_bytes(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))
}

pub fn read_text(path: &Path) -> Result<String, String> {
    Ok(String::from_utf8_lossy(&read_bytes(path)?).into_owned())
}

pub fn write_or_print(path: Option<&Path>, bytes: &[u8]) -> Result<(), String> {
    match path {
        Some(p) if p != Path::new("-") => {
            std::fs::write(p, bytes).map_err(|e| format!("cannot write {}: {e}", p.display()))
        }
        _ => {
            use std::io::Write;
            std::io::stdout().write_all(bytes).map_err(|e| e.to_string())
        }
    }
}

/// The input's file name (for format detection and output names).
pub fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// The file name without its last extension, as GORDIX Studio names downloads
/// (`name.substring(0, name.lastIndexOf('.')) || name`).
pub fn stem(name: &str) -> String {
    match name.rfind('.') {
        Some(i) if i > 0 => name[..i].to_string(),
        _ => name.to_string(),
    }
}

// ---------------------------------------------------------------------------------------------
// Results

/// Numbers about a program, from the parsed G-code.
#[derive(Clone, Debug, Serialize)]
pub struct Summary {
    /// Size of the moves that cut or burn (mm).
    pub width_mm: f64,
    pub height_mm: f64,
    /// [min x, min y, max x, max y] of those moves, None when nothing cuts.
    pub bounds: Option<[f64; 4]>,
    pub z_min: Option<f64>,
    pub z_max: Option<f64>,
    /// GORDIX Studio's constant-speed estimate.
    pub time_seconds: f64,
    pub time: String,
    /// Estimate with machine limits and acceleration.
    pub time_realistic_seconds: f64,
    pub time_realistic: String,
    pub lines: usize,
    pub moves: usize,
    /// Table number the job was checked against, and its working area.
    pub table: u8,
    pub work_area_mm: [f64; 2],
}

impl Summary {
    pub fn new(a: &Analysis, table_no: u8, table: &Table) -> Self {
        let b = a.work_bounds;
        let (w, h, bounds) = if b.is_empty() {
            (0.0, 0.0, None)
        } else {
            (b.width(), b.height(), Some([b.min.x, b.min.y, b.max.x, b.max.y]))
        };
        let area = table.work_area();
        Summary {
            width_mm: w,
            height_mm: h,
            bounds,
            z_min: a.z_range.map(|z| z.0),
            z_max: a.z_range.map(|z| z.1),
            time_seconds: a.estimate.page.total_seconds,
            time: hms(a.estimate.page.total_seconds),
            time_realistic_seconds: a.estimate.realistic.total_seconds,
            time_realistic: hms(a.estimate.realistic.total_seconds),
            lines: a.parsed.line_count,
            moves: a.parsed.toolpath.moves.len(),
            table: table_no,
            work_area_mm: [area.width(), area.height()],
        }
    }

    pub fn lines_text(&self) -> Vec<String> {
        let mut v = Vec::new();
        match self.bounds {
            Some([x0, y0, x1, y1]) => v.push(format!(
                "size: {:.1} x {:.1} mm (X {x0:.1} .. {x1:.1}, Y {y0:.1} .. {y1:.1})",
                self.width_mm, self.height_mm
            )),
            None => v.push("size: nothing cuts or burns".into()),
        }
        if let (Some(lo), Some(hi)) = (self.z_min, self.z_max) {
            v.push(format!("Z: {lo:.3} .. {hi:.3} mm"));
        }
        v.push(format!("time: {} (GORDIX Studio estimate), {} with acceleration", self.time, self.time_realistic));
        v.push(format!("lines: {}, moves: {}", self.lines, self.moves));
        v.push(format!(
            "checked against table {}: working area {:.0} x {:.0} mm",
            self.table, self.work_area_mm[0], self.work_area_mm[1]
        ));
        v
    }
}

/// Seconds as `HH:MM:SS`, rounded down.
pub fn hms(seconds: f64) -> String {
    beltcam_vcarve::format_hms(seconds)
}

/// What a command prints with `--json`, and the source of its text output.
#[derive(Debug, Serialize)]
pub struct Report {
    pub command: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub import: Option<ImportInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<Summary>,
    /// Command-specific results.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub details: Value,
    /// Files written.
    pub written: Vec<String>,
    pub diagnostics: Diagnostics,
    /// Extra lines for the text output.
    #[serde(skip)]
    pub notes: Vec<String>,
}

impl Report {
    pub fn new(command: &'static str, input: Option<&Path>) -> Self {
        Report {
            command,
            input: input.map(|p| p.display().to_string()),
            import: None,
            summary: None,
            details: Value::Null,
            written: Vec::new(),
            diagnostics: Diagnostics::new(),
            notes: Vec::new(),
        }
    }

    /// Prints the report (JSON to stdout, or text: results to `to_stderr ? stderr : stdout`,
    /// diagnostics to stderr) and returns 1 when a diagnostic is an error.
    pub fn emit(&self, ctx: &Ctx, to_stderr: bool) -> ExitCode {
        if ctx.json {
            println!("{}", serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".into()));
        } else {
            let mut lines = Vec::new();
            if let Some(i) = &self.import {
                lines.push(i.line());
            }
            if let Some(s) = &self.summary {
                lines.extend(s.lines_text());
            }
            lines.extend(self.notes.iter().cloned());
            for w in &self.written {
                lines.push(format!("wrote {w}"));
            }
            for l in lines {
                if to_stderr {
                    eprintln!("{l}");
                } else {
                    println!("{l}");
                }
            }
            for d in self.diagnostics.iter() {
                eprintln!("{d}");
            }
        }
        if self.diagnostics.has_errors() { ExitCode::from(1) } else { ExitCode::SUCCESS }
    }
}

/// A generator's result, ready to be checked and written.
pub struct Job<'a> {
    pub command: &'static str,
    pub input: &'a Path,
    pub import: Option<ImportInfo>,
    /// Diagnostics from before generation (import).
    pub pre: Diagnostics,
    pub result: Result<JobOutput, Diagnostic>,
    /// Router bit diameter for the working-area check (0 for laser and pen).
    pub tool_diameter: f64,
    pub limits: MachineLimits,
    /// File name used when `-o` is not given.
    pub default_name: String,
    /// More files to write under the same rules (e.g. the draw SVG).
    pub extra_files: Vec<(PathBuf, String)>,
    pub details: Value,
    pub notes: Vec<String>,
}

/// Checks the program against the table, prints the report and writes the files unless the
/// checks found errors (or `--force`).
pub fn finish(ctx: &Ctx, table_args: &TableArgs, out: &OutputArgs, job: Job<'_>) -> CliResult {
    let to_stdout = out.output.as_deref() == Some(Path::new("-"));
    if to_stdout && ctx.json {
        return Err("--json prints the report on stdout; give -o a file name".into());
    }
    let (table, table_diags) = table_args.load()?;
    let mut report = Report::new(job.command, Some(job.input));
    report.import = job.import;
    report.details = job.details;
    report.notes = job.notes;
    let mut pre = job.pre;
    pre.extend(table_diags);
    let output = match job.result {
        Ok(o) => o,
        Err(d) => {
            pre.push(d);
            report.diagnostics = pre;
            return Ok(report.emit(ctx, false));
        }
    };
    pre.extend(output.diagnostics);
    let lint = LintContext {
        table: Some(table),
        tool_diameter: job.tool_diameter,
        material_thickness: table_args.material_thickness,
        limits: job.limits,
    };
    let analysis = analyze(&output.gcode, &lint, &pre);
    report.summary = Some(Summary::new(&analysis, table_args.table, &table));
    report.diagnostics = analysis.diagnostics;
    if report.diagnostics.has_errors() && !out.force {
        report.notes.push("not written: the checks found errors (use --force to write it anyway)".into());
        return Ok(report.emit(ctx, to_stdout));
    }
    let main_path = out.output.clone().unwrap_or_else(|| PathBuf::from(&job.default_name));
    let mut files = vec![(main_path, output.gcode)];
    files.extend(job.extra_files);
    for (path, text) in &files {
        write_or_print(Some(path), text.as_bytes())?;
        if path != Path::new("-") {
            report.written.push(path.display().to_string());
        }
    }
    Ok(report.emit(ctx, to_stdout))
}
