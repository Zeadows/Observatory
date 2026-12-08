//! Regression tests for the defects confirmed by the 2026-12-08 audit
//! (`docs/audits/2026-12-08-engineering-audit.md`). Finding IDs (F1, F2, ...) refer to that report.
//!
//! These tests only use seams that existed before the repairs (`app_creator`,
//! `ObservatoryApp::{new, show, navigate, is_live, latest_snapshot}`), so they were run red
//! against the broken code first. Every test drives egui headlessly: no window is opened.

mod common;

use common::{render_text, sample_snapshot, screen_input};
use eframe::egui;
use observatory::{app::ObservatoryApp, navigation::Route, telemetry::Snapshot};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const MISSION_CONTROL: Route = Route {
    section: 0,
    page: 0,
};
const HARDWARE: Route = Route {
    section: 1,
    page: 0,
};

/// Parses the footer's "updated X s ago" age, if present.
fn footer_age_seconds(text: &str) -> Option<f64> {
    let rest = &text[text.find("updated ")? + "updated ".len()..];
    rest[..rest.find(" s ago")?].trim().parse().ok()
}

/// F1 + F2 + F3: the real desktop startup path must keep producing measurements, show them,
/// and ask egui to repaint from the sampler thread, with no pointer or keyboard input.
///
/// The loop mimics eframe's event loop when the user does nothing: it runs another frame
/// immediately only if the previous frame asked for one with zero delay (egui's own
/// settling passes); otherwise it waits for a repaint request. Only requests made from a
/// background thread wake it, so the app's 1 s fallback redraw cannot satisfy the test.
#[test]
fn f1_f2_f3_live_app_updates_without_input() {
    let ctx = egui::Context::default();
    let ui_thread = thread::current().id();
    let (repaint_tx, repaint_rx) = mpsc::channel();
    ctx.set_request_repaint_callback(move |info| {
        if thread::current().id() != ui_thread && info.delay.is_zero() {
            let _ = repaint_tx.send(());
        }
    });

    // Exactly what `observatory::run` hands to eframe; calling it consumes the FnOnce creator.
    let creator = observatory::app_creator();
    let mut app =
        creator(&eframe::CreationContext::_new_kittest(ctx.clone())).expect("app creator failed");
    let mut frame = eframe::Frame::_new_kittest();
    let mut out = ctx.run(screen_input(), |ctx| app.update(ctx, &mut frame));

    let started = Instant::now();
    let (mut frames, mut woken_by_sampler, mut fresh_frames) = (0, 0, 0);
    let mut last_text = String::new();
    while started.elapsed() < Duration::from_secs(4) {
        let immediate = out
            .viewport_output
            .values()
            .any(|v| v.repaint_delay.is_zero());
        if !immediate {
            repaint_rx.recv_timeout(Duration::from_secs(2)).expect(
                "no repaint was requested by the telemetry thread within 2 s (F1 sampler stopped / F3 no repaint)",
            );
            while repaint_rx.try_recv().is_ok() {}
            woken_by_sampler += 1;
        }
        out = ctx.run(screen_input(), |ctx| app.update(ctx, &mut frame));
        frames += 1;
        last_text = common::drawn_text(&out);
        if footer_age_seconds(&last_text).is_some_and(|age| age < 1.5) {
            fresh_frames += 1;
        }
    }
    println!("4 s: {frames} frames, {woken_by_sampler} woken by the sampler, {fresh_frames} fresh");
    assert!(
        woken_by_sampler >= 5,
        "only {woken_by_sampler} sampler-driven repaints in 4 s"
    );
    assert!(
        fresh_frames >= 5,
        "expected >= 5 frames showing a sample younger than 1.5 s, got {fresh_frames}. Last frame text: {last_text}"
    );
    // 2 samples/s with egui's settling pass is ~16 frames; far more means a busy redraw loop.
    assert!(
        frames <= 40,
        "{frames} frames in 4 s: the app is redrawing continuously"
    );
}

/// F2: whatever snapshot `show` is given must be what the window draws.
#[test]
fn f2_footer_reflects_the_snapshot_passed_to_show() {
    let ctx = egui::Context::default();
    let mut app = ObservatoryApp::new(&ctx);
    let sample = sample_snapshot();
    let with_data = render_text(&ctx, |ctx| app.show(ctx, &sample));
    assert!(
        footer_age_seconds(&with_data).is_some(),
        "footer ignores the injected snapshot: {with_data}"
    );
    let empty = Snapshot::default();
    let without = render_text(&ctx, |ctx| app.show(ctx, &empty));
    assert!(footer_age_seconds(&without).is_none(), "{without}");
}

/// F4/F5 (packet 06): the offline constructor must not start telemetry or claim to be live.
#[test]
fn f4_offline_constructor_never_samples() {
    let ctx = egui::Context::default();
    let mut app = ObservatoryApp::new(&ctx);
    assert!(!app.is_live(), "ObservatoryApp::new must be offline");
    thread::sleep(Duration::from_millis(1200));
    assert_eq!(
        app.latest_snapshot().sampled_at,
        None,
        "offline app sampled hardware"
    );
    let empty = Snapshot::default();
    let text = render_text(&ctx, |ctx| app.show(ctx, &empty));
    assert!(
        !text.contains("Live"),
        "offline footer claims live mode: {text}"
    );
    assert!(text.contains("Telemetry off"), "{text}");
}

/// F4: injected CPU/RAM values must be drawn on Mission Control and Hardware, in GiB.
#[test]
#[ignore = "audit F4/F12: fixed in stage 3"]
fn f4_injected_measurements_appear_on_mission_control_and_hardware() {
    let ctx = egui::Context::default();
    let mut app = ObservatoryApp::new(&ctx);
    let sample = sample_snapshot(); // 42.5 % CPU, 16 GiB of 64 GiB
    for route in [MISSION_CONTROL, HARDWARE] {
        assert!(app.navigate(route));
        let text = render_text(&ctx, |ctx| app.show(ctx, &sample));
        for expected in ["42.5 %", "16.0 GiB", "64.0 GiB", "25.0 %"] {
            assert!(
                text.contains(expected),
                "{route:?} missing {expected:?}: {text}"
            );
        }
        assert!(
            !text.contains("Refresh"),
            "{route:?} still has a no-op refresh button"
        );
        assert!(!text.contains('\u{2039}'), "{route:?} has a stray '‹'");
        assert!(
            !text.contains("eth0"),
            "{route:?} shows invented interface names"
        );
    }
    assert!(app.navigate(MISSION_CONTROL));
    let text = render_text(&ctx, |ctx| app.show(ctx, &sample));
    assert!(text.contains("GPU") && text.contains("VRAM") && text.contains("Not connected"));
    assert!(app.navigate(HARDWARE));
    let text = render_text(&ctx, |ctx| app.show(ctx, &sample));
    assert!(
        text.contains("sysinfo"),
        "Hardware lacks metric source labels: {text}"
    );
}

/// F4: unavailable measurements render as a dash, never as zero.
#[test]
#[ignore = "audit F4: fixed in stage 3"]
fn f4_unavailable_values_render_as_dash() {
    let ctx = egui::Context::default();
    let mut app = ObservatoryApp::new(&ctx);
    let partial = Snapshot {
        cpu_percent: None,
        memory_used_bytes: None,
        memory_total_bytes: None,
        sampled_at: Some(Instant::now()),
    };
    for route in [MISSION_CONTROL, HARDWARE] {
        assert!(app.navigate(route));
        for snapshot in [Snapshot::default(), partial] {
            let text = render_text(&ctx, |ctx| app.show(ctx, &snapshot));
            assert!(text.contains('—'), "{route:?} has no dash: {text}");
            assert!(
                !text.contains("0.0 %"),
                "{route:?} shows zero for missing data"
            );
            assert!(
                !text.contains("0.0 GiB"),
                "{route:?} shows zero for missing data"
            );
        }
    }
}

/// F4: data older than 3 s is marked stale; fresh data is not.
#[test]
#[ignore = "audit F4: fixed in stage 3"]
fn f4_stale_measurements_are_marked_stale() {
    let ctx = egui::Context::default();
    let mut app = ObservatoryApp::new(&ctx);
    let old = Snapshot {
        sampled_at: Instant::now().checked_sub(Duration::from_secs(5)),
        ..sample_snapshot()
    };
    let fresh = sample_snapshot();
    for route in [MISSION_CONTROL, HARDWARE] {
        assert!(app.navigate(route));
        let text = render_text(&ctx, |ctx| app.show(ctx, &old));
        assert!(
            text.contains("Stale"),
            "{route:?} does not mark 5 s old data stale: {text}"
        );
        let text = render_text(&ctx, |ctx| app.show(ctx, &fresh));
        assert!(!text.contains("Stale"), "{route:?} marks fresh data stale");
    }
}
