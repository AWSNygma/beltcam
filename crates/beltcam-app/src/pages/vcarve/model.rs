//! What the V-Carve page works on: the settings, the loaded file and its parts, and turning
//! them into a [`Plan`] with `beltcam-vcarve`. No UI code here.

use beltcam_core::{Bounds, Drawing, Path, Placement, Point, Transform, Units};
use beltcam_import::image::GrayImage;
use beltcam_import::{FileFormat, ImportOptions, TraceOptions, TraceScale, raster};
use beltcam_vcarve::{
    CarveRegion, Motion, Plan, ReliefJob, ReliefMode, Tool, VCarveError, VCarveJob, VCarveMode, plan_relief,
    plan_vcarve,
};
use serde::{Deserialize, Serialize};

/// Distance (mm) within which the ends of open paths are joined when "Join open paths" is on.
pub const JOIN_TOL: f64 = 0.01;

/// What the page makes. GORDIX Studio had two exclusive checkboxes ("Line V-Carve",
/// "Grayscale Relief"); unchecked both meant the medial-axis V-carve.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Method {
    #[default]
    VCarve,
    Line,
    Relief,
}

/// Every setting on the page. Defaults are the crates' defaults (GORDIX Studio's values).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub method: Method,
    pub tool: Tool,
    pub depth: f64,
    pub resolution: f64,
    /// "Simplification" (medial-axis V-carve only).
    pub smoothing: f64,
    pub feed: f64,
    pub plunge_feed: f64,
    pub safe_z: f64,
    pub region: CarveRegion,
    pub flat_bottom: bool,
    pub relief_mode: ReliefMode,
    /// Relief pass direction in degrees (0, 45, 90 or 135).
    pub pass_angle: f64,
    pub stepover: f64,
    /// Relief: height follows the image's aspect ratio.
    pub keep_aspect: bool,
    pub relief_height: f64,
    /// Where the centre of the drawing or image goes (work coordinates, mm).
    pub center_x: f64,
    pub center_y: f64,
    /// Bitmaps: width of the image on the material (mm), for tracing and relief.
    pub image_width: f64,
    pub threshold: u8,
    pub trace_smoothing: u8,
    pub join_open: bool,
    /// DXF files without `$INSUNITS`.
    pub dxf_units: Units,
}

impl Default for Settings {
    fn default() -> Self {
        let v = VCarveJob::default();
        let r = ReliefJob::default();
        let tr = TraceOptions::default();
        let image_width = match tr.scale {
            TraceScale::TargetWidth(w) => w,
            TraceScale::MmPerPixel(_) => 100.0,
        };
        Self {
            method: Method::VCarve,
            tool: v.tool,
            depth: v.depth,
            resolution: v.resolution,
            smoothing: v.smoothing,
            feed: v.feed,
            plunge_feed: v.plunge_feed,
            safe_z: v.safe_z,
            region: v.region,
            flat_bottom: v.flat_bottom,
            relief_mode: r.mode,
            pass_angle: r.angle_deg,
            stepover: r.stepover,
            keep_aspect: r.height.is_none(),
            relief_height: 50.0,
            center_x: r.center.x,
            center_y: r.center.y,
            image_width,
            threshold: tr.threshold,
            trace_smoothing: tr.smoothing,
            join_open: true,
            dxf_units: beltcam_import::DxfOptions::default().assume_units,
        }
    }
}

impl Settings {
    pub fn motion(&self) -> Motion {
        Motion { feed: self.feed, plunge_feed: self.plunge_feed, safe_z: self.safe_z }
    }

    pub fn import_options(&self) -> ImportOptions {
        let mut o = ImportOptions::default();
        o.dxf.assume_units = self.dxf_units;
        o.trace.threshold = self.threshold;
        o.trace.smoothing = self.trace_smoothing;
        o.trace.scale = TraceScale::TargetWidth(self.image_width);
        o
    }

    /// The settings that change the toolpath geometry (feeds and safe Z only rewrite the
    /// G-code; import settings re-import the file instead).
    pub fn plan_key(&self) -> Settings {
        let d = Settings::default();
        Settings {
            feed: d.feed,
            plunge_feed: d.plunge_feed,
            safe_z: d.safe_z,
            threshold: d.threshold,
            trace_smoothing: d.trace_smoothing,
            join_open: d.join_open,
            dxf_units: d.dxf_units,
            ..self.clone()
        }
    }

    pub fn center(&self) -> Point {
        Point::new(self.center_x, self.center_y)
    }

    /// Relief image size on the material (mm).
    pub fn relief_size(&self, img: &GrayImage) -> (f64, f64) {
        let w = self.image_width;
        let h = if self.keep_aspect {
            f64::from(img.height()) * w / f64::from(img.width().max(1))
        } else {
            self.relief_height
        };
        (w, h)
    }
}

/// One outline of the drawing, as listed on the page.
#[derive(Clone, Debug)]
pub struct Part {
    /// 1-based number shown in the list (largest area first, as GORDIX Studio numbers them).
    pub id: usize,
    /// In the file's coordinates, at true size.
    pub path: Path,
    pub visible: bool,
    pub selected: bool,
}

/// A file opened on the page.
#[derive(Clone, Debug, Default)]
pub struct Loaded {
    pub name: String,
    pub bytes: Vec<u8>,
    pub format: Option<FileFormat>,
    /// Greyscale image, for bitmaps.
    pub image: Option<GrayImage>,
    /// As imported (or traced), true size, file coordinates, before joining.
    pub drawing: Drawing,
    pub error: Option<String>,
    /// Import settings the parts were made with.
    pub import_opts: ImportOptions,
    pub join_open: bool,
    pub joins: usize,
    pub parts: Vec<Part>,
    /// Bounds of all parts in file coordinates: the reference for centring and scaling.
    pub reference: Bounds,
    /// Uniform scale of the drawing (1 = true size), set through the group size fields.
    pub scale: f64,
}

impl Loaded {
    pub fn open(name: &str, bytes: Vec<u8>, settings: &Settings) -> Loaded {
        let format = beltcam_import::detect_format(name, &bytes);
        let mut l = Loaded { name: name.to_string(), format, scale: 1.0, ..Default::default() };
        let opts = settings.import_options();
        if format == Some(FileFormat::Raster) {
            match raster::load(&bytes) {
                Ok(img) => l.image = Some(img),
                Err(e) => l.error = Some(e.to_string()),
            }
        }
        l.bytes = bytes;
        if l.image.is_none() && l.error.is_none() {
            match beltcam_import::import_auto(name, &l.bytes, &opts) {
                Ok(d) => l.drawing = d,
                Err(e) => l.error = Some(e.to_string()),
            }
        }
        l.import_opts = opts;
        l.join_open = settings.join_open;
        if l.image.is_some() {
            l.retrace(settings);
        } else {
            l.rebuild_parts();
        }
        l
    }

    pub fn is_raster(&self) -> bool {
        self.image.is_some()
    }

    /// True when the import settings that apply to this file differ from the ones used.
    pub fn needs_reimport(&self, settings: &Settings) -> bool {
        let o = settings.import_options();
        if self.is_raster() {
            o.trace != self.import_opts.trace
        } else {
            self.error.is_none()
                && (settings.join_open != self.join_open
                    || (self.format == Some(FileFormat::Dxf) && o.dxf != self.import_opts.dxf))
        }
    }

    /// Re-imports with new settings (re-traces a bitmap), keeping the image.
    pub fn reimport(&mut self, settings: &Settings) {
        if self.is_raster() {
            self.retrace(settings);
            return;
        }
        let opts = settings.import_options();
        match beltcam_import::import_auto(&self.name, &self.bytes, &opts) {
            Ok(d) => self.drawing = d,
            Err(e) => self.error = Some(e.to_string()),
        }
        self.import_opts = opts;
        self.join_open = settings.join_open;
        self.rebuild_parts();
    }

    fn retrace(&mut self, settings: &Settings) {
        let Some(img) = &self.image else { return };
        let opts = settings.import_options();
        self.drawing = raster::trace(img, &opts.trace);
        self.import_opts = opts;
        self.join_open = settings.join_open;
        self.rebuild_parts();
    }

    /// Parts from the drawing, largest area first, all visible and selected.
    fn rebuild_parts(&mut self) {
        let mut d = self.drawing.clone();
        self.joins = if self.join_open && !self.is_raster() { d.join_open_paths(JOIN_TOL) } else { 0 };
        let mut paths: Vec<Path> = d.paths.into_iter().map(|p| p.path).filter(|p| p.len() >= 2).collect();
        paths.sort_by(|a, b| b.area().total_cmp(&a.area()));
        self.reference = beltcam_core::geom::bounds_of(paths.iter());
        self.parts = paths
            .into_iter()
            .enumerate()
            .map(|(i, path)| Part { id: i + 1, path, visible: true, selected: true })
            .collect();
        self.scale = 1.0;
    }

    /// File coordinates to work coordinates: centred on `center`, scaled by `scale`.
    pub fn transform(&self, center: Point) -> Transform {
        Placement { scale: self.scale, center, ..Default::default() }.transform_for(&self.reference)
    }

    pub fn placed(&self, i: usize, xf: &Transform) -> Path {
        self.parts[i].path.transformed(xf)
    }

    /// Bounds of the selected visible parts in file coordinates.
    pub fn selected_bounds(&self) -> Bounds {
        beltcam_core::geom::bounds_of(self.parts.iter().filter(|p| p.visible && p.selected).map(|p| &p.path))
    }

    pub fn any_selected(&self) -> bool {
        self.parts.iter().any(|p| p.visible && p.selected)
    }

    /// GORDIX Studio's "Select All / Invert": all visible parts selected → none, else all.
    pub fn select_all_or_none(&mut self) {
        let all = self.parts.iter().filter(|p| p.visible).all(|p| p.selected);
        for p in self.parts.iter_mut().filter(|p| p.visible) {
            p.selected = !all;
        }
    }

    /// Selection and visibility, to tell when they changed.
    pub fn flags(&self) -> Vec<(bool, bool)> {
        self.parts.iter().map(|p| (p.visible, p.selected)).collect()
    }
}

/// Nesting of the visible closed parts: (parent, level). Level 1 = not inside any other part,
/// 2 = inside a level-1 part, ... Hidden and open parts have no parent and level 0.
/// Same rule as `beltcam-vcarve` (smallest larger outline containing the first point).
pub fn nesting(parts: &[Part]) -> (Vec<Option<usize>>, Vec<usize>) {
    let usable = |p: &Part| p.visible && p.path.closed && p.path.len() >= 3;
    let areas: Vec<f64> = parts.iter().map(|p| p.path.area()).collect();
    let parents: Vec<Option<usize>> = (0..parts.len())
        .map(|a| {
            if !usable(&parts[a]) {
                return None;
            }
            let pt = parts[a].path.points[0];
            (0..parts.len())
                .filter(|&b| b != a && usable(&parts[b]) && areas[b] > areas[a] && parts[b].path.contains(pt))
                .min_by(|&x, &y| areas[x].total_cmp(&areas[y]))
        })
        .collect();
    let levels = (0..parts.len())
        .map(|i| {
            if !usable(&parts[i]) {
                return 0;
            }
            let mut d = 1;
            let mut cur = parents[i];
            while let Some(p) = cur {
                d += 1;
                cur = parents[p];
                if d > parts.len() {
                    break;
                }
            }
            d
        })
        .collect();
    (parents, levels)
}

/// Whether a nesting level is carved in the given region (level 0 never is).
pub fn is_carved(region: CarveRegion, level: usize) -> bool {
    level > 0
        && match region {
            CarveRegion::Even => level % 2 == 0,
            CarveRegion::Odd => level % 2 == 1,
        }
}

/// Indices in list order: each part followed by the parts inside it, largest first
/// (GORDIX Studio's `getHierarchicalPartOrder`).
pub fn list_order(parents: &[Option<usize>]) -> Vec<usize> {
    fn visit(i: usize, parents: &[Option<usize>], out: &mut Vec<usize>) {
        out.push(i);
        for c in (0..parents.len()).filter(|&c| parents[c] == Some(i)) {
            visit(c, parents, out);
        }
    }
    let mut out = Vec::with_capacity(parents.len());
    for i in (0..parents.len()).filter(|&i| parents[i].is_none()) {
        visit(i, parents, &mut out);
    }
    out
}

/// Makes the plan for the current settings.
pub fn plan(l: &Loaded, s: &Settings) -> Result<Plan, VCarveError> {
    let motion = s.motion();
    if s.method == Method::Relief {
        let Some(img) = &l.image else { return Err(VCarveError::EmptyImage) };
        let (width, height) = s.relief_size(img);
        let job = ReliefJob {
            tool: s.tool,
            depth: s.depth,
            resolution: s.resolution,
            stepover: s.stepover,
            angle_deg: s.pass_angle,
            mode: s.relief_mode,
            width,
            height: Some(height),
            center: s.center(),
            feed: motion.feed,
            plunge_feed: motion.plunge_feed,
            safe_z: motion.safe_z,
        };
        return plan_relief(img, &job);
    }
    let xf = l.transform(s.center());
    let mut job = VCarveJob {
        mode: VCarveMode::Line,
        tool: s.tool,
        depth: s.depth,
        resolution: s.resolution,
        feed: motion.feed,
        plunge_feed: motion.plunge_feed,
        safe_z: motion.safe_z,
        region: s.region,
        smoothing: s.smoothing,
        flat_bottom: s.flat_bottom,
    };
    let paths: Vec<Path> = if s.method == Method::Line {
        (0..l.parts.len()).filter(|&i| l.parts[i].visible && l.parts[i].selected).map(|i| l.placed(i, &xf)).collect()
    } else {
        job.mode = VCarveMode::MedialAxis;
        // The page decides which areas are carved from the nesting of all visible parts (as
        // the list shows it), so a selected part keeps its level when its parent is not
        // selected. Each carved area goes to the crate as its outline plus its direct
        // uncarved children; within that set every carved outline is at an odd level.
        job.region = CarveRegion::Odd;
        let (parents, levels) = nesting(&l.parts);
        let mut v = Vec::new();
        for i in 0..l.parts.len() {
            if !(l.parts[i].selected && is_carved(s.region, levels[i])) {
                continue;
            }
            v.push(l.placed(i, &xf));
            for c in 0..l.parts.len() {
                if parents[c] == Some(i) && !is_carved(s.region, levels[c]) {
                    v.push(l.placed(c, &xf));
                }
            }
        }
        if v.is_empty() {
            return Err(if l.any_selected() { VCarveError::NothingToCarve } else { VCarveError::NoPaths });
        }
        // Selected open paths cannot be carved; the crate reports them.
        v.extend(
            (0..l.parts.len())
                .filter(|&i| l.parts[i].visible && l.parts[i].selected && !l.parts[i].path.closed)
                .map(|i| l.placed(i, &xf)),
        );
        v
    };
    if paths.is_empty() {
        return Err(VCarveError::NoPaths);
    }
    plan_vcarve(&paths, &job)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Path {
        Path::closed(vec![Point::new(x0, y0), Point::new(x1, y0), Point::new(x1, y1), Point::new(x0, y1)])
    }

    fn part(id: usize, path: Path) -> Part {
        Part { id, path, visible: true, selected: true }
    }

    #[test]
    fn nesting_and_order() {
        let parts = vec![
            part(1, rect(0., 0., 100., 100.)),
            part(2, rect(200., 0., 260., 50.)),
            part(3, rect(10., 10., 50., 50.)),
            part(4, rect(20., 20., 30., 30.)),
        ];
        let (parents, levels) = nesting(&parts);
        assert_eq!(parents, vec![None, None, Some(0), Some(2)]);
        assert_eq!(levels, vec![1, 1, 2, 3]);
        assert_eq!(list_order(&parents), vec![0, 2, 3, 1]);
        assert!(is_carved(CarveRegion::Even, 2) && !is_carved(CarveRegion::Even, 3));
        assert!(!is_carved(CarveRegion::Odd, 0));
    }
}
