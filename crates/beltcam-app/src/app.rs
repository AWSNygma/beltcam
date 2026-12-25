//! The application: top bar (tools, language, theme) and the selected tool's page.

use serde::{Deserialize, Serialize};

use crate::i18n::{Lang, t};
use crate::io::FileIo;
pub use crate::pages::Tab;
use crate::pages::{
    adjust::AdjustPage, cut::CutPage, draw::DrawPage, params::ParamsPage, table::TablePage, vcarve::VCarvePage,
};

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BeltcamApp {
    pub tab: Tab,
    pub lang: Lang,
    pub dark: bool,
    pub table: TablePage,
    pub cut: CutPage,
    pub draw: DrawPage,
    pub vcarve: VCarvePage,
    pub adjust: AdjustPage,
    pub params: ParamsPage,
    #[serde(skip)]
    io: FileIo,
}

impl BeltcamApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        crate::fonts::install(&cc.egui_ctx);
        let mut app: BeltcamApp = cc
            .storage
            .and_then(|s| eframe::get_value(s, eframe::APP_KEY))
            .unwrap_or_else(|| BeltcamApp { dark: true, lang: system_lang(), ..Default::default() });
        app.io = FileIo::default();
        app
    }
}

impl BeltcamApp {
    /// An app with default state and no persistence, for tests.
    pub fn for_test(cc: &eframe::CreationContext<'_>, tab: Tab, lang: Lang) -> Self {
        crate::fonts::install(&cc.egui_ctx);
        BeltcamApp { tab, lang, dark: true, ..Default::default() }
    }
}

fn system_lang() -> Lang {
    #[cfg(target_arch = "wasm32")]
    {
        web_sys::window().and_then(|w| w.navigator().language()).map(|l| Lang::from_locale(&l)).unwrap_or_default()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::env::var("LANG").map(|l| Lang::from_locale(&l)).unwrap_or_default()
    }
}

impl eframe::App for BeltcamApp {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, eframe::APP_KEY, self);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        ui.ctx().set_visuals(if self.dark { egui::Visuals::dark() } else { egui::Visuals::light() });
        let lang = self.lang;

        egui::Panel::top("top_bar").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong(egui::RichText::new("beltcam").color(egui::Color32::from_rgb(234, 88, 12)).size(18.0));
                ui.separator();
                for tab in Tab::ALL {
                    ui.selectable_value(&mut self.tab, tab, t(lang, tab.key()));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let theme = if self.dark { t(lang, "theme.light") } else { t(lang, "theme.dark") };
                    if ui.button(theme).clicked() {
                        self.dark = !self.dark;
                    }
                    for l in Lang::ALL.iter().rev() {
                        ui.selectable_value(&mut self.lang, *l, l.label());
                    }
                });
            });
        });

        egui::Panel::bottom("status").show(ui, |ui| {
            ui.label(egui::RichText::new(t(lang, "app.unofficial")).weak().small());
        });

        egui::CentralPanel::default().show(ui, |ui| {
            if self.tab == Tab::Table {
                self.table.ui(ui, lang, &self.io);
                return;
            }
            let ctx = self.table.context();
            let io = &self.io;
            match self.tab {
                Tab::Cut => self.cut.ui(ui, lang, io, &ctx),
                Tab::Draw => self.draw.ui(ui, lang, io, &ctx),
                Tab::VCarve => self.vcarve.ui(ui, lang, io, &ctx),
                Tab::Adjust => self.adjust.ui(ui, lang, io, &ctx),
                Tab::Params => self.params.ui(ui, lang, io, &ctx),
                Tab::Table => {}
            }
        });
    }
}
