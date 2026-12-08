//! Layout checks at the minimum window width (800 px), found while reviewing rendered
//! screenshots: cards must wrap rather than run off-screen, and the Hardware table must fit.

mod common;

use eframe::egui;
use observatory::{app::ObservatoryApp, navigation::Route};

/// (text, right edge) of every text shape in a frame of the given size.
fn text_extents(app: &mut ObservatoryApp, ctx: &egui::Context, width: f32) -> Vec<(String, f32)> {
    let snapshot = common::sample_snapshot();
    let input = || egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(width, 1000.0),
        )),
        ..Default::default()
    };
    let _ = ctx.run(input(), |ctx| app.show(ctx, &snapshot));
    let out = ctx.run(input(), |ctx| app.show(ctx, &snapshot));
    let mut extents = Vec::new();
    for clipped in &out.shapes {
        if let egui::epaint::Shape::Text(t) = &clipped.shape {
            extents.push((t.galley.job.text.clone(), t.visual_bounding_rect().max.x));
        }
    }
    extents
}

#[test]
fn telemetry_pages_fit_the_minimum_window_width() {
    let ctx = egui::Context::default();
    let mut app = ObservatoryApp::new(&ctx);
    for route in [
        Route {
            section: 0,
            page: 0,
        },
        Route {
            section: 1,
            page: 0,
        },
    ] {
        assert!(app.navigate(route));
        let extents = text_extents(&mut app, &ctx, 800.0);
        let overflow: Vec<_> = extents.iter().filter(|(_, right)| *right > 800.0).collect();
        assert!(
            overflow.is_empty(),
            "{route:?} text beyond 800 px: {overflow:?}"
        );
        if route.section == 0 {
            for title in ["CPU", "RAM", "GPU", "VRAM"] {
                assert!(
                    extents.iter().any(|(t, _)| t == title),
                    "card {title} missing"
                );
            }
        }
    }
}
