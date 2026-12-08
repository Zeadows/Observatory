//! Small reusable telemetry widgets.
//!
//! Widgets only lay out text they are given: format values with `crate::readings` first, so
//! units and the "unavailable" dash stay identical on every page.

use crate::history::{self, Point};
use crate::navigation::Status;
use crate::readings::{Freshness, format_percent};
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

/// Chart width and height in points.
pub const CHART_SIZE: egui::Vec2 = egui::vec2(360.0, 96.0);

/// A 0–100 % line chart of `points` (ages in seconds, newest at the right edge) covering
/// `window_secs`. Lines break at missing values and at gaps longer than `max_gap_secs`.
/// Hovering shows the nearest sample's value and age.
pub fn percent_chart(
    ui: &mut egui::Ui,
    points: &[Point],
    window_secs: f64,
    max_gap_secs: f64,
    colour: egui::Color32,
) {
    let (rect, response) = ui.allocate_exact_size(CHART_SIZE, egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let visuals = ui.visuals();
    let painter = ui.painter_at(rect.expand(1.0));
    let weak = visuals.weak_text_color();
    let grid = egui::Stroke::new(1.0_f32, visuals.widgets.noninteractive.bg_stroke.color);
    painter.rect_filled(rect, 3.0, visuals.extreme_bg_color);
    let to_screen = |age: f64, value: f64| {
        let x = rect.right() - (age / window_secs).clamp(0.0, 1.0) as f32 * rect.width();
        let y = rect.bottom() - (value / 100.0).clamp(0.0, 1.0) as f32 * rect.height();
        egui::pos2(x, y)
    };
    for level in [25.0, 50.0, 75.0] {
        let y = to_screen(0.0, level).y;
        painter.hline(rect.x_range(), y, grid);
    }
    let small = egui::FontId::proportional(10.0);
    painter.text(
        rect.left_top() + egui::vec2(4.0, 2.0),
        egui::Align2::LEFT_TOP,
        "100 %",
        small.clone(),
        weak,
    );
    let stroke = egui::Stroke::new(1.5_f32, colour);
    for run in history::segments(points, max_gap_secs) {
        let line: Vec<egui::Pos2> = run.iter().map(|&(a, v)| to_screen(a, v)).collect();
        if line.len() == 1 {
            painter.circle_filled(line[0], 1.5, colour);
        } else {
            painter.add(egui::Shape::line(line, stroke));
        }
    }
    if let Some(pointer) = response.hover_pos() {
        let nearest = points.iter().filter(|p| p.value.is_some()).min_by(|a, b| {
            let da = (to_screen(a.age_secs, 0.0).x - pointer.x).abs();
            let db = (to_screen(b.age_secs, 0.0).x - pointer.x).abs();
            da.total_cmp(&db)
        });
        if let Some(p) = nearest {
            let value = p.value.unwrap_or_default();
            let at = to_screen(p.age_secs, value);
            painter.vline(at.x, rect.y_range(), grid);
            painter.circle_filled(at, 3.0, colour);
            let anchor = if at.x > rect.center().x {
                egui::Align2::RIGHT_TOP
            } else {
                egui::Align2::LEFT_TOP
            };
            painter.text(
                egui::pos2(at.x, rect.top() + 2.0),
                anchor,
                format!(
                    " {} · {:.0} s ago ",
                    format_percent(Some(value)),
                    p.age_secs
                ),
                small,
                visuals.strong_text_color(),
            );
        }
    }
}

/// Small "−5 min … now" axis caption under a chart of `window_secs`.
pub fn chart_axis(ui: &mut egui::Ui, window_secs: f64) {
    ui.allocate_ui(egui::vec2(CHART_SIZE.x, 0.0), |ui| {
        ui.horizontal(|ui| {
            ui.set_width(CHART_SIZE.x);
            ui.label(
                RichText::new(format!("−{:.0} min", window_secs / 60.0))
                    .small()
                    .weak(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new("now").small().weak());
            });
        });
    });
}

/// Lays out `content` vertically in a block of exactly `width`, so wrapping rows treat it as
/// one item.
pub fn fixed_width(ui: &mut egui::Ui, width: f32, content: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui(egui::vec2(width, 0.0), |ui| {
        ui.set_width(width);
        ui.vertical(content);
    });
}
