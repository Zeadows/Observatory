//! Mission Control and Hardware: the pages that show live CPU/RAM telemetry.

use super::widgets;
use crate::history::{self, History, Point};
use crate::readings::{
    DASH, Freshness, cpu_percent, fill_fraction, format_gib, format_memory_usage, format_percent,
};
use crate::telemetry::{CPU_SOURCE, MEMORY_SOURCE, SAMPLE_INTERVAL, Snapshot};
use eframe::egui;
use std::time::{Duration, Instant};

/// Window of the trend charts on the Hardware page.
const TREND_WINDOW: Duration = Duration::from_secs(5 * 60);
/// Window of the History page: everything the in-session history can hold.
const SESSION_WINDOW: Duration = Duration::from_secs(15 * 60);
/// Chart lines break where samples are further apart than this (missed samples).
const MAX_GAP_SECS: f64 = SAMPLE_INTERVAL.as_secs_f64() * 4.0;
const CPU_COLOUR: egui::Color32 = egui::Color32::from_rgb(115, 205, 191);
const RAM_COLOUR: egui::Color32 = egui::Color32::from_rgb(140, 170, 235);

fn cpu_series(history: &History, now: Instant, window: Duration) -> Vec<Point> {
    history.series(now, window, cpu_percent)
}

fn ram_series(history: &History, now: Instant, window: Duration) -> Vec<Point> {
    history.series(now, window, Snapshot::memory_percent)
}

/// CPU and RAM line charts side by side (wrapping in narrow windows).
fn trend_charts(ui: &mut egui::Ui, history: &History, window: Duration) {
    let now = Instant::now();
    let minutes = window.as_secs() / 60;
    let row = egui::Layout::left_to_right(egui::Align::TOP).with_main_wrap(true);
    ui.with_layout(row, |ui| {
        for (name, points, colour) in [
            ("CPU", cpu_series(history, now, window), CPU_COLOUR),
            ("RAM", ram_series(history, now, window), RAM_COLOUR),
        ] {
            // A fixed-width block lets the wrapping row move the second chart to a new line
            // in narrow windows instead of clipping it.
            widgets::fixed_width(ui, widgets::CHART_SIZE.x + 16.0, |ui| {
                ui.label(egui::RichText::new(format!("{name}, last {minutes} min")).strong());
                widgets::percent_chart(ui, &points, window.as_secs_f64(), MAX_GAP_SECS, colour);
                widgets::chart_axis(ui, window.as_secs_f64());
            });
        }
    });
}

/// History body: this session's CPU and RAM with min / average / max. Nothing is saved.
pub fn history(ui: &mut egui::Ui, history: &History) {
    widgets::planned_notice(
        ui,
        "Session history only: samples from the last 15 minutes are kept in memory and are not saved.",
    );
    ui.add_space(8.0);
    if history.is_empty() {
        ui.label(
            "No samples yet. Live telemetry records a sample every 0.5 s while the app is open.",
        );
    } else {
        let now = Instant::now();
        for (name, points, colour) in [
            (
                "CPU usage",
                cpu_series(history, now, SESSION_WINDOW),
                CPU_COLOUR,
            ),
            (
                "RAM used",
                ram_series(history, now, SESSION_WINDOW),
                RAM_COLOUR,
            ),
        ] {
            ui.label(egui::RichText::new(name).strong());
            ui.label(match history::stats(&points) {
                Some(s) => format!(
                    "min {}  ·  average {}  ·  max {}  ·  {} samples",
                    format_percent(Some(s.min)),
                    format_percent(Some(s.mean)),
                    format_percent(Some(s.max)),
                    s.samples
                ),
                None => format!("{DASH}  (no valid readings in this session)"),
            });
            widgets::percent_chart(
                ui,
                &points,
                SESSION_WINDOW.as_secs_f64(),
                MAX_GAP_SECS,
                colour,
            );
            widgets::chart_axis(ui, SESSION_WINDOW.as_secs_f64());
            ui.add_space(12.0);
        }
    }
    ui.separator();
    widgets::planned_section(
        ui,
        "Saved history",
        "Keeping metrics across restarts, with a time-range picker and export.",
    );
}

/// Reason shown on every card or row that has no data source yet.
const NOT_CONNECTED_REASON: &str = "GPU and sensor telemetry are not implemented yet";

/// Mission Control body: live CPU/RAM cards; workloads and experiments are planned.
pub fn mission_control(ui: &mut egui::Ui, snapshot: &Snapshot) {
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

/// Hardware body: metric table with sources; process memory is planned.
pub fn hardware(ui: &mut egui::Ui, snapshot: &Snapshot, history: &History) {
    hardware_table(ui, snapshot);
    ui.add_space(10.0);
    trend_charts(ui, history, TREND_WINDOW);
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
