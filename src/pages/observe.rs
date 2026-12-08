//! Overview and Observe workspaces. Mission Control and Hardware show live CPU/RAM
//! telemetry; the other pages are labelled placeholders.

use super::widgets;
use crate::navigation::Page;
use crate::readings::{
    DASH, Freshness, cpu_percent, fill_fraction, format_gib, format_memory_usage, format_percent,
};
use crate::telemetry::{CPU_SOURCE, MEMORY_SOURCE, Snapshot};
use eframe::egui;
use std::time::Instant;

/// Reason shown on every card or row that has no data source yet.
const NOT_CONNECTED_REASON: &str = "GPU and sensor telemetry are not implemented yet";

/// Draws the body of an Overview or Observe page. `snapshot` is the latest telemetry (may
/// be empty). The page header is drawn by [`super::render`].
pub fn show(ui: &mut egui::Ui, page: &Page, snapshot: &Snapshot) {
    match page.title {
        "Mission Control" => mission_control(ui, snapshot),
        "Hardware" => hardware(ui, snapshot),
        _ => super::planned(ui, page),
    }
}

fn mission_control(ui: &mut egui::Ui, snapshot: &Snapshot) {
    ui.label(egui::RichText::new("Resource overview").strong());
    ui.add_space(6.0);
    resource_cards(ui, snapshot);
    ui.add_space(10.0);
    ui.separator();
    widgets::planned_section(
        ui,
        "Active workloads",
        "Running models, agent sessions and heavy processes will be listed here.",
    );
    widgets::planned_section(
        ui,
        "Experiment queue",
        "Queued and running Laboratory trials will be listed here.",
    );
}

fn hardware(ui: &mut egui::Ui, snapshot: &Snapshot) {
    hardware_table(ui, snapshot);
    ui.add_space(8.0);
    hardware_sources(ui);
    ui.add_space(10.0);
    ui.separator();
    widgets::planned_section(
        ui,
        "Process memory",
        "Per-process CPU and memory use will be listed here.",
    );
}

/// Mission Control: CPU and RAM cards from `snapshot`, GPU and VRAM marked not connected.
fn resource_cards(ui: &mut egui::Ui, snapshot: &Snapshot) {
    let freshness = Freshness::of(snapshot, Instant::now());
    let cpu = cpu_percent(snapshot);
    let ram = snapshot.memory_percent();
    // Top-aligned wrapping row: cards keep a common top edge and wrap in narrow windows.
    let row = egui::Layout::left_to_right(egui::Align::TOP).with_main_wrap(true);
    ui.with_layout(row, |ui| {
        widgets::metric_card(
            ui,
            "CPU",
            &format_percent(cpu),
            fill_fraction(cpu),
            "All logical CPUs",
            freshness,
        );
        widgets::metric_card(
            ui,
            "RAM",
            &format_percent(ram),
            fill_fraction(ram),
            &format_memory_usage(snapshot),
            freshness,
        );
        widgets::not_connected_card(ui, "GPU", NOT_CONNECTED_REASON);
        widgets::not_connected_card(ui, "VRAM", NOT_CONNECTED_REASON);
    });
    widgets::freshness_label(ui, freshness);
}

/// Hardware: one row per metric with value and load bar, then where each number comes from.
/// Sources also appear as hover text on each metric name.
fn hardware_table(ui: &mut egui::Ui, snapshot: &Snapshot) {
    let freshness = Freshness::of(snapshot, Instant::now());
    let cpu = cpu_percent(snapshot);
    let ram = snapshot.memory_percent();
    let ram_used = match ram {
        Some(_) => format!(
            "{} ({})",
            format_gib(snapshot.memory_used_bytes),
            format_percent(ram)
        ),
        None => DASH.to_owned(),
    };

    widgets::freshness_label(ui, freshness);
    ui.add_space(6.0);
    egui::Grid::new("hardware_grid")
        .num_columns(3)
        .striped(true)
        .spacing([16.0, 8.0])
        .show(ui, |ui| {
            for heading in ["Metric", "Value", "Load"] {
                ui.label(egui::RichText::new(heading).strong());
            }
            ui.end_row();
            widgets::metric_row(
                ui,
                "CPU usage",
                &format_percent(cpu),
                fill_fraction(cpu),
                CPU_SOURCE,
                freshness,
            );
            widgets::metric_row(
                ui,
                "RAM used",
                &ram_used,
                fill_fraction(ram),
                MEMORY_SOURCE,
                freshness,
            );
            widgets::metric_row(
                ui,
                "RAM total",
                &format_gib(snapshot.memory_total_bytes),
                None,
                MEMORY_SOURCE,
                freshness,
            );
            for name in ["GPU / VRAM", "Temperatures"] {
                widgets::metric_row(
                    ui,
                    name,
                    "Not connected",
                    None,
                    NOT_CONNECTED_REASON,
                    freshness,
                );
            }
        });
}

/// Wrapped footnotes naming the source of every metric on the Hardware page.
fn hardware_sources(ui: &mut egui::Ui) {
    ui.label(egui::RichText::new("Sources").strong());
    for (metric, source) in [
        ("CPU usage", CPU_SOURCE),
        ("RAM used and total", MEMORY_SOURCE),
        ("GPU, VRAM and temperatures", NOT_CONNECTED_REASON),
    ] {
        ui.label(
            egui::RichText::new(format!("{metric}: {source}"))
                .small()
                .weak(),
        );
    }
}
