//! Layout checks at the minimum window width (800 px), found while reviewing rendered
//! screenshots: cards must wrap rather than run off-screen, and the Hardware table must fit.
//! Integrations (stage 4) uses the same cards and is checked too.

mod common;

use eframe::egui;
use observatory::{
    app::ObservatoryApp,
    navigation::{PageId, Route},
};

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
    for id in [
        PageId::MissionControl,
        PageId::Hardware,
        PageId::Integrations,
    ] {
        let route = Route::of(id);
        assert!(app.navigate(route));
        let extents = text_extents(&mut app, &ctx, 800.0);
        let overflow: Vec<_> = extents.iter().filter(|(_, right)| *right > 800.0).collect();
        assert!(
            overflow.is_empty(),
            "{id:?} text beyond 800 px: {overflow:?}"
        );
        // egui skips drawing text that is entirely off-screen, so also require that every
        // expected element was drawn at all.
        let expected: &[(&str, usize)] = match id {
            PageId::MissionControl => &[("CPU", 1), ("RAM", 1), ("GPU", 1), ("VRAM", 1)],
            // Both trend charts end with a "now" axis caption.
            PageId::Hardware => &[("now", 2)],
            _ => &[],
        };
        for (text, count) in expected {
            let drawn = extents.iter().filter(|(t, _)| t == text).count();
            assert_eq!(
                drawn, *count,
                "{id:?}: '{text}' drawn {drawn}x, want {count}"
            );
        }
    }
}
