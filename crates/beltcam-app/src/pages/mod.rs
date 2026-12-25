//! One module per tool. Each page owns its state and draws itself into the central area.

pub mod table;

use serde::{Deserialize, Serialize};

use crate::i18n::{Lang, t};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tab {
    #[default]
    Cut,
    Draw,
    VCarve,
    Adjust,
    Params,
    Table,
}

impl Tab {
    pub const ALL: [Tab; 6] = [Tab::Cut, Tab::Draw, Tab::VCarve, Tab::Adjust, Tab::Params, Tab::Table];
    pub fn key(self) -> &'static str {
        match self {
            Tab::Cut => "tab.cut",
            Tab::Draw => "tab.draw",
            Tab::VCarve => "tab.vcarve",
            Tab::Adjust => "tab.adjust",
            Tab::Params => "tab.params",
            Tab::Table => "tab.table",
        }
    }
}

/// Shown for tools whose crates are still being ported.
pub fn coming_soon(ui: &mut egui::Ui, lang: Lang, tab: Tab) {
    ui.heading(t(lang, tab.key()));
    ui.label(t(lang, "common.coming"));
}
