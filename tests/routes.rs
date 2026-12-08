//! Catalogue and headless rendering tests (moved from `src/main.rs` in stage 0; every
//! screen is now rendered with both an empty and a valid snapshot).

mod common;

use observatory::{
    app::ObservatoryApp,
    navigation::{Route, SECTIONS},
};
use std::collections::HashSet;

#[test]
fn catalogue_and_routes() {
    let names: Vec<_> = SECTIONS.iter().map(|s| s.title).collect();
    assert_eq!(
        names,
        [
            "Overview",
            "Observe",
            "Laboratory",
            "Workbench",
            "Library",
            "Systems"
        ]
    );
    let mut ctx_titles = HashSet::new();
    let ctx = eframe::egui::Context::default();
    let mut app = ObservatoryApp::new(&ctx);
    for (s, section) in SECTIONS.iter().enumerate() {
        assert!(!section.pages.is_empty());
        for (p, page) in section.pages.iter().enumerate() {
            assert!(ctx_titles.insert((section.title, page.title)));
            assert!(!page.tools.is_empty());
            let route = Route {
                section: s,
                page: p,
            };
            assert!(app.navigate(route));
            assert_eq!(app.route(), route);
            assert_eq!(route.resolve().unwrap().title, page.title);
        }
    }
    assert_eq!(ctx_titles.len(), 49);
    let last = app.route();
    assert!(!app.navigate(Route {
        section: 999,
        page: 0
    }));
    assert!(!app.navigate(Route {
        section: 0,
        page: 999
    }));
    assert_eq!(app.route(), last);
}

#[test]
fn every_screen_renders_without_panicking() {
    let ctx = eframe::egui::Context::default();
    let mut app = ObservatoryApp::new(&ctx);
    for (s, section) in SECTIONS.iter().enumerate() {
        for p in 0..section.pages.len() {
            assert!(app.navigate(Route {
                section: s,
                page: p
            }));
            let snapshot = common::sample_snapshot();
            let output = ctx.run(common::screen_input(), |ctx| app.show(ctx, &snapshot));
            assert!(!output.shapes.is_empty());
            let default = Default::default();
            let output = ctx.run(common::screen_input(), |ctx| app.show(ctx, &default));
            assert!(!output.shapes.is_empty());
        }
    }
}
