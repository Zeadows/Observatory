use crate::telemetry::{Sampler, Snapshot};
use crate::{
    navigation::{Route, SECTIONS},
    pages,
};
use eframe::egui;

pub struct ObservatoryApp {
    pub route: Route,
    pub snapshot: Snapshot,
    pub telemetry: Sampler,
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
    pub fn new(ctx: &egui::Context) -> Self {
        // Keep ObservatoryApp::new offline for headless tests - no telemetry
        apply_theme(ctx);

        Self {
            route: Route::default(),
            snapshot: Snapshot::default(),
            telemetry: Sampler::start(),
        }
    }

    /// Desktop constructor. Takes ownership of `telemetry`, so it lives exactly as long as the app.
    pub fn new_live(ctx: &egui::Context, telemetry: Sampler) -> Self {
        // Use new_live in the actual desktop entry point with telemetry
        apply_theme(ctx);

        Self {
            route: Route::default(),
            snapshot: Snapshot::default(),
            telemetry,
        }
    }

    /// Whether this app owns a telemetry sampler.
    pub fn is_live(&self) -> bool {
        true
    }

    /// The newest measurement held by this app's telemetry, or an empty snapshot.
    pub fn latest_snapshot(&self) -> Snapshot {
        self.telemetry.snapshot()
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

    pub fn show(&mut self, ctx: &egui::Context, snapshot: &Snapshot) {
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
                ui.label("Live telemetry mode");
                ui.separator();
                if let Some(at) = self.snapshot.sampled_at {
                    ui.label(format!("Updated: {:.0}ms ago", at.elapsed().as_millis()));
                }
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
                pages::render(ui, self.route(), &self.snapshot);
            });
        });
    }
}

impl eframe::App for ObservatoryApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Update the snapshot from telemetry if available
        let new_snapshot = self.telemetry.snapshot();

        self.show(ctx, &new_snapshot);
    }
}
