mod laboratory;
mod library;
mod observe;
pub mod widgets;
use crate::navigation::{Page, Route};
use crate::telemetry::Snapshot;
use eframe::egui;

pub fn render(ui: &mut egui::Ui, route: Route, snapshot: &Snapshot) {
    if let Some(page) = route.resolve() {
        match route.section {
            0 | 1 => observe::show(ui, page, snapshot),
            2 | 3 => laboratory::show(ui, page),
            4 | 5 => library::show(ui, page),
            _ => unreachable!(),
        }
    }
}

pub fn placeholder(ui: &mut egui::Ui, page: &Page) {
    ui.heading(page.title);
    ui.label(page.description);
    ui.label("PLANNED - no live data or actions");
    for tool in page.tools {
        ui.add_enabled(false, egui::Button::new(*tool));
    }
}
