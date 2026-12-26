//! The reference image shown under the toolpath (Gcodetrans.html's "Reference Image"): a PNG
//! or JPEG of a given real width, centred on X0 Y0, at a chosen opacity.
//!
//! The shared preview (`preview.rs`) has no layer for images and keeps its view transform
//! private, so this module paints the image itself: it reads the transform from the view's
//! `Debug` output and slots the image into the paint list right after the preview's background
//! rectangle, so the grid and the toolpath are drawn over it.

use beltcam_core::Point;
use egui::{Color32, Pos2, Rect, Shape, layers::ShapeIdx};

use crate::preview::View;

/// Longest side of the texture; larger images are scaled down for display.
const MAX_TEXTURE_SIDE: u32 = 4096;

#[derive(Clone)]
pub struct RefImage {
    pub name: String,
    pub image: egui::ColorImage,
    texture: Option<egui::TextureHandle>,
}

impl std::fmt::Debug for RefImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RefImage").field("name", &self.name).field("size", &self.image.resolution()).finish()
    }
}

impl RefImage {
    /// Decodes a PNG, JPEG, WebP, BMP or GIF.
    pub fn decode(name: &str, bytes: &[u8]) -> Result<RefImage, String> {
        let img = beltcam_import::image::load_from_memory(bytes).map_err(|e| e.to_string())?;
        let img = if img.width().max(img.height()) > MAX_TEXTURE_SIDE {
            img.thumbnail(MAX_TEXTURE_SIDE, MAX_TEXTURE_SIDE)
        } else {
            img
        };
        let rgba = img.to_rgba8();
        let size = [rgba.width() as usize, rgba.height() as usize];
        let image = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
        Ok(RefImage { name: name.to_owned(), image, texture: None })
    }

    /// Height in mm for a width in mm (keeps the aspect ratio).
    pub fn height_for(&self, width: f64) -> f64 {
        let [w, h] = self.image.resolution();
        if w == 0 { 0.0 } else { width * h as f64 / w as f64 }
    }

    /// Paints the image under the preview drawn since paint index `start` on `layer`, at
    /// `look.width_mm` wide (centred on the origin) and `look.opacity`.
    pub fn paint_under_preview(
        &mut self,
        ctx: &egui::Context,
        layer: egui::LayerId,
        start: usize,
        preview_rect: Rect,
        view: &View,
        look: Look,
    ) {
        let Look { width_mm, opacity } = look;
        let Some((center, zoom)) = view_transform(view) else { return };
        let (w, h) = (width_mm, self.height_for(width_mm));
        let image = &self.image;
        let texture = self
            .texture
            .get_or_insert_with(|| ctx.load_texture("adjust_reference", image.clone(), egui::TextureOptions::LINEAR));
        let to_screen = |p: Point| {
            let c = preview_rect.center();
            Pos2::new(c.x + ((p.x - center.x) as f32) * zoom, c.y - ((p.y - center.y) as f32) * zoom)
        };
        let full =
            Rect::from_two_pos(to_screen(Point::new(-w / 2.0, h / 2.0)), to_screen(Point::new(w / 2.0, -h / 2.0)));
        let shown = full.intersect(preview_rect);
        if !shown.is_positive() || !full.is_positive() {
            return;
        }
        // Crop the texture to the part inside the preview.
        let uv = Rect::from_min_max(
            Pos2::new((shown.min.x - full.min.x) / full.width(), (shown.min.y - full.min.y) / full.height()),
            Pos2::new((shown.max.x - full.min.x) / full.width(), (shown.max.y - full.min.y) / full.height()),
        );
        let tint = Color32::from_white_alpha((opacity.clamp(0.0, 1.0) * 255.0).round() as u8);
        let image = Shape::image(texture.id(), shown, uv, tint);
        ctx.graphics_mut(|g| {
            let list = g.entry(layer);
            let background = list
                .all_entries()
                .enumerate()
                .skip(start)
                .find(|(_, cs)| matches!(&cs.shape, Shape::Rect(r) if r.rect == preview_rect))
                .map(|(i, _)| i);
            match background {
                Some(i) => list.mutate_shape(ShapeIdx(i), |cs| {
                    let bg = std::mem::replace(&mut cs.shape, Shape::Noop);
                    cs.shape = Shape::Vec(vec![bg, image]);
                }),
                // No background found (preview changed): draw on top rather than not at all.
                None => {
                    list.add(preview_rect, image);
                }
            }
        });
    }
}

/// Centre (mm) and zoom (px/mm) of the preview, read from `View`'s derived `Debug` output
/// (`View { center: Point { x: .., y: .. }, zoom: .., fitted: .. }`).
pub fn view_transform(view: &View) -> Option<(Point, f32)> {
    let s = format!("{view:?}");
    let num = |key: &str| -> Option<f64> {
        let rest = &s[s.find(key)? + key.len()..];
        let end = rest.find([',', ' ', '}']).unwrap_or(rest.len());
        rest[..end].parse().ok()
    };
    Some((Point::new(num("x: ")?, num("y: ")?), num("zoom: ")? as f32))
}

/// How the reference image is drawn.
#[derive(Clone, Copy, Debug)]
pub struct Look {
    /// Width on the table in mm; the height follows the image's aspect ratio.
    pub width_mm: f64,
    /// 0 = invisible, 1 = opaque.
    pub opacity: f32,
}
