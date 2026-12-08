//! Central page content. [`render`] draws the shared page header once, then the page body.
//!
//! Pages that are not implemented use [`planned`], which says so in words and lists what the
//! page is intended to do. Never draw an enabled control that has no handler: show planned
//! work as text (see `tests/placeholders.rs`).

mod observe;
mod systems;
pub mod widgets;
use crate::history::History;
use crate::navigation::{Page, PageId, Route};
use crate::telemetry::Snapshot;
use eframe::egui;

pub fn render(ui: &mut egui::Ui, route: Route, snapshot: &Snapshot, history: &History) {
    let Some(page) = route.resolve() else {
        return;
    };
    header(ui, page);
    // Dispatch on the typed id: renaming or reordering pages cannot change what is drawn.
    match page.id {
        PageId::MissionControl => observe::mission_control(ui, snapshot),
        PageId::Hardware => observe::hardware(ui, snapshot, history),
        PageId::History => observe::history(ui, history),
        PageId::Integrations => systems::integrations(ui),
        _ => planned(ui, page),
    }
}

/// Page title, status badge and one-line description. Drawn by [`render`] only, so it
/// appears once.
fn header(ui: &mut egui::Ui, page: &Page) {
    ui.horizontal(|ui| {
        ui.heading(page.title);
        widgets::status_badge(ui, page.status);
    });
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
