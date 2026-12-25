//! Placeholder page; replaced when the tool is wired in.

use serde::{Deserialize, Serialize};

use crate::i18n::{self, Lang};
use crate::io::FileIo;

/// This page's UI text: (key, en, zh, ja). Keys start with "adjust.".
pub const TEXT: i18n::Table = &[];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AdjustPage {}

impl AdjustPage {
    pub fn ui(&mut self, ui: &mut egui::Ui, lang: Lang, _io: &FileIo, _ctx: &super::PageContext<'_>) {
        super::coming_soon(ui, lang, super::Tab::Adjust);
    }
}
