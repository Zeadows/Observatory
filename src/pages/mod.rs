//! Central page content. [`render`] draws the shared page header once, then the page body.
//!
//! Pages that are not implemented use [`planned`], which says so in words and lists what the
//! page is intended to do. Never draw an enabled control that has no handler: show planned
//! work as text (see `tests/placeholders.rs`).

mod library;
mod observe;
pub mod widgets;
use crate::navigation::{Page, Route};
use crate::telemetry::Snapshot;
use eframe::egui;

pub fn render(ui: &mut egui::Ui, route: Route, snapshot: &Snapshot) {
    let Some(page) = route.resolve() else {
        return;
    };
    header(ui, page);
    match route.section {
        0 | 1 => observe::show(ui, page, snapshot),
        4 | 5 => library::show(ui, page),
        _ => planned(ui, page),
    }
}

/// Page title and one-line description. Drawn by [`render`] only, so it appears once.
fn header(ui: &mut egui::Ui, page: &Page) {
    ui.heading(page.title);
    ui.label(page.description);
    ui.add_space(10.0);
}

/// Body of a page that has no implementation yet: a clear notice and the planned
/// capabilities as plain text (not as buttons, which would look clickable).
pub fn planned(ui: &mut egui::Ui, page: &Page) {
    widgets::planned_notice(
        ui,
        "Planned: not implemented in this build. This page reads no data and performs no actions yet.",
    );
    ui.add_space(8.0);
    ui.label(egui::RichText::new("Planned capabilities").strong());
    for tool in page.tools {
        ui.label(format!("•  {tool}"));
    }
}
