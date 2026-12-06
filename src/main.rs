mod app;
mod navigation;
mod pages;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([800.0, 500.0]),
        ..Default::default()
    };
    eframe::run_native("Observatory - Scaffold v0.0.1", options,
        Box::new(|cc| Ok(Box::new(app::ObservatoryApp::new(&cc.egui_ctx)))))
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
        let mut app = ObservatoryApp::new(&ctx);
        for (s, section) in SECTIONS.iter().enumerate() {
            for p in 0..section.pages.len() {
                assert!(app.navigate(Route {section: s, page: p}));
                let out = ctx.run(egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))),
                    ..Default::default()
                }, |ctx| app.show(ctx));
                assert!(!out.shapes.is_empty());
            }
        }
    }
}
