//! Small reusable telemetry widgets.
//!
//! Widgets only lay out text they are given: format values with `crate::readings` first, so
//! units and the "unavailable" dash stay identical on every page.

use crate::navigation::Status;
use crate::readings::Freshness;
use eframe::egui::{self, RichText};

const CARD_WIDTH: f32 = 200.0;

/// Draws `content` in a fixed-width framed card. The content is always stacked vertically,
/// even when the card sits inside a horizontal or wrapping layout.
/// Reserving the outer width up front lets wrapping layouts move a card to the next row
/// instead of clipping it in narrow windows.
fn card(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    const MARGIN: f32 = 12.0;
    let outer_width = CARD_WIDTH + 2.0 * MARGIN + 2.0; // + group stroke
    ui.allocate_ui(egui::vec2(outer_width, 0.0), |ui| {
        egui::Frame::group(ui.style())
            .inner_margin(MARGIN)
            .show(ui, |ui| {
                ui.set_width(CARD_WIDTH);
                ui.vertical(content);
            });
    });
}

/// A titled card: large value, optional fill bar, detail line, and a "Stale" marker.
/// Pass `fill: None` when the value is unavailable; no bar is drawn (an empty bar would
/// read as 0 %).
pub fn metric_card(
    ui: &mut egui::Ui,
    title: &str,
    value: &str,
    fill: Option<f32>,
    detail: &str,
    freshness: Freshness,
) {
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).strong());
            if freshness.is_stale() {
                ui.label(RichText::new("Stale").color(ui.visuals().warn_fg_color));
            }
        });
        let value = RichText::new(value).size(26.0);
        ui.label(if freshness.is_stale() {
            value.weak()
        } else {
            value
        });
        fill_bar(ui, fill, CARD_WIDTH);
        ui.label(RichText::new(detail).small().weak());
    });
}

/// A card for a metric that has no data source yet.
pub fn not_connected_card(ui: &mut egui::Ui, title: &str, reason: &str) {
    card(ui, |ui| {
        ui.label(RichText::new(title).strong());
        ui.label(RichText::new("Not connected").size(26.0).weak());
        fill_bar(ui, None, CARD_WIDTH);
        ui.label(RichText::new(reason).small().weak());
    });
}

/// One row of a 3-column metric grid: name (hover shows `source`), value, fill bar.
/// Ends the grid row.
pub fn metric_row(
    ui: &mut egui::Ui,
    name: &str,
    value: &str,
    fill: Option<f32>,
    source: &str,
    freshness: Freshness,
) {
    ui.label(name).on_hover_text(source);
    let value = RichText::new(value).strong();
    ui.label(if freshness.is_stale() {
        value.weak()
    } else {
        value
    });
    fill_bar(ui, fill, 160.0);
    ui.end_row();
}

/// "updated 0.4 s ago", or a warning-coloured stale notice.
pub fn freshness_label(ui: &mut egui::Ui, freshness: Freshness) {
    let text = RichText::new(freshness.describe());
    ui.label(if freshness.is_stale() {
        text.color(ui.visuals().warn_fg_color)
    } else {
        text
    });
}

fn fill_bar(ui: &mut egui::Ui, fill: Option<f32>, width: f32) {
    match fill {
        Some(fraction) => {
            ui.add(egui::ProgressBar::new(fraction).desired_width(width));
        }
        None => {
            ui.allocate_space(egui::vec2(width, ui.spacing().interact_size.y));
        }
    }
}

/// A highlighted one-line notice for work that is not implemented yet.
pub fn planned_notice(ui: &mut egui::Ui, text: &str) {
    egui::Frame::group(ui.style())
        .inner_margin(10.0)
        .show(ui, |ui| {
            ui.label(RichText::new(text).color(ui.visuals().warn_fg_color));
        });
}

/// A titled part of an implemented page that is still planned: title, "Planned" tag and what
/// it will show.
pub fn planned_section(ui: &mut egui::Ui, title: &str, what: &str) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).strong());
        ui.label(
            RichText::new("Planned")
                .small()
                .color(ui.visuals().warn_fg_color),
        );
    });
    ui.label(RichText::new(what).weak());
}

/// A small coloured tag naming how much of a page works: Implemented, Experimental, Planned
/// or Unavailable.
pub fn status_badge(ui: &mut egui::Ui, status: Status) {
    let visuals = ui.visuals();
    let colour = match status {
        Status::Implemented => egui::Color32::from_rgb(115, 205, 191),
        Status::Experimental => egui::Color32::from_rgb(140, 170, 235),
        Status::Planned => visuals.warn_fg_color,
        Status::Unavailable => visuals.weak_text_color(),
    };
    egui::Frame::new()
        .stroke(egui::Stroke::new(1.0_f32, colour))
        .corner_radius(4)
        .inner_margin(egui::Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.label(RichText::new(status.label()).small().color(colour));
        });
}
