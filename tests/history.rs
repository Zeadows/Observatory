//! Roadmap M1: in-session metric history. Pure ring-buffer and series rules, the sampler
//! recording into it, and the Hardware and History pages drawing it.

mod common;

use common::{GIB, render_text};
use observatory::app::ObservatoryApp;
use observatory::history::{self, History, Point};
use observatory::navigation::{PageId, Route, Status};
use observatory::telemetry::{Collector, Sampler, Snapshot};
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

fn cpu(s: &Snapshot) -> Option<f64> {
    s.cpu_percent.map(f64::from)
}

#[test]
fn ring_buffer_is_bounded_and_keeps_the_newest() {
    let base = Instant::now();
    let mut h = History::with_capacity(3);
    for i in 0..5 {
        h.push(at(base, i as f64, Some(i as f32)));
    }
    assert_eq!(h.len(), 3);
    let kept: Vec<_> = h.iter().map(|s| s.cpu_percent.unwrap()).collect();
    assert_eq!(kept, [2.0, 3.0, 4.0]);
    // Unstamped snapshots (nothing sampled yet) are not history.
    h.push(Snapshot::default());
    assert_eq!(h.len(), 3);
}

#[test]
fn default_capacity_covers_fifteen_minutes_at_two_hertz() {
    assert_eq!(History::default().capacity(), 15 * 60 * 2);
}

#[test]
fn series_selects_the_window_and_keeps_gaps_as_none() {
    let base = Instant::now();
    let mut h = History::default();
    h.push(at(base, 0.0, Some(10.0))); // 100 s before `now`: outside a 60 s window
    h.push(at(base, 50.0, Some(20.0)));
    h.push(at(base, 51.0, None)); // unavailable reading
    h.push(at(base, 52.0, Some(40.0)));
    let now = base + Duration::from_secs(100);
    let points = h.series(now, Duration::from_secs(60), cpu);
    assert_eq!(
        points,
        [
            Point {
                age_secs: 50.0,
                value: Some(20.0)
            },
            Point {
                age_secs: 49.0,
                value: None
            },
            Point {
                age_secs: 48.0,
                value: Some(40.0)
            },
        ]
    );
}

#[test]
fn stats_ignore_missing_values() {
    let pts = |vals: &[Option<f64>]| -> Vec<Point> {
        vals.iter()
            .enumerate()
            .map(|(i, v)| Point {
                age_secs: i as f64,
                value: *v,
            })
            .collect()
    };
    let s = history::stats(&pts(&[Some(10.0), None, Some(30.0), Some(20.0)])).unwrap();
    assert_eq!((s.min, s.mean, s.max, s.samples), (10.0, 20.0, 30.0, 3));
    assert!(history::stats(&pts(&[None, None])).is_none());
    assert!(history::stats(&[]).is_none());
}

#[test]
fn chart_segments_break_at_missing_values_and_time_gaps() {
    let p = |age: f64, v: Option<f64>| Point {
        age_secs: age,
        value: v,
    };
    let points = [
        p(10.0, Some(1.0)),
        p(9.5, Some(2.0)),
        p(9.0, None), // break
        p(8.5, Some(3.0)),
        p(8.0, Some(4.0)),
        p(2.0, Some(5.0)), // 6 s later than the previous point: break
        p(1.5, Some(6.0)),
    ];
    let segments = history::segments(&points, 2.0);
    assert_eq!(
        segments,
        vec![
            vec![(10.0, 1.0), (9.5, 2.0)],
            vec![(8.5, 3.0), (8.0, 4.0)],
            vec![(2.0, 5.0), (1.5, 6.0)],
        ]
    );
}

struct Counting(f32);

impl Collector for Counting {
    fn collect(&mut self) -> Snapshot {
        self.0 += 1.0;
        observatory::telemetry::validated(self.0, 8, 16 * GIB, 64 * GIB)
    }
}

#[test]
fn sampler_records_every_published_sample() {
    let sampler = Sampler::start_with(Counting(0.0), Duration::from_millis(10), || {}).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while sampler.history().len() < 5 {
        assert!(Instant::now() < deadline, "history did not fill");
        std::thread::sleep(Duration::from_millis(5));
    }
    let h = sampler.history();
    let values: Vec<f32> = h.iter().map(|s| s.cpu_percent.unwrap()).collect();
    assert_eq!(
        values[..5],
        [1.0, 2.0, 3.0, 4.0, 5.0],
        "in order, none skipped"
    );
    assert_eq!(sampler.snapshot(), *h.iter().last().unwrap());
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
