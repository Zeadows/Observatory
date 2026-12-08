//! Library and Systems workspaces. Integrations lists each planned integration as a
//! "Not connected" card; every other page is a labelled placeholder.

use super::widgets;
use crate::navigation::Page;
use eframe::egui;

/// Planned integrations and what the first version of each would read.
const INTEGRATIONS: &[(&str, &str)] = &[
    ("Ollama", "Planned: read-only model inventory"),
    ("ComfyUI", "Planned: read-only generation queue"),
    ("OpenCode / T3", "Planned: read-only agent sessions"),
    ("Prometheus", "Planned: read-only metric history"),
];

pub fn show(ui: &mut egui::Ui, page: &Page) {
    match page.title {
        "Integrations" => integrations(ui),
        _ => super::planned(ui, page),
    }
}

fn integrations(ui: &mut egui::Ui) {
    widgets::planned_notice(
        ui,
        "No integration is implemented yet. Observatory makes no network connections in this build.",
    );
    ui.add_space(8.0);
    let row = egui::Layout::left_to_right(egui::Align::TOP).with_main_wrap(true);
    ui.with_layout(row, |ui| {
        for (name, plan) in INTEGRATIONS {
            widgets::not_connected_card(ui, name, plan);
        }
    });
}
