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

/// Draws an Overview or Observe page. `snapshot` is the latest telemetry (may be empty).
pub fn show(ui: &mut egui::Ui, page: &Page, snapshot: &Snapshot) {
    ui.heading(page.title);
    if !page.description.is_empty() {
        ui.label(page.description);
    }
    ui.add_space(10.0);

    match page.title {
        "Mission Control" => {
            // Workstation health, active workloads and current research activity
            ui.horizontal(|ui| {
                ui.label("Overview");

                // Tool buttons - disabled initially
                for tool in page.tools.iter() {
                    if ui.add_enabled(false, egui::Button::new(*tool)).clicked() {}
                }
            });

            ui.separator();

            ui.label(egui::RichText::new("Resource Overview").strong());
            ui.add_space(6.0);
            resource_cards(ui, snapshot);
            ui.add_space(6.0);

            ui.separator();
            ui.label("Active Workloads");

            // Scrollable table placeholder for workloads
            let scroll_area = egui::ScrollArea::vertical().max_height(200.0);
            scroll_area.show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    // Tool buttons - disabled initially
                    for tool in page.tools.iter() {
                        if ui.add_enabled(false, egui::Button::new(*tool)).clicked() {}
                    }
                });

                // Empty state
                ui.label("");
                ui.label("---");
            });
        }

        "Alerts" => {
            // Evidence-backed diagnostics and warnings
            ui.horizontal(|ui| {
                ui.label("Severity Filter:");
                // Planned: alerts are not implemented, so the filter is disabled.
                for severity in ["Critical", "Warning", "Info"] {
                    ui.add_enabled(false, egui::Button::new(severity));
                }
            });

            ui.separator();
            ui.label("No active alerts at this time");

            ui.add_space(10.0);

            // Empty state grid for alert placeholders
            ui.horizontal_wrapped(|ui| {
                ui.label("Evidence-backed diagnostics and warnings - empty state");

                // Tool buttons - disabled initially
                for tool in page.tools.iter() {
                    if ui.add_enabled(false, egui::Button::new(*tool)).clicked() {}
                }
            });
        }

        "Recent Activity" => {
            // Recent workstation and project events
            let scroll_area = egui::ScrollArea::vertical().max_height(400.0);
            scroll_area.show(ui, |ui| {
                ui.label("Event Feed");

                ui.separator();

                // Empty event feed state
                ui.horizontal(|ui| {
                    ui.label("No recent events recorded");
                });

                ui.add_space(10.0);
            });

            ui.separator();
            // Tool buttons - disabled initially
            for tool in page.tools.iter() {
                if ui.button(*tool).clicked() {}
            }
        }

        "Hardware" => {
            // Native CPU, GPU, RAM, VRAM and process telemetry
            ui.horizontal(|ui| {
                ui.label("Telemetry:");

                // Tool buttons - disabled initially
                for tool in page.tools.iter() {
                    if ui.add_enabled(false, egui::Button::new(*tool)).clicked() {}
                }
            });

            ui.separator();

            hardware_table(ui, snapshot);
            ui.add_space(8.0);
            hardware_sources(ui);
            ui.add_space(6.0);

            ui.separator();

            // Process list placeholder
            let scroll_area = egui::ScrollArea::vertical().max_height(200.0);
            scroll_area.show(ui, |ui| {
                ui.label("Process Telemetry - Empty State");
            });
        }

        "Models" => {
            // Installed and loaded model inventory
            let scroll_area = egui::ScrollArea::vertical().max_height(400.0);
            scroll_area.show(ui, |ui| {
                ui.label("Model Inventory - Empty State");

                ui.separator();

                ui.horizontal(|ui| {
                    ui.label("No models loaded");
                });

                ui.add_space(10.0);
            });

            ui.separator();
            // Tool buttons - disabled initially
            for tool in page.tools.iter() {
                if ui.button(*tool).clicked() {}
            }
        }

        "Agents" => {
            // Agent sessions, tools, workflow execution and verification
            let scroll_area = egui::ScrollArea::vertical().max_height(400.0);
            scroll_area.show(ui, |ui| {
                ui.label("Agent Sessions - Empty State");

                ui.separator();

                ui.horizontal(|ui| {
                    ui.label("No active agent sessions");
                });

                ui.add_space(10.0);
            });

            ui.separator();
            // Tool buttons - disabled initially
            for tool in page.tools.iter() {
                if ui.button(*tool).clicked() {}
            }
        }

        "Creative" => {
            // ComfyUI generation queue and output history
            let scroll_area = egui::ScrollArea::vertical().max_height(400.0);
            scroll_area.show(ui, |ui| {
                ui.label("Generation Queue - Empty State");

                ui.separator();

                ui.horizontal(|ui| {
                    ui.label("No jobs in queue");
                });

                ui.add_space(10.0);
            });

            ui.separator();
            // Tool buttons - disabled initially
            for tool in page.tools.iter() {
                if ui.button(*tool).clicked() {}
            }
        }

        "Timeline" => {
            // Unified workstation flight recorder
            ui.horizontal(|ui| {
                ui.label("Flight Recorder:");

                // Tool buttons - disabled initially
                for tool in page.tools.iter() {
                    if ui.add_enabled(false, egui::Button::new(*tool)).clicked() {}
                }
            });

            ui.separator();

            // Timeline placeholder
            let scroll_area = egui::ScrollArea::vertical().max_height(200.0);
            scroll_area.show(ui, |ui| {
                ui.label("Timeline - Empty State");

                ui.horizontal(|ui| {
                    ui.label("No timeline entries");
                });
            });
        }

        "Traces" => {
            // Inspect hierarchical execution spans
            let scroll_area = egui::ScrollArea::vertical().max_height(400.0);
            scroll_area.show(ui, |ui| {
                ui.label("Execution Traces - Empty State");

                ui.separator();

                ui.horizontal(|ui| {
                    ui.label("No traces available");
                });

                ui.add_space(10.0);
            });

            ui.separator();
            // Tool buttons - disabled initially
            for tool in page.tools.iter() {
                if ui.button(*tool).clicked() {}
            }
        }

        "History" => {
            // Historical telemetry and recordings
            let scroll_area = egui::ScrollArea::vertical().max_height(400.0);
            scroll_area.show(ui, |ui| {
                ui.label("Historical Data - Empty State");

                ui.separator();

                ui.horizontal(|ui| {
                    ui.label("No historical recordings");
                });

                ui.add_space(10.0);
            });

            ui.separator();
            // Tool buttons - disabled initially
            for tool in page.tools.iter() {
                if ui.button(*tool).clicked() {}
            }
        }

        _ => {
            // Default fallback for unknown pages
            ui.horizontal_wrapped(|ui| {
                ui.label(page.title);

                // Tool buttons - disabled initially
                for tool in page.tools.iter() {
                    if ui.add_enabled(false, egui::Button::new(*tool)).clicked() {}
                }
            });
        }
    }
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
