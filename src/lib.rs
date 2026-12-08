//! Observatory: a local-first AI engineering and monitoring workstation (early scaffold).
//!
//! Module map (start here when extending):
//! - [`navigation`]: the protected catalogue of 6 workspaces / 49 pages, each with a typed
//!   [`navigation::PageId`] and a [`navigation::Status`] (Implemented / Experimental /
//!   Planned / Unavailable); [`navigation::Route`] is a sidebar position.
//! - [`app`]: [`app::ObservatoryApp`], the eframe application shell (header, sidebar, footer).
//! - [`pages`]: central page content; unimplemented pages share one "Planned" layout.
//! - [`telemetry`]: native CPU/RAM sampling on a background thread.
//! - [`readings`]: pure display rules for telemetry (freshness, units).
//! - [`history`]: in-session ring buffer of samples and pure chart/summary helpers.
//!
//! `main.rs` only calls [`run`]; everything else lives in this library so integration
//! tests in `tests/` can exercise the real code.

pub mod app;
pub mod navigation;
pub mod pages;

// UI-independent modules live in `crates/observatory-core`; re-exported so paths stay stable.
pub use observatory_core::{history, readings, telemetry};

/// Native window title.
pub const WINDOW_TITLE: &str = "Observatory v0.0.1 (early preview)";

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
/// The sampler is started *inside* the creator and owned by the app. eframe drops the
/// creator after calling it once, so nothing the creator captures may own the sampler.
pub fn app_creator() -> eframe::AppCreator<'static> {
    Box::new(|cc| Ok(Box::new(app::ObservatoryApp::new_live(&cc.egui_ctx)?)))
}

/// Opens the desktop window and blocks until it is closed.
pub fn run() -> eframe::Result {
    eframe::run_native(WINDOW_TITLE, native_options(), app_creator())
}
