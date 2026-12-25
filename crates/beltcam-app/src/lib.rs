//! beltcam desktop and web app (library part, so UI tests can drive it).

pub mod app;
mod fonts;
pub mod i18n;
pub mod io;
pub mod job;
pub mod pages;
#[allow(dead_code)]
pub mod preview;
mod widgets;

pub use app::BeltcamApp;
