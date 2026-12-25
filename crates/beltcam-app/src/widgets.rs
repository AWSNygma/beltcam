//! Small shared widgets.

use beltcam_core::{Diagnostics, Severity};
use egui::Color32;

use crate::i18n::{Lang, t};

/// Lists diagnostics with a coloured marker per severity.
pub fn diagnostics(ui: &mut egui::Ui, lang: Lang, diags: &Diagnostics) {
    if diags.is_empty() {
        ui.label(egui::RichText::new(format!("✓ {}", t(lang, "diag.none"))).color(Color32::from_rgb(34, 197, 94)));
        return;
    }
    for d in diags.iter() {
        let (mark, color) = match d.severity {
            Severity::Info => ("ⓘ", Color32::from_rgb(56, 189, 248)),
            Severity::Warning => ("⚠", Color32::from_rgb(250, 204, 21)),
            Severity::Error => ("●", Color32::from_rgb(239, 68, 68)),
        };
        let text = match d.line {
            Some(l) => format!("{mark} {} (line {l})", d.message),
            None => format!("{mark} {}", d.message),
        };
        ui.label(egui::RichText::new(text).color(color)).on_hover_text(&d.code);
    }
}
