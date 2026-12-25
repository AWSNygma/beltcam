//! 2D top-down preview of a job: the table's working area, design outlines and the parsed
//! toolpath. Cuts are coloured by depth, laser/pen moves by power, rapids are thin grey.
//! Drag to pan, scroll or pinch to zoom, double-click to fit.

use beltcam_core::{Bounds, MoveKind, Path, Point, Toolpath};
use egui::{Color32, Pos2, Rect, Sense, Stroke, Vec2};

#[derive(Clone, Debug)]
pub struct View {
    /// Work coordinates at the centre of the widget.
    center: Point,
    /// Pixels per millimetre.
    zoom: f32,
    fitted: bool,
}

impl Default for View {
    fn default() -> Self {
        Self { center: Point::ZERO, zoom: 0.3, fitted: false }
    }
}

impl View {
    /// Fits on the next frame.
    pub fn refit(&mut self) {
        self.fitted = false;
    }
}

/// What to draw.
#[derive(Default)]
pub struct Layers<'a> {
    pub work_area: Option<Bounds>,
    pub outlines: &'a [Path],
    pub highlighted: &'a [Path],
    pub toolpath: Option<&'a Toolpath>,
    pub show_rapids: bool,
}

pub fn show(ui: &mut egui::Ui, view: &mut View, layers: &Layers<'_>) -> egui::Response {
    let size = ui.available_size().max(Vec2::splat(120.0));
    let (response, painter) = ui.allocate_painter(size, Sense::click_and_drag());
    let rect = response.rect;
    let dark = ui.visuals().dark_mode;
    painter.rect_filled(rect, 4.0, if dark { Color32::from_rgb(2, 6, 23) } else { Color32::from_rgb(226, 232, 240) });

    let content = content_bounds(layers);
    if (!view.fitted || response.double_clicked()) && !content.is_empty() {
        let b = content.expanded(content.width().max(content.height()) * 0.05 + 5.0);
        view.center = b.center();
        view.zoom = (rect.width() / b.width().max(1.0) as f32).min(rect.height() / b.height().max(1.0) as f32);
        view.fitted = true;
    }

    // Pan and zoom.
    if response.dragged() {
        let d = response.drag_delta();
        view.center.x -= (d.x / view.zoom) as f64;
        view.center.y += (d.y / view.zoom) as f64;
    }
    if response.hovered() {
        let (scroll, pinch, pointer) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta(), i.pointer.hover_pos()));
        let factor = pinch * (scroll / 400.0).exp();
        if (factor - 1.0).abs() > 1e-4 {
            let before = pointer.map(|p| to_world(rect, view, p));
            view.zoom = (view.zoom * factor).clamp(0.01, 400.0);
            if let (Some(p), Some(b)) = (pointer, before) {
                let after = to_world(rect, view, p);
                view.center += b - after;
            }
        }
    }

    let painter = painter.with_clip_rect(rect);
    let to_screen = |p: Point| to_screen(rect, view, p);

    // Grid every 50 mm (or 10 mm when zoomed in), and the origin cross.
    let step = if view.zoom > 3.0 {
        10.0
    } else if view.zoom > 0.4 {
        50.0
    } else {
        200.0
    };
    let grid = if dark { Color32::from_gray(30) } else { Color32::from_gray(205) };
    let tl = to_world(rect, view, rect.left_top());
    let br = to_world(rect, view, rect.right_bottom());
    let mut x = (tl.x / step).floor() * step;
    while x <= br.x {
        painter.line_segment([to_screen(Point::new(x, tl.y)), to_screen(Point::new(x, br.y))], Stroke::new(1.0, grid));
        x += step;
    }
    let mut y = (br.y / step).floor() * step;
    while y <= tl.y {
        painter.line_segment([to_screen(Point::new(tl.x, y)), to_screen(Point::new(br.x, y))], Stroke::new(1.0, grid));
        y += step;
    }
    let axis = if dark { Color32::from_gray(80) } else { Color32::from_gray(150) };
    painter.line_segment([to_screen(Point::new(-15.0, 0.0)), to_screen(Point::new(15.0, 0.0))], Stroke::new(1.5, axis));
    painter.line_segment([to_screen(Point::new(0.0, -15.0)), to_screen(Point::new(0.0, 15.0))], Stroke::new(1.5, axis));

    if let Some(area) = layers.work_area {
        let r = Rect::from_two_pos(to_screen(area.min), to_screen(area.max));
        painter.rect_stroke(r, 0.0, Stroke::new(1.5, Color32::from_rgb(234, 88, 12)), egui::StrokeKind::Middle);
    }

    let outline = if dark { Color32::from_gray(140) } else { Color32::from_gray(90) };
    for p in layers.outlines {
        draw_path(&painter, p, Stroke::new(1.0, outline), &to_screen);
    }
    for p in layers.highlighted {
        draw_path(&painter, p, Stroke::new(2.0, Color32::from_rgb(34, 197, 94)), &to_screen);
    }

    if let Some(tp) = layers.toolpath {
        let (zmin, _) = tp.z_range().unwrap_or((0.0, 0.0));
        for m in &tp.moves {
            let a = to_screen(m.from.xy());
            let b = to_screen(m.to.xy());
            match m.kind {
                MoveKind::Rapid => {
                    if layers.show_rapids {
                        painter.line_segment(
                            [a, b],
                            Stroke::new(0.7, Color32::from_rgba_unmultiplied(120, 120, 140, 140)),
                        );
                    }
                }
                MoveKind::Linear => {
                    let color = if m.is_cutting() {
                        depth_color(m.to.z.min(m.from.z), zmin)
                    } else if m.tool_on && m.power > 0.0 {
                        let t = (m.power / 255.0).clamp(0.15, 1.0) as f32;
                        Color32::from_rgba_unmultiplied(249, 115, 22, (t * 255.0) as u8)
                    } else {
                        Color32::from_rgb(250, 204, 21)
                    };
                    painter.line_segment([a, b], Stroke::new(1.4, color));
                }
            }
        }
    }

    painter.text(
        rect.left_bottom() + Vec2::new(8.0, -8.0),
        egui::Align2::LEFT_BOTTOM,
        format!("{:.0} px/m", view.zoom * 1000.0),
        egui::FontId::monospace(10.0),
        axis,
    );
    if let Some(p) = response.hover_pos() {
        let w = to_world(rect, view, p);
        painter.text(
            rect.right_bottom() + Vec2::new(-8.0, -8.0),
            egui::Align2::RIGHT_BOTTOM,
            format!("X {:.1}  Y {:.1}", w.x, w.y),
            egui::FontId::monospace(11.0),
            axis,
        );
    }
    response
}

fn content_bounds(layers: &Layers<'_>) -> Bounds {
    let mut b = Bounds::EMPTY;
    for p in layers.outlines.iter().chain(layers.highlighted) {
        b = b.union(p.bounds());
    }
    if let Some(tp) = layers.toolpath {
        b = b.union(tp.xy_bounds());
    }
    if b.is_empty()
        && let Some(a) = layers.work_area
    {
        b = a;
    }
    b
}

fn draw_path(painter: &egui::Painter, p: &Path, stroke: Stroke, to_screen: &impl Fn(Point) -> Pos2) {
    let pts: Vec<Pos2> = p.tool_points().map(to_screen).collect();
    if pts.len() >= 2 {
        painter.add(egui::Shape::line(pts, stroke));
    }
}

/// Shallow cuts are light blue, the deepest are dark blue.
fn depth_color(z: f64, zmin: f64) -> Color32 {
    let t = if zmin < 0.0 { (z / zmin).clamp(0.0, 1.0) as f32 } else { 1.0 };
    let lerp = |a: f32, b: f32| (a + (b - a) * t) as u8;
    Color32::from_rgb(lerp(125.0, 29.0), lerp(211.0, 78.0), lerp(252.0, 216.0))
}

fn to_screen(rect: Rect, view: &View, p: Point) -> Pos2 {
    let c = rect.center();
    Pos2::new(c.x + ((p.x - view.center.x) as f32) * view.zoom, c.y - ((p.y - view.center.y) as f32) * view.zoom)
}

fn to_world(rect: Rect, view: &View, p: Pos2) -> Point {
    let c = rect.center();
    Point::new(view.center.x + ((p.x - c.x) / view.zoom) as f64, view.center.y - ((p.y - c.y) / view.zoom) as f64)
}
