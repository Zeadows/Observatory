mod app;
mod navigation;
mod pages;
mod telemetry;

use std::sync::Arc;
use eframe::egui;
use telemetry::{Sampler, Snapshot};
use crate::navigation::Route;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([800.0, 500.0]),
        ..Default::default()
    };

    // Start telemetry sampler for live mode
    let telemetry = Sampler::start();

    eframe::run_native("Observatory - Scaffold v0.0.1", options,
        Box::new(move |cc| Ok(Box::new(app::ObservatoryApp::new_live(&cc.egui_ctx, &telemetry)))))
}

fn new_live(ctx: &egui::Context, _telemetry: &crate::telemetry::Sampler) -> app::ObservatoryApp {
    // Constructor for actual desktop entry point with telemetry context
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = egui::Color32::from_rgb(18, 23, 30);
    visuals.window_fill = egui::Color32::from_rgb(24, 31, 40);
    visuals.selection.bg_fill = egui::Color32::from_rgb(35, 87, 84);
    visuals.selection.stroke.color = egui::Color32::from_rgb(125, 220, 205);
    ctx.set_visuals(visuals);

    app::ObservatoryApp {
        route: Route::default(),
        snapshot: Snapshot::default(),
        telemetry: Arc::new(_telemetry.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::{app::ObservatoryApp, navigation::{Route, SECTIONS}};
    use eframe::egui;
    use std::collections::HashSet;

    #[test]
    fn catalogue_and_routes() {
        let names: Vec<_> = SECTIONS.iter().map(|s| s.title).collect();
        assert_eq!(names, ["Overview", "Observe", "Laboratory", "Workbench", "Library", "Systems"]);
        let mut ctx_titles = HashSet::new();
        let ctx = egui::Context::default();
        // Keep ObservatoryApp::new offline for headless tests
        let mut app = ObservatoryApp::new(&ctx);
        for (s, section) in SECTIONS.iter().enumerate() {
            assert!(!section.pages.is_empty());
            for (p, page) in section.pages.iter().enumerate() {
                assert!(ctx_titles.insert((section.title, page.title)));
                assert!(!page.tools.is_empty());
                let route = Route { section: s, page: p };
                assert!(app.navigate(route));
                assert_eq!(app.route(), route);
                assert_eq!(route.resolve().unwrap().title, page.title);
            }
        }
        assert_eq!(ctx_titles.len(), 49);
        let last = app.route();
        assert!(!app.navigate(Route {section: 999, page: 0}));
        assert!(!app.navigate(Route {section: 0, page: 999}));
        assert_eq!(app.route(), last);
    }

    #[test]
    fn every_screen_renders_without_panicking() {
        let ctx = egui::Context::default();
        // Keep ObservatoryApp::new offline for headless tests
        let mut app = ObservatoryApp::new(&ctx);
        for (s, section) in SECTIONS.iter().enumerate() {
            for p in 0..section.pages.len() {
                assert!(app.navigate(Route {section: s, page: p}));
                
                // Clone snapshot before running egui to avoid borrow issues with mutable app
                let snapshot = app.snapshot.clone();
                let shapes = ctx.run(egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))),
                    ..Default::default()
                }, |ctx| app.show(ctx, &snapshot));
                
                assert!(!shapes.shapes.is_empty());
            }
        }
    }
}
