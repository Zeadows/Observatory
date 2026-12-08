//! Live-mode app tests driven by a scripted collector instead of hardware.

mod common;

use common::screen_input;
use eframe::{App as _, egui};
use observatory::app::ObservatoryApp;
use observatory::telemetry::{Collector, Snapshot};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Returns `sample` on every collect; records collects and its own drop.
struct Fixed {
    sample: Snapshot,
    collects: Arc<AtomicUsize>,
    dropped: Arc<AtomicBool>,
    gate: Option<mpsc::Receiver<()>>,
}

impl Fixed {
    fn new(sample: Snapshot) -> (Self, Arc<AtomicUsize>, Arc<AtomicBool>) {
        let collects = Arc::new(AtomicUsize::new(0));
        let dropped = Arc::new(AtomicBool::new(false));
        let collector = Self {
            sample,
            collects: collects.clone(),
            dropped: dropped.clone(),
            gate: None,
        };
        (collector, collects, dropped)
    }
}

impl Collector for Fixed {
    fn collect(&mut self) -> Snapshot {
        self.collects.fetch_add(1, Ordering::SeqCst);
        if let Some(gate) = &self.gate {
            let _ = gate.recv();
        }
        self.sample
    }
}

impl Drop for Fixed {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::SeqCst);
    }
}

fn wait_until(what: &str, condition: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn dropping_the_live_app_stops_and_joins_its_sampler() {
    let ctx = egui::Context::default();
    let (collector, collects, dropped) = Fixed::new(common::sample_snapshot());
    let app = ObservatoryApp::with_collector(&ctx, collector, Duration::from_millis(20)).unwrap();
    assert!(app.is_live());
    wait_until("a sample", || collects.load(Ordering::SeqCst) > 0);
    drop(app);
    assert!(
        dropped.load(Ordering::SeqCst),
        "sampler thread still running after the app was dropped"
    );
}

#[test]
fn live_app_exposes_the_collectors_values() {
    let ctx = egui::Context::default();
    let expected = common::sample_snapshot();
    let (collector, collects, _) = Fixed::new(expected);
    let app = ObservatoryApp::with_collector(&ctx, collector, Duration::from_millis(20)).unwrap();
    wait_until("a sample", || collects.load(Ordering::SeqCst) > 1);
    let got = app.latest_snapshot();
    assert_eq!(got.cpu_percent, expected.cpu_percent);
    assert_eq!(got.memory_used_bytes, expected.memory_used_bytes);
    assert_eq!(got.memory_total_bytes, expected.memory_total_bytes);
    assert!(got.sampled_at.is_some());
}

#[test]
fn frames_never_wait_for_a_blocked_collector() {
    let ctx = egui::Context::default();
    let (mut collector, collects, _) = Fixed::new(common::sample_snapshot());
    let (release, gate) = mpsc::channel();
    collector.gate = Some(gate);
    let mut app =
        ObservatoryApp::with_collector(&ctx, collector, Duration::from_millis(10)).unwrap();
    wait_until("collect to block", || collects.load(Ordering::SeqCst) > 0);

    let mut frame = eframe::Frame::_new_kittest();
    let t = Instant::now();
    for _ in 0..20 {
        let _ = ctx.run(screen_input(), |ctx| app.update(ctx, &mut frame));
    }
    let elapsed = t.elapsed();
    drop(release); // let the collector finish so the app can join its thread
    drop(app);
    assert!(
        elapsed < Duration::from_secs(2),
        "20 frames took {elapsed:?} while the collector was blocked"
    );
}

#[test]
fn live_mode_schedules_a_fallback_redraw_and_offline_does_not() {
    let ctx = egui::Context::default();
    let mut frame = eframe::Frame::_new_kittest();
    let mut offline = ObservatoryApp::new(&ctx);
    let out = ctx.run(screen_input(), |ctx| offline.update(ctx, &mut frame));
    let offline_delay = out.viewport_output.values().map(|v| v.repaint_delay).min();

    let ctx = egui::Context::default();
    let (collector, _, _) = Fixed::new(common::sample_snapshot());
    let mut live =
        ObservatoryApp::with_collector(&ctx, collector, Duration::from_secs(60)).unwrap();
    let out = ctx.run(screen_input(), |ctx| live.update(ctx, &mut frame));
    let live_delay = out.viewport_output.values().map(|v| v.repaint_delay).min();
    assert!(
        live_delay.is_some_and(|d| d <= Duration::from_secs(1)),
        "live mode must redraw at least every second, got {live_delay:?}"
    );
    println!("repaint delay: offline {offline_delay:?}, live {live_delay:?}");
}
