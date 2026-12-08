//! Shared helpers for headless GUI tests. No window is opened: frames are run on a bare
//! `egui::Context` and the drawn text is read back from the output shapes.
#![allow(dead_code)] // each test binary uses a different subset

use eframe::egui;
use observatory::telemetry::Snapshot;
use std::time::Instant;

pub const GIB: u64 = 1024 * 1024 * 1024;

/// One 1280x800 frame with no pointer or keyboard events.
pub fn screen_input() -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1280.0, 800.0),
        )),
        ..Default::default()
    }
}

/// Every text string drawn in `output`, joined with `|`.
pub fn drawn_text(output: &egui::FullOutput) -> String {
    let mut text = String::new();
    for clipped in &output.shapes {
        collect_text(&clipped.shape, &mut text);
    }
    text
}

fn collect_text(shape: &egui::epaint::Shape, out: &mut String) {
    match shape {
        egui::epaint::Shape::Text(t) => {
            out.push_str(&t.galley.job.text);
            out.push('|');
        }
        egui::epaint::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect_text(s, out)),
        _ => {}
    }
}

/// Runs two frames (so layout settles) and returns the text of the second.
pub fn render_text(ctx: &egui::Context, mut ui: impl FnMut(&egui::Context)) -> String {
    let _ = ctx.run(screen_input(), &mut ui);
    drawn_text(&ctx.run(screen_input(), &mut ui))
}

/// A distinctive, valid, fresh measurement: 42.5 % CPU, 16 GiB of 64 GiB RAM used (25 %).
pub fn sample_snapshot() -> Snapshot {
    Snapshot {
        cpu_percent: Some(42.5),
        memory_used_bytes: Some(16 * GIB),
        memory_total_bytes: Some(64 * GIB),
        sampled_at: Some(Instant::now()),
        gpu: None,
    }
}
