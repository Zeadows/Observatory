//! Deterministic sampler lifecycle tests (audit F1, F7, F8, F11). A scripted `Collector`
//! replaces the hardware so ownership, shutdown, timing and locking can be checked exactly.

use observatory_core::telemetry::{Collector, Sampler, Snapshot, SnapshotReader};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

#[derive(Debug)]
enum Event {
    WarmUp(Instant),
    Collect(Instant),
    /// The collector was dropped, which only happens when the worker thread has exited.
    Dropped,
}

/// Reports every call; optionally blocks inside `collect` until released, or panics.
struct Scripted {
    events: Sender<Event>,
    release: Option<Receiver<()>>,
    panic_on_collect: Option<usize>,
    collected: usize,
}

impl Scripted {
    fn new() -> (Self, Receiver<Event>) {
        let (events, rx) = mpsc::channel();
        let collector = Self {
            events,
            release: None,
            panic_on_collect: None,
            collected: 0,
        };
        (collector, rx)
    }
}

impl Collector for Scripted {
    fn warm_up(&mut self) {
        let _ = self.events.send(Event::WarmUp(Instant::now()));
    }

    fn collect(&mut self) -> Snapshot {
        self.collected += 1;
        let _ = self.events.send(Event::Collect(Instant::now()));
        if self.panic_on_collect == Some(self.collected) {
            panic!("scripted collector failure");
        }
        if let Some(release) = &self.release {
            let _ = release.recv();
        }
        Snapshot {
            cpu_percent: Some(self.collected as f32),
            memory_used_bytes: Some(1),
            memory_total_bytes: Some(2),
            sampled_at: None, // the sampler stamps the time itself
            gpu: None,
        }
    }
}

impl Drop for Scripted {
    fn drop(&mut self) {
        let _ = self.events.send(Event::Dropped);
    }
}

fn start(collector: Scripted, interval: Duration) -> Sampler {
    Sampler::start_with(collector, interval, || {}).expect("spawn sampler thread")
}

fn wait_for_collects(events: &Receiver<Event>, n: usize) -> Vec<Instant> {
    let mut times = Vec::new();
    while times.len() < n {
        match events
            .recv_timeout(Duration::from_secs(5))
            .expect("sampler stalled")
        {
            Event::Collect(t) => times.push(t),
            Event::WarmUp(_) => {}
            Event::Dropped => panic!("worker exited early"),
        }
    }
    times
}

fn dropped_already(events: &Receiver<Event>) -> bool {
    events.try_iter().any(|e| matches!(e, Event::Dropped))
}

#[test]
fn drop_wakes_an_idle_worker_and_joins_it() {
    let (collector, events) = Scripted::new();
    let sampler = start(collector, Duration::from_secs(60)); // worker parks for a minute
    assert!(matches!(
        events.recv_timeout(Duration::from_secs(5)),
        Ok(Event::WarmUp(_))
    ));
    let t = Instant::now();
    drop(sampler);
    assert!(
        t.elapsed() < Duration::from_millis(500),
        "drop took {:?}",
        t.elapsed()
    );
    assert!(
        dropped_already(&events),
        "drop returned before the worker thread exited"
    );
}

#[test]
fn drop_joins_a_worker_that_has_been_sampling() {
    let (collector, events) = Scripted::new();
    let sampler = start(collector, Duration::from_millis(20));
    wait_for_collects(&events, 3);
    drop(sampler);
    assert!(dropped_already(&events));
}

#[test]
fn readers_never_stop_sampling_and_outlive_the_sampler() {
    let (collector, events) = Scripted::new();
    let sampler = start(collector, Duration::from_millis(20));
    let reader: SnapshotReader = sampler.reader();
    drop(reader.clone()); // dropping a reader must not affect the worker (audit F1)
    wait_for_collects(&events, 2);
    let first = reader.snapshot().sampled_at.expect("published");
    wait_for_collects(&events, 2);
    assert!(
        reader.snapshot().sampled_at.unwrap() > first,
        "sampling stopped"
    );

    drop(sampler);
    let last = reader.snapshot();
    assert!(last.cpu_percent.is_some(), "reader lost the last value");
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(reader.snapshot(), last, "sampling continued after drop");
}

#[test]
fn reading_never_waits_for_a_slow_collection() {
    let (mut collector, events) = Scripted::new();
    let (release, gate) = mpsc::channel();
    collector.release = Some(gate);
    let sampler = start(collector, Duration::from_millis(10));
    wait_for_collects(&events, 1); // the collector is now blocked inside collect()

    let t = Instant::now();
    for _ in 0..1000 {
        let _ = sampler.snapshot();
    }
    let elapsed = t.elapsed();
    release.send(()).unwrap();
    drop(release); // unblock any later collect so drop can join
    drop(sampler);
    assert!(
        elapsed < Duration::from_millis(100),
        "1000 reads took {elapsed:?} while collect was blocked"
    );
}

#[test]
fn first_sample_waits_a_full_interval_and_samples_never_come_early() {
    let interval = Duration::from_millis(150);
    let (collector, events) = Scripted::new();
    let sampler = start(collector, interval);
    let warm_up = match events.recv_timeout(Duration::from_secs(5)).unwrap() {
        Event::WarmUp(t) => t,
        other => panic!("expected warm-up first, got {other:?}"),
    };
    let collects = wait_for_collects(&events, 4);
    drop(sampler);
    assert!(collects[0] - warm_up >= interval, "warm-up was cut short");
    for pair in collects.windows(2) {
        assert!(
            pair[1] - pair[0] >= interval,
            "samples {:?} apart",
            pair[1] - pair[0]
        );
    }
}

#[test]
fn notifier_runs_after_each_snapshot_is_published() {
    let (collector, _events) = Scripted::new();
    let (seen_tx, seen_rx) = mpsc::channel();
    let reader_slot: std::sync::Arc<std::sync::OnceLock<SnapshotReader>> = Default::default();
    let slot = reader_slot.clone();
    let sampler = Sampler::start_with(collector, Duration::from_millis(20), move || {
        let published = slot.get().map(|r| r.snapshot());
        let _ = seen_tx.send(published);
    })
    .unwrap();
    reader_slot.set(sampler.reader()).ok().unwrap();
    let mut checked = 0;
    while checked < 3 {
        // Ignore notifications that raced ahead of the test installing the reader.
        if let Some(snapshot) = seen_rx.recv_timeout(Duration::from_secs(5)).unwrap() {
            assert!(snapshot.sampled_at.is_some(), "notified before publishing");
            checked += 1;
        }
    }
}

#[test]
fn a_panicking_collector_keeps_the_last_value_and_drop_does_not_panic() {
    let (mut collector, events) = Scripted::new();
    collector.panic_on_collect = Some(2);
    let sampler = start(collector, Duration::from_millis(20));
    wait_for_collects(&events, 2);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(sampler.snapshot().cpu_percent, Some(1.0));
    drop(sampler); // must not propagate the worker's panic
}

#[test]
fn sampled_at_is_stamped_by_the_sampler() {
    let (collector, events) = Scripted::new();
    let before = Instant::now();
    let sampler = start(collector, Duration::from_millis(20));
    wait_for_collects(&events, 2);
    std::thread::sleep(Duration::from_millis(5));
    let at = sampler.snapshot().sampled_at.expect("stamped");
    assert!(at > before && at <= Instant::now());
}
