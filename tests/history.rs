//! Roadmap M1: the Hardware and History pages drawing the in-session history. The core
//! history tests moved to `crates/observatory-core/tests/history.rs`.

mod common;

use common::{GIB, render_text};
use observatory::app::ObservatoryApp;
use observatory::history::History;
use observatory::navigation::{PageId, Route, Status};
use observatory::telemetry::Snapshot;
use std::time::{Duration, Instant};

fn at(base: Instant, secs_after: f64, cpu: Option<f32>) -> Snapshot {
    Snapshot {
        cpu_percent: cpu,
        memory_used_bytes: Some(16 * GIB),
        memory_total_bytes: Some(64 * GIB),
        sampled_at: Some(base + Duration::from_secs_f64(secs_after)),
        gpu: None,
    }
}

fn sample_history(now: Instant) -> History {
    let mut h = History::default();
    for (i, v) in [10.0, 30.0, 20.0].into_iter().enumerate() {
        let mut s = at(now, 0.0, Some(v));
        s.sampled_at = now.checked_sub(Duration::from_secs(3 - i as u64));
        h.push(s);
    }
    h
}

#[test]
fn hardware_page_shows_trend_charts() {
    let ctx = eframe::egui::Context::default();
    let mut app = ObservatoryApp::new(&ctx);
    assert!(app.navigate(Route::of(PageId::Hardware)));
    let history = sample_history(Instant::now());
    let snapshot = *history.iter().last().unwrap();
    let text = render_text(&ctx, |ctx| app.show_with_history(ctx, &snapshot, &history));
    for expected in ["CPU, last 5 min", "RAM, last 5 min"] {
        assert!(text.contains(expected), "missing {expected:?} in {text}");
    }
}

#[test]
fn history_page_is_experimental_and_summarises_the_session() {
    let page = Route::of(PageId::History).resolve().unwrap();
    assert_eq!(page.status, Status::Experimental);
    let ctx = eframe::egui::Context::default();
    let mut app = ObservatoryApp::new(&ctx);
    assert!(app.navigate(Route::of(PageId::History)));
    let history = sample_history(Instant::now());
    let snapshot = *history.iter().last().unwrap();
    let text = render_text(&ctx, |ctx| app.show_with_history(ctx, &snapshot, &history));
    // CPU min / average / max of 10, 30, 20; RAM constant 25 %.
    for expected in ["10.0 %", "20.0 %", "30.0 %", "25.0 %", "3 samples"] {
        assert!(text.contains(expected), "missing {expected:?} in {text}");
    }
    assert!(
        text.contains("not saved"),
        "must say history is not saved: {text}"
    );

    // With no history it explains why instead of showing an empty chart.
    let empty = History::default();
    let text = render_text(&ctx, |ctx| app.show_with_history(ctx, &snapshot, &empty));
    assert!(text.contains("No samples yet"), "{text}");
}
