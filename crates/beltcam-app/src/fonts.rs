//! Adds the bundled CJK font so the Chinese and Japanese UI text renders everywhere (desktop,
//! web and headless tests) without depending on system fonts.
//!
//! `assets/cjk-subset.otf` is Noto Sans CJK TC (SIL Open Font License 1.1, `assets/OFL.txt`)
//! reduced to the characters the UI uses by `tools/fonts/subset.py`. Re-run that script after
//! adding Chinese or Japanese text; the `i18n` tests fail if a character is missing.

pub const CJK_SUBSET: &[u8] = include_bytes!("../assets/cjk-subset.otf");

pub fn install(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("cjk".to_owned(), std::sync::Arc::new(egui::FontData::from_static(CJK_SUBSET)));
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts.families.entry(family).or_default().push("cjk".to_owned());
    }
    ctx.set_fonts(fonts);
}
