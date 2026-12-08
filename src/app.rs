//! The eframe application shell: header, workspace sidebar, footer and central page area.
//!
//! Telemetry modes:
//! - **Offline** ([`ObservatoryApp::new`]): no sampler thread, no hardware access. Used by
//!   headless tests and previews; pages show dashes.
//! - **Live** ([`ObservatoryApp::new_live`]): owns a [`Sampler`]. Its worker asks egui to
//!   repaint after every sample, so values update without any mouse or keyboard input.

use crate::history::History;
use crate::navigation::PageId;
use crate::readings::Freshness;
use crate::telemetry::{Collector, SAMPLE_INTERVAL, Sampler, Snapshot, SystemCollector};
use crate::{
    navigation::{Route, SECTIONS},
    pages,
};
use eframe::egui;
use std::io;
use std::time::{Duration, Instant};

/// Even without new samples, redraw this often in live mode so a stalled sampler is
/// shown as stale instead of silently freezing on old values.
const LIVE_REDRAW_FALLBACK: Duration = Duration::from_secs(1);

pub struct ObservatoryApp {
    route: Route,
    /// `None` in offline mode. Owns (and on drop, stops and joins) the sampler thread.
    telemetry: Option<Sampler>,
}

/// Graphite theme with teal accents, shared by every constructor.
fn apply_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = egui::Color32::from_rgb(18, 23, 30);
    visuals.window_fill = egui::Color32::from_rgb(24, 31, 40);
    visuals.selection.bg_fill = egui::Color32::from_rgb(35, 87, 84);
    visuals.selection.stroke.color = egui::Color32::from_rgb(125, 220, 205);
    ctx.set_visuals(visuals);
}

impl ObservatoryApp {
    /// Offline app: no background thread and no hardware access.
    pub fn new(ctx: &egui::Context) -> Self {
        apply_theme(ctx);
        Self {
            route: Route::default(),
            telemetry: None,
        }
    }

    /// Live desktop app sampling native CPU/RAM every [`SAMPLE_INTERVAL`].
    pub fn new_live(ctx: &egui::Context) -> io::Result<Self> {
        Self::with_collector(ctx, SystemCollector::new(), SAMPLE_INTERVAL)
    }

    /// Live app fed by any [`Collector`]; each published sample requests a repaint of `ctx`.
    /// Tests use this to drive the real GUI with scripted measurements.
    pub fn with_collector(
        ctx: &egui::Context,
        collector: impl Collector,
        interval: Duration,
    ) -> io::Result<Self> {
        let repaint = ctx.clone();
        let sampler = Sampler::start_with(collector, interval, move || repaint.request_repaint())?;
        apply_theme(ctx);
        Ok(Self {
            route: Route::default(),
            telemetry: Some(sampler),
        })
    }

    /// Whether this app owns a running telemetry sampler.
    pub fn is_live(&self) -> bool {
        self.telemetry.is_some()
    }

    /// The newest published measurement, or an empty snapshot when offline.
    /// Copies a few bytes under a lock that is never held during a hardware query.
    pub fn latest_snapshot(&self) -> Snapshot {
        self.telemetry
            .as_ref()
            .map(Sampler::snapshot)
            .unwrap_or_default()
    }

    /// A copy of this session's samples, or an empty history when offline.
    pub fn history(&self) -> History {
        self.telemetry
            .as_ref()
            .map(Sampler::history)
            .unwrap_or_else(|| History::with_capacity(0))
    }

    /// Whether the current page draws history (only then is it copied each frame).
    fn page_uses_history(&self) -> bool {
        matches!(
            self.route.page_id(),
            Some(PageId::Hardware | PageId::History)
        )
    }

    pub fn route(&self) -> Route {
        self.route
    }

    pub fn navigate(&mut self, route: Route) -> bool {
        if route.resolve().is_none() {
            return false;
        }

        self.route = route;
        true
    }

    /// Draws one frame showing `snapshot` and no history. Tests call this directly to
    /// inject measurements.
    pub fn show(&mut self, ctx: &egui::Context, snapshot: &Snapshot) {
        self.show_with_history(ctx, snapshot, &History::with_capacity(0));
    }

    /// Draws one frame showing `snapshot` and `history`. `update` passes the sampler's
    /// latest values.
    pub fn show_with_history(
        &mut self,
        ctx: &egui::Context,
        snapshot: &Snapshot,
        history: &History,
    ) {
        egui::TopBottomPanel::top("header").show(ctx, |ui| {
            ui.add_space(10.0);

            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("OBSERVATORY")
                        .size(22.0)
                        .strong()
                        .color(egui::Color32::from_rgb(115, 205, 191)),
                );

                ui.separator();

                ui.label("AI Engineering Workstation");
            });

            ui.add_space(10.0);
        });

        egui::TopBottomPanel::bottom("footer").show(ctx, |ui| {
            ui.add_space(5.0);

            ui.horizontal(|ui| {
                ui.label("v0.0.1");
                ui.separator();
                ui.label(if self.is_live() {
                    "Live telemetry"
                } else {
                    "Telemetry off"
                });
                ui.separator();
                pages::widgets::freshness_label(ui, Freshness::of(snapshot, Instant::now()));
            });

            ui.add_space(5.0);
        });

        egui::SidePanel::left("navigation")
            .default_width(240.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.add_space(12.0);
                    ui.heading("Workspaces");
                    ui.add_space(8.0);

                    for (s, section) in SECTIONS.iter().enumerate() {
                        let active = self.route.section == s;

                        if ui
                            .selectable_label(active, egui::RichText::new(section.title).size(17.0))
                            .clicked()
                        {
                            self.navigate(Route {
                                section: s,
                                page: 0,
                            });
                        }

                        ui.add_space(4.0);
                    }

                    ui.separator();
                    ui.add_space(8.0);

                    let s = self.route.section;
                    let section = &SECTIONS[s];

                    ui.heading(section.title);
                    ui.add_space(8.0);

                    for (p, page) in section.pages.iter().enumerate() {
                        let route = Route {
                            section: s,
                            page: p,
                        };

                        if ui
                            .selectable_label(
                                self.route() == route,
                                egui::RichText::new(page.title).size(15.0),
                            )
                            .clicked()
                        {
                            self.navigate(route);
                        }

                        ui.add_space(4.0);
                    }
                });
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.add_space(12.0);

            if let Some(page) = self.route.resolve() {
                ui.label(format!(
                    "{} / {}",
                    SECTIONS[self.route.section].title, page.title
                ));
            }

            ui.separator();
            ui.add_space(12.0);

            egui::ScrollArea::vertical().show(ui, |ui| {
                pages::render(ui, self.route(), snapshot, history);
            });
        });
    }
}

impl eframe::App for ObservatoryApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Reading never blocks: the sampler thread does all hardware work.
        let snapshot = self.latest_snapshot();
        let history = if self.page_uses_history() {
            self.history()
        } else {
            History::with_capacity(0)
        };
        self.show_with_history(ctx, &snapshot, &history);
        if self.is_live() {
            ctx.request_repaint_after(LIVE_REDRAW_FALLBACK);
        }
    }
}
