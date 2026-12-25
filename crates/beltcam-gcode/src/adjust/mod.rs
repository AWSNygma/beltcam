//! The G-code Adjuster (`Gcodetrans.html`): transforms an existing G-code file.
//!
//! [`adjust`] reads the file, then in this order (as GORDIX Studio does):
//! 1. re-layers the cut to a new total depth ([`DepthAdjust`]),
//! 2. overrides XY and plunge feeds ([`FeedAdjust`]),
//! 3. rotates, scales and offsets XY (Z and F are not scaled), optionally centring the cut,
//! 4. adds tabs at the final depth ([`TabOptions`]),
//! 5. rewrites the file: one `G21`/`G90` header, motion lines regenerated in absolute
//!    millimetres, G0/G1 moves shorter than the resolution dropped, every other line kept.
//!
//! Intentional differences from GORDIX Studio are listed in `crates/beltcam-gcode/PARITY.md`.

mod compile;
mod tabs;

use beltcam_core::nc::{NcError, Writer};
use beltcam_core::{Diagnostic, Diagnostics, JobOutput, Point, Point3};
use serde::{Deserialize, Serialize};

use crate::estimate::{Estimate, estimate_parsed};
use crate::interp;
use crate::parse::{Motion, Segment};

/// "Change Depth": re-cut every contour to `target_depth` in `layers` equal steps.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DepthAdjust {
    /// New total depth in mm (positive). GORDIX Studio's field starts at 18.
    pub target_depth: f64,
    /// Number of layers, 1 to 1000. GORDIX Studio's field starts at 12.
    pub layers: u32,
}

impl Default for DepthAdjust {
    fn default() -> Self {
        Self { target_depth: 18.0, layers: 12 }
    }
}

/// "Change Feedrate (F)": new XY feed and plunge (Z) feed in mm/min.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FeedAdjust {
    /// XY feed for every move that travels in XY (mm/min).
    pub xy: f64,
    /// Feed for Z-only moves such as plunges (mm/min).
    pub z: f64,
}

impl Default for FeedAdjust {
    fn default() -> Self {
        Self { xy: 1200.0, z: 400.0 }
    }
}

/// "Auto Tabs": tab width (3–8 mm) and height above the final depth (2–6 mm).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TabOptions {
    /// Tab length along the path (mm).
    pub width: f64,
    /// Tab height above the final depth (mm).
    pub height: f64,
}

impl Default for TabOptions {
    fn default() -> Self {
        Self { width: 5.0, height: 3.0 }
    }
}

/// Settings of the G-code Adjuster. `None` for an optional section means its checkbox is off.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdjustOptions {
    /// XY scale factor (Z and F are not scaled). Must be finite and not zero.
    pub scale: f64,
    /// Separate Y scale, e.g. to correct belt stretch. None uses `scale`. A Y scale different
    /// from `scale` turns arcs into straight segments (an ellipse is not an arc).
    pub scale_y: Option<f64>,
    /// X offset in mm, added after rotation and scale.
    pub offset_x: f64,
    /// Y offset in mm.
    pub offset_y: f64,
    /// Rotation about the origin in degrees, counter-clockwise.
    pub rotation_deg: f64,
    /// "Auto Center": replace the offsets with ones that put the centre of the cut at the
    /// origin, after rotation and scale.
    pub auto_center: bool,
    /// Smallest XY step in mm; shorter G1 moves are dropped. GORDIX Studio's default is 0.1.
    pub resolution: f64,
    /// "Change Depth", off when None.
    pub depth: Option<DepthAdjust>,
    /// "Change Feedrate (F)", off when None.
    pub feed: Option<FeedAdjust>,
    /// "Change Retract Height": every Z above 0 becomes this height (clamped to 0.1–5 mm).
    pub retract_height: Option<f64>,
    /// "Auto Tabs", off when None.
    pub tabs: Option<TabOptions>,
    /// Write G2/G3 arcs as G1 segments (for firmware without arc support).
    pub flatten_arcs: bool,
    /// Largest deviation (mm) of flattened arcs from the true arc.
    pub arc_tolerance: f64,
}

impl Default for AdjustOptions {
    fn default() -> Self {
        Self {
            scale: 1.0,
            scale_y: None,
            offset_x: 0.0,
            offset_y: 0.0,
            rotation_deg: 0.0,
            auto_center: false,
            resolution: 0.1,
            depth: None,
            feed: None,
            retract_height: None,
            tabs: None,
            flatten_arcs: false,
            arc_tolerance: 0.01,
        }
    }
}

/// Why [`adjust`] could not produce a file.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum AdjustError {
    #[error("the file is empty")]
    /// The text is empty or only whitespace.
    EmptyInput,
    /// A setting is not a finite number or is out of its range.
    #[error("{name} = {value} is not a valid setting")]
    InvalidOption {
        /// Name of the setting.
        name: &'static str,
        /// The value that was given.
        value: f64,
    },
    #[error("the adjusted program would contain an invalid number: {0}")]
    /// A coordinate would not be a finite number (e.g. from a huge scale factor).
    Invalid(#[from] NcError),
}

/// What the Adjuster detects when a file is loaded; GORDIX Studio fills its fields with these.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Detected {
    /// Deepest Z of cutting moves, as a positive number (0 when nothing cuts).
    pub depth: f64,
    /// Depth of one layer (difference between the two shallowest cutting depths).
    pub step_down: f64,
    /// `depth / step_down` rounded, at least 1; 12 when no depth was found (the page default).
    pub layers: u32,
    /// First feed of a move with XY travel (1200 if none).
    pub xy_feed: f64,
    /// First feed of a Z-only G1 move (400 if none).
    pub plunge_feed: f64,
    /// The file used G20 and was converted to millimetres.
    pub converted_from_inch: bool,
}

/// Axis-aligned 3D bounds (mm).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bounds3 {
    /// Smallest X, Y and Z.
    pub min: Point3,
    /// Largest X, Y and Z.
    pub max: Point3,
}

/// The numbers the Adjuster page shows next to the preview.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AdjustSummary {
    /// Offsets that were applied (the computed ones when `auto_center` is on).
    pub offset_x: f64,
    /// Y offset that was applied.
    pub offset_y: f64,
    /// Values detected in the input file.
    pub detected: Detected,
    /// XYZ bounds of every move in the output (None when it has no moves).
    pub bounds: Option<Bounds3>,
    /// Time of the output program.
    pub estimate: Estimate,
    /// Number of tabs added.
    pub tabs_added: usize,
}

/// Output of [`adjust_report`].
#[derive(Clone, Debug, PartialEq)]
pub struct Adjusted {
    /// The adjusted G-code and its diagnostics.
    pub output: JobOutput,
    /// The numbers the page shows next to the preview.
    pub summary: AdjustSummary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    G0,
    G1,
    G2,
    G3,
}

impl Kind {
    fn code(self) -> &'static str {
        match self {
            Kind::G0 => "G0",
            Kind::G1 => "G1",
            Kind::G2 => "G2",
            Kind::G3 => "G3",
        }
    }
    fn is_arc(self) -> bool {
        matches!(self, Kind::G2 | Kind::G3)
    }
}

/// A motion as the Adjuster handles it (`pathData` entries in the page).
#[derive(Clone, Copy, Debug)]
pub(crate) struct ASeg {
    pub kind: Kind,
    pub from: Point3,
    pub to: Point3,
    pub f: f64,
    /// Arc centre (absolute).
    pub center: Option<Point>,
    /// Write the arc with this R instead of I/J (arcs given with R in the input).
    pub r_word: Option<f64>,
    /// A move to the origin before the first or after the last cut; kept at X0 Y0.
    pub home: bool,
    pub is_tab: bool,
    pub has_z: bool,
    /// 0-based source line.
    pub line: usize,
    /// First output piece of its source line (carries the line's S word, comment and extra words).
    pub piece0: bool,
    pub s_word: Option<f64>,
}

impl ASeg {
    /// XY travel: arc length for arcs, chord length otherwise.
    fn xy_len(&self) -> f64 {
        if self.kind.is_arc()
            && let Some(g) = tabs::seg_geom(self)
        {
            return tabs::geom_len(&g);
        }
        self.from.xy().distance(self.to.xy())
    }
}

/// Default retract height the page uses for detection (`getRetractHeight`).
const PAGE_RETRACT: f64 = 3.0;

fn to_asegs(segments: &[Segment]) -> Vec<ASeg> {
    let first_machining = segments.iter().find(|s| s.motion != Motion::Rapid && s.has_xy).map(|s| s.line);
    let last_machining = segments.iter().rev().find(|s| s.motion != Motion::Rapid && s.has_xy).map(|s| s.line);
    segments
        .iter()
        .map(|s| {
            let kind = match s.motion {
                Motion::Rapid => Kind::G0,
                Motion::Linear => Kind::G1,
                Motion::ArcCw => Kind::G2,
                Motion::ArcCcw => Kind::G3,
            };
            let home = match (first_machining, last_machining) {
                (Some(a), Some(b)) => (s.line < a || s.line > b) && s.to.x.abs() < 1e-4 && s.to.y.abs() < 1e-4,
                _ => false,
            };
            ASeg {
                kind,
                from: s.from,
                to: s.to,
                f: s.feed.unwrap_or(1000.0),
                center: s.arc.map(|a| a.center),
                r_word: s.arc.filter(|a| !a.from_ij).and_then(|a| a.r_word),
                home,
                is_tab: false,
                has_z: s.has_z,
                line: s.line.saturating_sub(1),
                piece0: true,
                s_word: s.s_word,
            }
        })
        .collect()
}

fn apply_retract(segs: &mut [ASeg], h: f64) {
    for s in segs {
        if s.from.z > 0.0001 {
            s.from.z = h;
        }
        if s.to.z > 0.0001 {
            s.to.z = h;
        }
    }
}

/// Load-time detection (`Gcodetrans.html:1159-1212, 2420-2445`).
fn detect_segs(segs: &[ASeg], converted_from_inch: bool) -> Detected {
    let mut min_z: f64 = 0.0;
    for s in segs.iter().filter(|s| s.kind != Kind::G0 && !s.home) {
        min_z = min_z.min(s.to.z).min(s.from.z);
    }
    let depth = min_z.abs();
    let mut zs: Vec<f64> = segs
        .iter()
        .filter(|s| s.to.z < -0.001)
        .filter_map(|s| crate::fmt::js_to_fixed(s.to.z, 4).parse::<f64>().ok())
        .collect();
    zs.sort_by(|a, b| b.total_cmp(a));
    zs.dedup();
    let step_down = match zs.as_slice() {
        [a, b, ..] => (b - a).abs(),
        [a] => a.abs(),
        [] => 1.5,
    };
    let layers = if depth > 0.0 { ((depth / step_down).round().max(1.0)).min(u32::MAX as f64) as u32 } else { 12 };
    // Fixed: a full circle has no chord but does travel in XY, so arcs count by arc length.
    let xy_feed =
        segs.iter().find(|s| s.kind != Kind::G0 && !s.home && s.xy_len() > 1e-4 && s.f > 0.0).map_or(1200.0, |s| s.f);
    let plunge_feed = segs
        .iter()
        .find(|s| {
            s.kind == Kind::G1
                && !s.home
                && s.from.xy().distance(s.to.xy()) < 1e-4
                && (s.to.z - s.from.z).abs() > 1e-4
                && s.f > 0.0
        })
        .map_or(400.0, |s| s.f);
    Detected { depth, step_down, layers, xy_feed, plunge_feed, converted_from_inch }
}

/// What the Adjuster fills its depth, layer and feed fields with when the file is loaded.
pub fn detect(text: &str) -> Detected {
    let it = interp::interpret(text);
    let mut segs = to_asegs(&it.segments);
    apply_retract(&mut segs, PAGE_RETRACT);
    detect_segs(&segs, it.units_seen.contains(&beltcam_core::Units::Inch))
}

/// Adjusts a G-code file. See the [module documentation](self).
pub fn adjust(text: &str, opts: &AdjustOptions) -> Result<JobOutput, AdjustError> {
    adjust_report(text, opts).map(|a| a.output)
}

fn finite(name: &'static str, v: f64) -> Result<f64, AdjustError> {
    if v.is_finite() { Ok(v) } else { Err(AdjustError::InvalidOption { name, value: v }) }
}

fn positive(name: &'static str, v: f64) -> Result<f64, AdjustError> {
    if v.is_finite() && v > 0.0 { Ok(v) } else { Err(AdjustError::InvalidOption { name, value: v }) }
}

/// Settings after validation and clamping.
#[derive(Clone)]
pub(crate) struct Settings {
    pub sx: f64,
    pub sy: f64,
    pub cos: f64,
    pub sin: f64,
    pub ox: f64,
    pub oy: f64,
    pub resolution: f64,
    pub retract: Option<f64>,
    pub feed: Option<(f64, f64)>,
    pub flatten: bool,
    pub tol: f64,
}

impl Settings {
    fn apply(&self, p: Point3) -> Point3 {
        let x = (p.x * self.cos - p.y * self.sin) * self.sx + self.ox;
        let y = (p.x * self.sin + p.y * self.cos) * self.sy + self.oy;
        Point3::new(x, y, p.z)
    }
    fn apply_xy(&self, p: Point) -> Point {
        self.apply(Point3::new(p.x, p.y, 0.0)).xy()
    }
}

fn clamp_note(diags: &mut Diagnostics, name: &str, from: f64, to: f64) {
    if (from - to).abs() > 1e-12 {
        diags.push(
            Diagnostic::info(
                "gcode.adjust.clamped",
                format!("{name} {} is outside its range; {} is used", crate::fmt::js_num(from), crate::fmt::js_num(to)),
            )
            .arg("setting", name)
            .arg("from", crate::fmt::js_num(from))
            .arg("to", crate::fmt::js_num(to)),
        );
    }
}

/// Adjusts a G-code file and also returns the numbers the page shows.
pub fn adjust_report(text: &str, opts: &AdjustOptions) -> Result<Adjusted, AdjustError> {
    if text.trim().is_empty() {
        return Err(AdjustError::EmptyInput);
    }
    let mut diags = Diagnostics::new();
    let scale = finite("scale", opts.scale)?;
    if scale == 0.0 {
        return Err(AdjustError::InvalidOption { name: "scale", value: 0.0 });
    }
    let scale_y = match opts.scale_y {
        Some(v) if finite("scale_y", v)? == 0.0 => {
            return Err(AdjustError::InvalidOption { name: "scale_y", value: v });
        }
        Some(v) => v,
        None => scale,
    };
    let rot = finite("rotation_deg", opts.rotation_deg)?.to_radians();
    let resolution = finite("resolution", opts.resolution)?.max(0.0);
    let retract = match opts.retract_height {
        Some(h) => {
            let c = finite("retract_height", h)?.clamp(0.1, 5.0);
            clamp_note(&mut diags, "Retract height", h, c);
            Some(c)
        }
        None => None,
    };
    let feed = match &opts.feed {
        Some(f) => Some((positive("feed.xy", f.xy)?, positive("feed.z", f.z)?)),
        None => None,
    };
    let tol = if opts.arc_tolerance.is_finite() { opts.arc_tolerance.clamp(1e-4, 10.0) } else { 0.01 };
    let uniform = (scale - scale_y).abs() < 1e-12;
    let mut st = Settings {
        sx: scale,
        sy: scale_y,
        cos: rot.cos(),
        sin: rot.sin(),
        ox: finite("offset_x", opts.offset_x)?,
        oy: finite("offset_y", opts.offset_y)?,
        resolution,
        retract,
        feed,
        flatten: opts.flatten_arcs || !uniform,
        tol,
    };

    let mut it = interp::interpret(text);
    let lines: Vec<&str> = interp::lines(text).collect();
    let converted_from_inch = it.units_seen.contains(&beltcam_core::Units::Inch);
    diags.extend(std::mem::take(&mut it.diagnostics));
    if converted_from_inch {
        diags.push(Diagnostic::info("gcode.adjust.converted_to_mm", "G-code converted to metric (G21)"));
    }
    if it.codes_seen.contains_key("G91") {
        diags.push(Diagnostic::info(
            "gcode.adjust.converted_to_absolute",
            "Relative (G91) moves were converted to absolute (G90) coordinates",
        ));
    }

    let mut segs = to_asegs(&it.segments);
    // Detection as on the page (with its default retract height, which does not change it).
    let mut probe = segs.clone();
    apply_retract(&mut probe, PAGE_RETRACT);
    let detected = detect_segs(&probe, converted_from_inch);
    drop(probe);
    if let Some(h) = retract {
        apply_retract(&mut segs, h);
    }

    // Contour line ranges, from the file as read (`generateGcode`, Gcodetrans.html:2194-2211).
    let ranges = contour_ranges(&segs);

    // 1. Depth.
    let mut relayered = false;
    if let Some(d) = &opts.depth {
        let target = finite("depth.target_depth", d.target_depth)?;
        let layers = d.layers.clamp(1, 1000);
        clamp_note(&mut diags, "Layers", d.layers as f64, layers as f64);
        if target > 30.0 {
            diags.push(
                Diagnostic::warning(
                    "gcode.adjust.depth_over_limit",
                    format!("New depth {} mm is deeper than the GORDIX's 30 mm", crate::fmt::js_num(target)),
                )
                .arg("depth", crate::fmt::js_num(target)),
            );
        }
        if detected.depth > 0.0001 && target > 0.0001 {
            let (out, merged) = relayer(segs, target, layers);
            segs = out;
            relayered = true;
            if merged > 0 {
                diags.push(
                    Diagnostic::info(
                        "gcode.adjust.passes_merged",
                        format!(
                            "{merged} repeated pass(es) of the same contour were replaced by the new layers instead of each being cut to the new depth"
                        ),
                    )
                    .arg("count", merged),
                );
            }
        }
    }

    // 2. Feeds (`applyFeedrateAdjustment`).
    if let Some((fxy, fz)) = feed {
        for s in segs.iter_mut().filter(|s| s.kind != Kind::G0) {
            if s.xy_len() > 1e-4 {
                s.f = fxy;
            } else if (s.to.z - s.from.z).abs() > 1e-4 {
                s.f = fz;
            }
        }
    }

    // 3. Auto Center (fixed: measured after rotation and scale, including arc extents).
    if opts.auto_center {
        let probe = Settings { ox: 0.0, oy: 0.0, ..st.clone() };
        if let Some(c) = cut_center(&segs, &probe) {
            let round2 = |v: f64| crate::fmt::js_to_fixed(-v, 2).parse::<f64>().unwrap_or(0.0);
            st.ox = round2(c.x);
            st.oy = round2(c.y);
        }
    }

    // Flatten arcs when they cannot stay arcs.
    if st.flatten {
        segs = flatten_arcs(segs, st.tol / st.sx.abs().max(st.sy.abs()).max(1e-9));
    }

    // Transform (`transformPathData`).
    let r_scale = st.sx.abs();
    for (idx, s) in segs.iter_mut().enumerate() {
        let first_home = idx == 0 && s.from.x.abs() < 1e-4 && s.from.y.abs() < 1e-4;
        let keep = |p: Point3| Point3::new(0.0, 0.0, p.z);
        s.from = if s.home || first_home { keep(s.from) } else { st.apply(s.from) };
        s.to = if s.home { keep(s.to) } else { st.apply(s.to) };
        if let Some(c) = s.center {
            s.center = Some(st.apply_xy(c));
        }
        if let Some(r) = s.r_word {
            s.r_word = Some(r * r_scale);
        }
    }

    // 4. Tabs.
    let mut tabs_added = 0;
    if let Some(t) = &opts.tabs {
        let w = finite("tabs.width", t.width)?;
        let h = finite("tabs.height", t.height)?;
        let (wc, hc) = (w.clamp(3.0, 8.0), h.clamp(2.0, 6.0));
        clamp_note(&mut diags, "Tab width", w, wc);
        clamp_note(&mut diags, "Tab height", h, hc);
        let plunge = detect_segs(&segs, false).plunge_feed;
        let res = tabs::apply_tabs(segs, wc, hc, plunge);
        segs = res.segs;
        tabs_added = res.tab_count;
        for d in res.warnings {
            diags.push(d);
        }
    }

    // 5. Write.
    let out_lines = compile::write_program(&lines, &it.segments, &ranges, segs, &st, relayered, &mut diags)?;
    let mut w = Writer::default();
    for l in &out_lines {
        w.raw(l);
    }
    let gcode = w.finish()?;

    let parsed = crate::parse(&gcode);
    let bounds = bounds3(&parsed.toolpath);
    let estimate = estimate_parsed(&parsed, &beltcam_core::machine::MachineLimits::default());
    Ok(Adjusted {
        output: JobOutput { gcode, diagnostics: diags },
        summary: AdjustSummary { offset_x: st.ox, offset_y: st.oy, detected, bounds, estimate, tabs_added },
    })
}

fn bounds3(tp: &beltcam_core::Toolpath) -> Option<Bounds3> {
    let mut it = tp.moves.iter().flat_map(|m| [m.from, m.to]);
    let first = it.next()?;
    let (mut lo, mut hi) = (first, first);
    for p in it {
        lo = Point3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
        hi = Point3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
    }
    Some(Bounds3 { min: lo, max: hi })
}

/// Inclusive 0-based line ranges of each run of cutting segments.
pub(crate) fn contour_ranges(segs: &[ASeg]) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut open = false;
    for s in segs {
        let is_cut = (s.from.z < -0.001 || s.to.z < -0.001) && s.kind != Kind::G0;
        if is_cut {
            match out.last_mut() {
                Some(r) if open => {
                    r.0 = r.0.min(s.line);
                    r.1 = r.1.max(s.line);
                }
                _ => {
                    out.push((s.line, s.line));
                    open = true;
                }
            }
        } else {
            open = false;
        }
    }
    out
}

/// Centre of the cutting geometry after rotation and scale (`centerBtn`, Gcodetrans.html:2522-2552).
fn cut_center(segs: &[ASeg], st: &Settings) -> Option<Point> {
    let mut b = beltcam_core::Bounds::EMPTY;
    let add = |s: &ASeg, b: &mut beltcam_core::Bounds| {
        b.include(st.apply_xy(s.from.xy()));
        b.include(st.apply_xy(s.to.xy()));
        if let (true, Some(c)) = (s.kind.is_arc(), s.center) {
            let sw = crate::arc::sweep(c, s.from.xy(), s.to.xy(), s.kind == Kind::G2);
            for (p, _) in crate::arc::flatten(c, (s.from.xy(), 0.0), (s.to.xy(), 0.0), sw, 0.01, 1024) {
                b.include(st.apply_xy(p));
            }
        }
    };
    for s in segs.iter().filter(|s| s.kind != Kind::G0) {
        add(s, &mut b);
    }
    if b.is_empty() {
        for s in segs {
            add(s, &mut b);
        }
    }
    if b.is_empty() { None } else { Some(b.center()) }
}

/// Replaces arcs by G1 chords (first chord keeps the line's S word and comment).
fn flatten_arcs(segs: Vec<ASeg>, tol: f64) -> Vec<ASeg> {
    let mut out = Vec::with_capacity(segs.len());
    for s in segs {
        match (s.kind.is_arc(), s.center) {
            (true, Some(c)) => {
                let sw = crate::arc::sweep(c, s.from.xy(), s.to.xy(), s.kind == Kind::G2);
                let mut prev = s.from;
                let mut first = true;
                for (p, z) in crate::arc::flatten(c, (s.from.xy(), s.from.z), (s.to.xy(), s.to.z), sw, tol, 1024) {
                    let to = Point3::new(p.x, p.y, z);
                    out.push(ASeg {
                        kind: Kind::G1,
                        from: prev,
                        to,
                        center: None,
                        r_word: None,
                        has_z: first && s.has_z,
                        piece0: first && s.piece0,
                        ..s
                    });
                    prev = to;
                    first = false;
                }
            }
            _ => out.push(s),
        }
    }
    out
}

/// `applyThicknessAdjustment` (`Gcodetrans.html:1215-1316`), with two fixes: open contours
/// alternate direction from layer to layer instead of plunging at the far end and cutting
/// straight back, and a pass that repeats the previous contour at another depth (separate
/// passes with a retract between them) is merged into the new layers rather than re-cut to
/// the full depth again. Returns the new segments and the number of merged passes.
fn relayer(path: Vec<ASeg>, target: f64, layers: u32) -> (Vec<ASeg>, usize) {
    let stepdown = target / layers as f64;
    // Blocks of rapid / contour segments.
    let mut blocks: Vec<(bool, Vec<ASeg>)> = vec![(false, Vec::new())];
    for s in path {
        let is_cut = (s.from.z < -0.001 || s.to.z < -0.001) && s.kind != Kind::G0;
        let need_new = blocks.last().is_none_or(|b| b.0 != is_cut);
        if need_new {
            blocks.push((is_cut, Vec::new()));
        }
        if let Some(b) = blocks.last_mut() {
            b.1.push(s);
        }
    }
    let mut new_zs = Vec::new();
    let mut current = stepdown;
    while current < target - 1e-4 && new_zs.len() < 1000 {
        new_zs.push(-current);
        current += stepdown;
    }
    new_zs.push(-target);

    let mut out = Vec::new();
    let mut merged = 0;
    let mut last_sig: Option<Vec<Point>> = None;
    for (is_contour, segs) in blocks {
        if !is_contour || segs.is_empty() {
            out.extend(segs);
            continue;
        }
        let mut zs: Vec<f64> = segs
            .iter()
            .filter(|s| s.to.z < -0.001)
            .filter_map(|s| crate::fmt::js_to_fixed(s.to.z, 4).parse::<f64>().ok())
            .collect();
        zs.sort_by(|a, b| b.total_cmp(a));
        zs.dedup();
        let Some(&first_z) = zs.first() else {
            out.extend(segs);
            continue;
        };
        let profile: Vec<ASeg> =
            segs.iter().take_while(|s| !(s.to.z < first_z - 0.01 || s.to.z > -0.001)).copied().collect();
        let Some(p0) = profile.first().copied() else {
            out.extend(segs);
            continue;
        };
        let sig: Vec<Point> = std::iter::once(p0.from.xy()).chain(profile.iter().map(|s| s.to.xy())).collect();
        if let Some(prev) = &last_sig
            && prev.len() == sig.len()
            && prev.iter().zip(&sig).all(|(a, b)| a.approx_eq(*b, 0.01))
        {
            merged += 1;
            continue;
        }
        last_sig = Some(sig);

        let closed = profile.last().is_some_and(|l| l.to.xy().approx_eq(p0.from.xy(), 0.01));
        let mut prev_z = p0.from.z;
        let cut: &[ASeg] = profile.get(1..).unwrap_or(&[]);
        for (layer, &tz) in new_zs.iter().enumerate() {
            let reverse = !closed && layer % 2 == 1;
            if !reverse {
                for (i, orig) in profile.iter().enumerate() {
                    let mut s = ASeg { has_z: true, ..*orig };
                    if i == 0 {
                        s.from.z = prev_z;
                        s.to.z = tz;
                        if layer > 0 && !closed {
                            // Coming back along the open path: plunge where the tool is.
                            s.from = Point3::new(p0.from.x, p0.from.y, prev_z);
                        }
                    } else {
                        s.from.z = tz;
                        s.to.z = tz;
                    }
                    out.push(s);
                }
            } else {
                let end = cut.last().map_or(p0.to, |s| s.to);
                out.push(ASeg {
                    kind: Kind::G1,
                    from: Point3::new(end.x, end.y, prev_z),
                    to: Point3::new(end.x, end.y, tz),
                    center: None,
                    r_word: None,
                    has_z: true,
                    ..p0
                });
                for orig in cut.iter().rev() {
                    let kind = match orig.kind {
                        Kind::G2 => Kind::G3,
                        Kind::G3 => Kind::G2,
                        k => k,
                    };
                    out.push(ASeg {
                        kind,
                        from: Point3::new(orig.to.x, orig.to.y, tz),
                        to: Point3::new(orig.from.x, orig.from.y, tz),
                        has_z: true,
                        ..*orig
                    });
                }
                // A ramp entry travelled in XY: go back over it too, so the next layer starts
                // where its entry move starts.
                if p0.from.xy().distance(p0.to.xy()) > 1e-4 {
                    out.push(ASeg {
                        kind: Kind::G1,
                        from: Point3::new(p0.to.x, p0.to.y, tz),
                        to: Point3::new(p0.from.x, p0.from.y, tz),
                        center: None,
                        r_word: None,
                        has_z: true,
                        piece0: false,
                        ..p0
                    });
                }
            }
            prev_z = tz;
        }
        if let Some(last) = segs.last()
            && last.to.z > -0.001
        {
            let mut lift = ASeg { has_z: true, ..*last };
            lift.from.z = prev_z;
            out.push(lift);
        }
    }
    (out, merged)
}

#[cfg(test)]
mod tests;
