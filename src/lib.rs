//! Observatory: a local-first AI engineering and monitoring workstation (early scaffold).
//!
//! Module map (start here when extending):
//! - [`navigation`]: the protected catalogue of 6 workspaces / 49 pages and [`navigation::Route`].
//! - [`app`]: [`app::ObservatoryApp`], the eframe application shell (header, sidebar, footer).
//! - [`pages`]: one module per workspace pair that draws the central page content.
//! - [`telemetry`]: native CPU/RAM sampling on a background thread.
//!
//! `main.rs` only calls [`run`]; everything else lives in this library so integration
//! tests in `tests/` can exercise the real code.

pub mod app;
pub mod navigation;
pub mod pages;
pub mod telemetry;

use telemetry::Sampler;

/// Native window title.
pub const WINDOW_TITLE: &str = "Observatory - Scaffold v0.0.1";

/// Window size and limits for the desktop build.
pub fn native_options() -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([800.0, 500.0]),
        ..Default::default()
    }
}

/// Builds the app creator handed to eframe by the desktop entry point.
///
/// The sampler is started *inside* the creator and moved into the app. eframe drops the
/// creator after calling it once, so nothing the creator captures may own the sampler.
pub fn app_creator() -> eframe::AppCreator<'static> {
    Box::new(|cc| {
        Ok(Box::new(app::ObservatoryApp::new_live(
            &cc.egui_ctx,
            Sampler::start(),
        )))
    })
}

/// Opens the desktop window and blocks until it is closed.
pub fn run() -> eframe::Result {
    eframe::run_native(WINDOW_TITLE, native_options(), app_creator())
}
