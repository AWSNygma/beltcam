//! Grayscale relief: raster passes over an image with the depth taken from its brightness
//! (`calculateReliefToolpaths`, `vc.html:1907-2067`).

use beltcam_core::{Diagnostic, Diagnostics, Point, Point3};
use image::GrayImage;
use serde::{Deserialize, Serialize};

use crate::VCarveError;
use crate::plan::{Motion, Plan, Sp, clean_path};
use crate::tool::{MIN_STEPOVER, Tool, ToolKind};
use crate::vcarve::{effective_depth, sanitize_resolution};

/// Which brightness is cut deep (`vcarve-layer-select` in relief mode, `vc.html:1840-1849`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ReliefMode {
    /// Black is cut to the full depth, white stays at the surface ("Intaglio").
    #[default]
    Intaglio,
    /// White is cut to the full depth, black stays at the surface ("Relief").
    Relief,
}

/// Largest number of sample points (times tool-neighbourhood samples) a relief job may take.
pub const MAX_RELIEF_WORK: f64 = 2.0e9;

/// Settings of a grayscale relief job. Defaults are GORDIX Studio's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReliefJob {
    /// The cutter. A ball nose is kept out of features narrower than itself (drop-cutter
    /// compensation), as is a flat end mill; a V-bit follows the depth map directly.
    pub tool: Tool,
    /// Depth of black (intaglio) or white (relief) in mm. A V-bit is limited to its cone.
    pub depth: f64,
    /// Distance between samples along a pass (mm); 0 or invalid becomes 0.2, minimum 0.05.
    pub resolution: f64,
    /// Distance between passes (GORDIX Studio's "Fineness", mm). Outside 0.10..0.9 × diameter
    /// it is replaced by 0.3 × diameter, as GORDIX Studio does.
    pub stepover: f64,
    /// Pass direction in degrees: 0 = along X, 90 = along Y, anything else diagonal.
    pub angle_deg: f64,
    /// Intaglio or relief.
    pub mode: ReliefMode,
    /// Width of the image on the material (mm).
    pub width: f64,
    /// Height of the image on the material (mm); `None` keeps the image's aspect ratio.
    pub height: Option<f64>,
    /// Where the centre of the image goes (work coordinates, mm).
    pub center: Point,
    /// Cutting feed (mm/min).
    pub feed: f64,
    /// Feed for moves down into the material (mm/min).
    pub plunge_feed: f64,
    /// Height for rapid moves (mm).
    pub safe_z: f64,
}

impl Default for ReliefJob {
    fn default() -> Self {
        Self {
            tool: Tool::default(),
            depth: 3.0,
            resolution: 0.2,
            stepover: 1.8,
            angle_deg: 0.0,
            mode: ReliefMode::Intaglio,
            width: 100.0,
            height: None,
            center: Point::ZERO,
            feed: 1000.0,
            plunge_feed: 300.0,
            safe_z: 1.0,
        }
    }
}

struct Sampler<'a> {
    img: &'a GrayImage,
    mm_w: f64,
    mm_h: f64,
    mode: ReliefMode,
    depth: f64,
    /// (dx, dy, lift) of the tool neighbourhood; empty = no compensation.
    nb: Vec<(f64, f64, f64)>,
}

impl Sampler<'_> {
    /// Grey value 0..255 under a point (mm from the image's lower-left corner). Outside the
    /// image it is white, as in GORDIX Studio. Points on the bottom and right edges read the last
    /// row/column (GORDIX Studio read one past the image there and got white).
    fn gray(&self, x: f64, y: f64) -> f64 {
        let (w, h) = (self.img.width() as f64, self.img.height() as f64);
        let fx = ((x / self.mm_w) * w).floor();
        let fy = (((self.mm_h - y) / self.mm_h) * h).floor();
        let in_area = (0.0..=self.mm_w).contains(&x) && (0.0..=self.mm_h).contains(&y);
        let (fx, fy) = if in_area { (fx.clamp(0.0, w - 1.0), fy.clamp(0.0, h - 1.0)) } else { (fx, fy) };
        if !(fx >= 0.0 && fx < w && fy >= 0.0 && fy < h) {
            return 255.0;
        }
        f64::from(self.img.get_pixel(fx as u32, fy as u32).0[0])
    }

    fn raw_z(&self, gray: f64) -> f64 {
        let norm = gray / 255.0;
        match self.mode {
            ReliefMode::Intaglio => -self.depth * (1.0 - norm),
            ReliefMode::Relief => -self.depth * norm,
        }
    }

    /// Tool-tip Z at a point, lifted so the tool does not cut into higher neighbours
    /// (`getCompensatedZ`, `vc.html:1955-1992`).
    fn z(&self, x: f64, y: f64) -> f64 {
        let base = self.raw_z(self.gray(x, y));
        if self.nb.is_empty() {
            return base;
        }
        let mut max_z = base;
        for &(dx, dy, lift) in &self.nb {
            let c = self.raw_z(self.gray(x + dx, y + dy)) - lift;
            if c > max_z {
                max_z = c;
            }
        }
        max_z.min(0.0).max(-self.depth)
    }
}

/// Neighbourhood offsets of the tool (`vc.html:1965-1982`): a grid of 4..8 steps per radius;
/// the lift is the height of the ball surface above the tip there (0 for a flat end mill).
fn neighbourhood(tool: &Tool, res: f64) -> Vec<(f64, f64, f64)> {
    let r = tool.radius();
    if tool.kind == ToolKind::VBit || r <= 0.05 {
        return Vec::new();
    }
    let steps = (r / res.max(0.2)).ceil().clamp(4.0, 8.0) as i32;
    let step = r / f64::from(steps);
    let mut out = Vec::new();
    for dx in -steps..=steps {
        for dy in -steps..=steps {
            if dx == 0 && dy == 0 {
                continue;
            }
            let (rx, ry) = (f64::from(dx) * step, f64::from(dy) * step);
            let d2 = rx * rx + ry * ry;
            if d2 <= r * r {
                let lift = if tool.kind == ToolKind::BallNose { r - (r * r - d2).max(0.0).sqrt() } else { 0.0 };
                out.push((rx, ry, lift));
            }
        }
    }
    out
}

/// Plans a relief job without writing G-code. See [`crate::relief`].
pub fn plan_relief(img: &GrayImage, job: &ReliefJob) -> Result<Plan, VCarveError> {
    if img.width() == 0 || img.height() == 0 {
        return Err(VCarveError::EmptyImage);
    }
    let motion = Motion { feed: job.feed, plunge_feed: job.plunge_feed, safe_z: job.safe_z };
    motion.validate()?;
    let mut diags = Diagnostics::new();
    let depth = effective_depth(&job.tool, job.depth, &mut diags)?;
    let res = sanitize_resolution(job.resolution, &mut diags);
    let mm_w = job.width;
    let mm_h = job.height.unwrap_or(f64::from(img.height()) * (job.width / f64::from(img.width())));
    if !(mm_w.is_finite() && mm_w > 0.0 && mm_h.is_finite() && mm_h > 0.0) {
        return Err(VCarveError::BadSize { width: mm_w, height: mm_h });
    }
    if !(job.center.is_finite() && job.angle_deg.is_finite()) {
        return Err(VCarveError::NonFinite);
    }
    if let Some(v) = [job.center.x, job.center.y].into_iter().find(|v| v.abs() > crate::vcarve::MAX_COORD) {
        return Err(VCarveError::OutOfRange(v));
    }
    let (lo, hi) = job.tool.stepover_range();
    let stepover = if job.stepover.is_finite() && (lo..=hi).contains(&job.stepover) {
        job.stepover
    } else {
        let s = job.tool.default_stepover().max(MIN_STEPOVER);
        diags.push(
            Diagnostic::warning(
                "relief.stepover.adjusted",
                format!("Stepover {} mm is outside {}; using {s} mm.", job.stepover, job.tool.stepover_hint()),
            )
            .arg("requested", job.stepover)
            .arg("used", s),
        );
        s
    };

    let nb = neighbourhood(&job.tool, res);
    let s = Sampler { img, mm_w, mm_h, mode: job.mode, depth, nb };
    let angle = job.angle_deg;
    let (cx, cy) = (job.center.x, job.center.y);

    // Bound the work before looping (no hang on huge sizes or tiny steps).
    let samples = if angle == 0.0 {
        ((mm_h / stepover).ceil() + 1.0) * ((mm_w / res).ceil() + 1.0)
    } else if angle == 90.0 {
        ((mm_w / stepover).ceil() + 1.0) * ((mm_h / res).ceil() + 1.0)
    } else {
        let diag = (mm_w * mm_w + mm_h * mm_h).sqrt();
        ((diag * 2.0 / stepover).ceil() + 1.0) * ((diag / res).ceil() + 1.0)
    };
    let work = samples * (1.0 + s.nb.len() as f64);
    if work.is_nan() || work > MAX_RELIEF_WORK {
        return Err(VCarveError::TooLarge { work, limit: MAX_RELIEF_WORK });
    }

    let mut toolpaths: Vec<Vec<Sp>> = Vec::new();
    if angle == 0.0 {
        let y_steps = (mm_h / stepover).ceil() as u64;
        let x_steps = (mm_w / res).ceil() as u64;
        for i in 0..=y_steps {
            let cur_y = mm_h.min(i as f64 * stepover);
            let rev = i % 2 == 1;
            let line: Vec<Sp> = (0..=x_steps)
                .map(|j| {
                    let cur_x = if rev { mm_w - j as f64 * res } else { j as f64 * res };
                    let x = 0.0f64.max(mm_w.min(cur_x));
                    Sp::new(x - mm_w / 2.0 + cx, cur_y - mm_h / 2.0 + cy, s.z(x, cur_y), 0.0)
                })
                .collect();
            toolpaths.push(clean_path(&line, res));
        }
    } else if angle == 90.0 {
        let x_steps = (mm_w / stepover).ceil() as u64;
        let y_steps = (mm_h / res).ceil() as u64;
        for i in 0..=x_steps {
            let cur_x = mm_w.min(i as f64 * stepover);
            let rev = i % 2 == 1;
            let line: Vec<Sp> = (0..=y_steps)
                .map(|j| {
                    let cur_y = if rev { mm_h - j as f64 * res } else { j as f64 * res };
                    let y = 0.0f64.max(mm_h.min(cur_y));
                    Sp::new(cur_x - mm_w / 2.0 + cx, y - mm_h / 2.0 + cy, s.z(cur_x, y), 0.0)
                })
                .collect();
            toolpaths.push(clean_path(&line, res));
        }
    } else {
        let rad = (angle * std::f64::consts::PI) / 180.0;
        // libm instead of f64::cos/sin: the platform maths libraries differ in the last bit,
        // which moved samples across pixel boundaries on Windows. libm is the same everywhere,
        // so the same job gives the same G-code on every platform and in the browser.
        let (cos_a, sin_a) = (libm::cos(rad), libm::sin(rad));
        let diag = (mm_w * mm_w + mm_h * mm_h).sqrt();
        let steps = (diag * 2.0 / stepover).ceil();
        let sample_steps = (diag / res).ceil() as u64;
        let mut i = -steps / 2.0;
        while i <= steps / 2.0 {
            let offset = i * stepover;
            let rev = i.floor().abs() % 2.0 == 1.0;
            let mut line = Vec::new();
            for j in 0..=sample_steps {
                let t = if rev { diag / 2.0 - j as f64 * res } else { -diag / 2.0 + j as f64 * res };
                let x = mm_w / 2.0 + t * cos_a - offset * sin_a;
                let y = mm_h / 2.0 + t * sin_a + offset * cos_a;
                if x >= 0.0 && x <= mm_w && y >= 0.0 && y <= mm_h {
                    line.push(Sp::new(x - mm_w / 2.0 + cx, y - mm_h / 2.0 + cy, s.z(x, y), 0.0));
                }
            }
            if line.len() >= 2 {
                toolpaths.push(clean_path(&line, res));
            }
            i += 1.0;
        }
    }
    let strokes: Vec<Vec<Point3>> = toolpaths
        .into_iter()
        .map(|t| t.into_iter().map(|p| Point3::new(p.x, p.y, p.z.clamp(-depth, 0.0))).collect::<Vec<_>>())
        .filter(|t| t.len() >= 2)
        .collect();
    if strokes.is_empty() {
        return Err(VCarveError::NothingToCarve);
    }
    Ok(Plan::from_strokes(strokes, motion, diags))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 200 x 100 horizontal gradient, black left, white right.
    fn gradient() -> GrayImage {
        GrayImage::from_fn(200, 100, |x, _| image::Luma([((x as f64 / 199.0) * 255.0).round() as u8]))
    }

    #[test]
    fn intaglio_and_relief_depths() {
        let job = ReliefJob::default();
        let plan = plan_relief(&gradient(), &job).unwrap();
        // 0 deg: ceil(50 / 1.8) + 1 = 29 passes
        assert_eq!(plan.strokes.len(), 29);
        let pts: Vec<Point3> = plan.strokes.iter().flatten().copied().collect();
        let left = pts.iter().filter(|p| p.x < -49.0).map(|p| p.z).fold(0.0, f64::min);
        assert!(left < -2.9);
        let right = pts.iter().filter(|p| p.x > 49.0).map(|p| p.z).fold(f64::NEG_INFINITY, f64::max);
        assert!(right > -0.1);
        // edge fix: the bottom pass follows the image too
        let bottom = pts.iter().filter(|p| p.y < -24.99 && p.x < -49.0).map(|p| p.z).fold(0.0, f64::min);
        assert!(bottom < -2.9, "{bottom}");
        let emb = plan_relief(&gradient(), &ReliefJob { mode: ReliefMode::Relief, ..job }).unwrap();
        let pts: Vec<Point3> = emb.strokes.iter().flatten().copied().collect();
        let right = pts.iter().filter(|p| p.x > 49.0).map(|p| p.z).fold(0.0, f64::min);
        assert!(right < -2.9);
    }

    #[test]
    fn pass_angles() {
        let plan = plan_relief(&gradient(), &ReliefJob { angle_deg: 90.0, ..Default::default() }).unwrap();
        assert_eq!(plan.strokes.len(), 57);
        for s in &plan.strokes {
            assert!(s.iter().all(|p| p.x == s[0].x));
        }
        let plan = plan_relief(&gradient(), &ReliefJob { angle_deg: 45.0, ..Default::default() }).unwrap();
        for p in plan.strokes.iter().flatten() {
            assert!(p.x.abs() <= 50.0 + 1e-6 && p.y.abs() <= 25.0 + 1e-6);
        }
    }

    #[test]
    fn ball_nose_only_lifts() {
        // white image with a 4 px black vertical groove
        let img = GrayImage::from_fn(100, 50, |x, _| image::Luma([if (48..52).contains(&x) { 0 } else { 255 }]));
        let v = plan_relief(&img, &ReliefJob::default()).unwrap();
        let b = plan_relief(&img, &ReliefJob { tool: Tool::ball_nose(6.0), ..Default::default() }).unwrap();
        let zv = v.strokes.iter().flatten().map(|p| p.z).fold(0.0, f64::min);
        let zb = b.strokes.iter().flatten().map(|p| p.z).fold(0.0, f64::min);
        assert!(zv < -2.9);
        // R - sqrt(R^2 - 2^2) = 0.76; the 0.375 mm neighbour grid lets it go a little deeper
        assert!(zb > -1.2 && zb < -0.5, "{zb}");
    }

    #[test]
    fn stepover_reset_and_limits() {
        let job = ReliefJob { tool: Tool::vbit(1.0, 90.0), ..Default::default() };
        let plan = plan_relief(&gradient(), &job).unwrap();
        let d = plan.diagnostics.with_code("relief.stepover.adjusted").next().unwrap();
        assert_eq!(d.args[1].1, "0.3");
        assert!(matches!(plan_relief(&GrayImage::new(0, 0), &ReliefJob::default()), Err(VCarveError::EmptyImage)));
        assert!(matches!(
            plan_relief(&gradient(), &ReliefJob { width: 0.0, ..Default::default() }),
            Err(VCarveError::BadSize { .. })
        ));
        let huge = ReliefJob {
            width: 1e7,
            resolution: 0.05,
            stepover: 0.1,
            tool: Tool::vbit(6.0, 90.0),
            ..Default::default()
        };
        assert!(matches!(plan_relief(&gradient(), &huge), Err(VCarveError::TooLarge { .. })));
        assert!(matches!(
            plan_relief(&gradient(), &ReliefJob { feed: -1.0, ..Default::default() }),
            Err(VCarveError::BadFeed(_))
        ));
    }
}
