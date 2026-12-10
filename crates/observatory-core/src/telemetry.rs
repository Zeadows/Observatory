//! Native CPU and RAM telemetry, sampled on one background thread.
//!
//! # Ownership model
//! - [`Sampler`] owns the worker thread. It is deliberately **not** `Clone`: dropping it
//!   stops the worker and joins it before `drop` returns.
//! - [`SnapshotReader`] is a cheap, cloneable, read-only handle to the latest [`Snapshot`]
//!   and the in-session [`History`]. Readers can never stop sampling, and they keep the last
//!   values after the sampler is gone.
//! - The worker holds the shared lock only to copy a finished [`Snapshot`] in and append it
//!   to the history, so reads never wait for a hardware query.
//!
//! # Adding a metric source
//! Implement [`Collector`] and start it with [`Sampler::start_with`]. Collectors run on the
//! worker thread only; they never touch the UI.
//!
//! # Units and sources
//! - `cpu_percent`: share of total CPU time spent busy over the last interval, 0–100, all
//!   logical CPUs combined. On Windows sysinfo derives it as `100 − \Processor(_Total)\% Idle
//!   Time` (PDH). Task Manager's headline figure uses "% Processor Utility", which includes
//!   frequency boost and often reads higher.
//! - `memory_*_bytes`: bytes. "Used" is total minus available (`GlobalMemoryStatusEx` on
//!   Windows), close to Task Manager's "In use"; standby cache counts as available.
//! - `gpu`: the latest reading from [`crate::gpu`], copied in at each sample when the collector
//!   was given a GPU reader (see [`SystemCollector::with_gpu`]). `None` when there is no GPU
//!   reader or its reading is stale.

use crate::gpu::{GpuReader, GpuReading};
use crate::history::History;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use sysinfo::System;

/// Time between samples of the native system collector.
pub const SAMPLE_INTERVAL: Duration = Duration::from_millis(500);

// CPU usage is meaningless if sampled faster than sysinfo's minimum interval.
const _: () =
    assert!(SAMPLE_INTERVAL.as_millis() >= sysinfo::MINIMUM_CPU_UPDATE_INTERVAL.as_millis());

/// Human-readable origin of the CPU reading, for display next to the value.
pub const CPU_SOURCE: &str = if cfg!(windows) {
    "sysinfo 0.37 · Windows PDH (100 − % Idle Time)"
} else {
    "sysinfo 0.37 · OS CPU time counters"
};

/// Human-readable origin of the RAM readings, for display next to the values.
pub const MEMORY_SOURCE: &str = if cfg!(windows) {
    "sysinfo 0.37 · GlobalMemoryStatusEx (total − available)"
} else {
    "sysinfo 0.37 · OS memory counters (total − available)"
};

/// One set of measurements. `None` always means "unavailable", never zero.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Snapshot {
    /// Busy CPU share, 0–100 %.
    pub cpu_percent: Option<f32>,
    /// Physical memory in use, bytes.
    pub memory_used_bytes: Option<u64>,
    /// Installed physical memory visible to the OS, bytes.
    pub memory_total_bytes: Option<u64>,
    /// When the sampler published this snapshot. `None` until the first sample.
    pub sampled_at: Option<Instant>,
    /// First GPU's reading, if GPU telemetry is enabled and fresh.
    pub gpu: Option<GpuReading>,
}

impl Snapshot {
    /// RAM in use as a percentage of total, or `None` if either value is missing or invalid.
    pub fn memory_percent(&self) -> Option<f64> {
        let used = self.memory_used_bytes?;
        let total = self.memory_total_bytes?;

        if total == 0 || used > total {
            return None;
        }

        Some(used as f64 / total as f64 * 100.0)
    }
}

/// Builds a [`Snapshot`] from raw readings, dropping any value that cannot be right.
/// `sampled_at` is left `None`; the sampler stamps it when publishing.
pub fn validated(cpu_percent: f32, cpu_count: usize, used: u64, total: u64) -> Snapshot {
    let cpu_valid =
        cpu_count > 0 && cpu_percent.is_finite() && (0.0..=100.0).contains(&cpu_percent);
    let memory_valid = total > 0 && used <= total;
    Snapshot {
        cpu_percent: cpu_valid.then_some(cpu_percent),
        memory_used_bytes: memory_valid.then_some(used),
        memory_total_bytes: memory_valid.then_some(total),
        sampled_at: None,
        gpu: None,
    }
}

/// A source of measurements, polled on the sampler's worker thread.
pub trait Collector: Send + 'static {
    /// Called once before the first [`Collector::collect`]; the sampler then waits one full
    /// interval. Use it to take baselines (CPU usage is a difference between two reads).
    fn warm_up(&mut self) {}

    /// Takes one measurement. `sampled_at` in the result is ignored and overwritten.
    fn collect(&mut self) -> Snapshot;
}

/// Native CPU and RAM collector backed by one long-lived [`sysinfo::System`], optionally
/// adding the latest GPU reading.
pub struct SystemCollector {
    system: System,
    gpu: Option<GpuReader>,
}

impl SystemCollector {
    /// Creates the collector without querying hardware yet.
    pub fn new() -> Self {
        Self {
            system: System::new(),
            gpu: None,
        }
    }

    /// Also copies the latest reading from `gpu` into every snapshot. Never blocks on the GPU.
    pub fn with_gpu(mut self, gpu: GpuReader) -> Self {
        self.gpu = Some(gpu);
        self
    }
}

impl Default for SystemCollector {
    fn default() -> Self {
        Self::new()
    }
}

impl Collector for SystemCollector {
    fn warm_up(&mut self) {
        self.system.refresh_cpu_usage();
    }

    fn collect(&mut self) -> Snapshot {
        self.system.refresh_cpu_usage();
        self.system.refresh_memory();
        let mut snapshot = validated(
            self.system.global_cpu_usage(),
            self.system.cpus().len(),
            self.system.used_memory(),
            self.system.total_memory(),
        );
        snapshot.gpu = self.gpu.as_ref().and_then(|g| g.latest(Instant::now()));
        snapshot
    }
}

/// What the worker publishes: the newest snapshot and every snapshot of this session.
#[derive(Default)]
struct Published {
    latest: Snapshot,
    history: History,
}

/// Cloneable read-only access to the latest [`Snapshot`] and the in-session [`History`].
/// Never blocks on hardware.
#[derive(Clone, Default)]
pub struct SnapshotReader {
    shared: Arc<Mutex<Published>>,
}

impl SnapshotReader {
    /// A copy of the most recently published snapshot.
    pub fn snapshot(&self) -> Snapshot {
        lock(&self.shared).latest
    }

    /// A copy of this session's history (bounded; see [`crate::history::HISTORY_CAPACITY`]).
    pub fn history(&self) -> History {
        lock(&self.shared).history.clone()
    }
}

/// Locks even if a panicking thread poisoned the mutex; the data is always valid.
fn lock(shared: &Mutex<Published>) -> MutexGuard<'_, Published> {
    shared
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Owns the background sampling thread. Dropping it stops and joins the thread.
///
/// [`Sampler::pause`] stops sampling (the thread sleeps until [`Sampler::resume`] or drop), so
/// an app whose window is hidden costs nothing here. The history keeps its earlier samples and
/// simply has a gap for the paused time.
///
/// `Sampler` cannot be cloned; share data through [`Sampler::reader`] instead:
///
/// ```compile_fail
/// let sampler = observatory::telemetry::Sampler::start();
/// let copy = sampler.clone(); // error: `Sampler` is not `Clone`
/// ```
pub struct Sampler {
    reader: SnapshotReader,
    /// Dropping this sender wakes the worker and tells it to exit; a message nudges it to look
    /// at `paused` again.
    stop: Option<Sender<()>>,
    paused: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Sampler {
    /// Starts the native CPU/RAM sampler at [`SAMPLE_INTERVAL`].
    ///
    /// # Panics
    /// If the OS refuses to create a thread. Use [`Sampler::start_with`] to handle that.
    pub fn start() -> Self {
        Self::start_with(SystemCollector::new(), SAMPLE_INTERVAL, || {})
            .expect("failed to spawn telemetry thread")
    }

    /// Starts `collector` on a named background thread, sampling every `interval`.
    ///
    /// `on_sample` runs on the worker thread right after each snapshot is published, for
    /// example to ask the GUI to repaint. It must be quick and must not block.
    pub fn start_with(
        mut collector: impl Collector,
        interval: Duration,
        on_sample: impl Fn() + Send + 'static,
    ) -> io::Result<Self> {
        let reader = SnapshotReader::default();
        let shared = Arc::clone(&reader.shared);
        let (stop, stop_rx) = mpsc::channel();
        let paused = Arc::new(AtomicBool::new(false));
        let paused_flag = Arc::clone(&paused);

        let worker = thread::Builder::new()
            .name("observatory-telemetry".into())
            .spawn(move || {
                collector.warm_up();
                loop {
                    match wait_or_stop(&stop_rx, interval, &paused_flag) {
                        Wake::Stop => break,
                        // A new baseline, so the first sample after a pause does not average
                        // the whole paused time.
                        Wake::Resumed => {
                            collector.warm_up();
                            continue;
                        }
                        Wake::Sample => {}
                    }
                    let mut snapshot = collector.collect();
                    snapshot.sampled_at = Some(Instant::now());
                    {
                        let mut published = lock(&shared);
                        published.latest = snapshot;
                        published.history.push(snapshot);
                    }
                    on_sample();
                }
            })?;

        Ok(Self {
            reader,
            stop: Some(stop),
            paused,
            worker: Some(worker),
        })
    }

    /// Stops sampling until [`Sampler::resume`]. Takes effect at once: no sample is taken
    /// after this returns (one already being taken may still be published). Idempotent.
    pub fn pause(&self) {
        if !self.paused.swap(true, Ordering::SeqCst) {
            self.nudge();
        }
    }

    /// Starts sampling again after [`Sampler::pause`]: a fresh baseline, then one sample per
    /// interval. Idempotent.
    pub fn resume(&self) {
        if self.paused.swap(false, Ordering::SeqCst) {
            self.nudge();
        }
    }

    /// Whether [`Sampler::pause`] is in effect.
    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    fn nudge(&self) {
        if let Some(stop) = &self.stop {
            let _ = stop.send(());
        }
    }

    /// A copy of the most recently published snapshot. Never blocks on hardware.
    pub fn snapshot(&self) -> Snapshot {
        self.reader.snapshot()
    }

    /// A copy of this session's history. Never blocks on hardware.
    pub fn history(&self) -> History {
        self.reader.history()
    }

    /// A read-only handle that stays valid after the sampler is dropped.
    pub fn reader(&self) -> SnapshotReader {
        self.reader.clone()
    }
}

/// How a wait between samples ended.
#[derive(Debug, PartialEq, Eq)]
enum Wake {
    /// The interval passed: take a sample.
    Sample,
    /// A pause ended: take a new baseline, then wait a full interval.
    Resumed,
    /// The sampler was dropped.
    Stop,
}

/// Sleeps for at least `interval` unless a stop is requested first. While `paused` it sleeps
/// without a timeout until it is resumed or stopped.
fn wait_or_stop(stop: &Receiver<()>, interval: Duration, paused: &AtomicBool) -> Wake {
    let deadline = Instant::now() + interval;
    loop {
        if paused.load(Ordering::SeqCst) {
            loop {
                if stop.recv().is_err() {
                    return Wake::Stop;
                }
                if !paused.load(Ordering::SeqCst) {
                    return Wake::Resumed;
                }
            }
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Wake::Sample;
        }
        match stop.recv_timeout(remaining) {
            // Re-check: never wake early. A message is a pause or resume nudge.
            Err(RecvTimeoutError::Timeout) | Ok(()) => continue,
            Err(RecvTimeoutError::Disconnected) => return Wake::Stop,
        }
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        drop(self.stop.take()); // disconnects the channel, waking the worker immediately
        if let Some(worker) = self.worker.take() {
            // A collector panic already ended the thread; there is nothing left to clean up.
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod pause_tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    /// Counts warm-ups and collections.
    struct Counting {
        warm_ups: Arc<AtomicUsize>,
        collects: Arc<AtomicUsize>,
    }

    impl Collector for Counting {
        fn warm_up(&mut self) {
            self.warm_ups.fetch_add(1, Ordering::SeqCst);
        }
        fn collect(&mut self) -> Snapshot {
            self.collects.fetch_add(1, Ordering::SeqCst);
            Snapshot {
                cpu_percent: Some(1.0),
                ..Snapshot::default()
            }
        }
    }

    fn counting() -> (Counting, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        let warm_ups = Arc::new(AtomicUsize::new(0));
        let collects = Arc::new(AtomicUsize::new(0));
        let c = Counting {
            warm_ups: Arc::clone(&warm_ups),
            collects: Arc::clone(&collects),
        };
        (c, warm_ups, collects)
    }

    fn wait_until(what: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !what() {
            assert!(Instant::now() < deadline, "timed out");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_paused_sampler_takes_no_samples_and_resumes_with_a_new_baseline() {
        let (collector, warm_ups, collects) = counting();
        let sampler = Sampler::start_with(collector, Duration::from_millis(10), || {}).unwrap();
        wait_until(|| collects.load(Ordering::SeqCst) >= 2);
        sampler.pause();
        assert!(sampler.is_paused());
        // At most one sample that was already being taken.
        thread::sleep(Duration::from_millis(30));
        let paused_at = collects.load(Ordering::SeqCst);
        thread::sleep(Duration::from_millis(150));
        assert_eq!(
            collects.load(Ordering::SeqCst),
            paused_at,
            "sampled while paused"
        );
        let history = sampler.history().len();

        sampler.resume();
        assert!(!sampler.is_paused());
        wait_until(|| collects.load(Ordering::SeqCst) >= paused_at + 2);
        assert_eq!(
            warm_ups.load(Ordering::SeqCst),
            2,
            "one warm-up at start, one on resume"
        );
        assert!(sampler.history().len() > history, "the history carries on");
    }

    #[test]
    fn pause_and_resume_are_idempotent_and_a_paused_sampler_still_drops_promptly() {
        let (collector, _, collects) = counting();
        let sampler = Sampler::start_with(collector, Duration::from_millis(10), || {}).unwrap();
        sampler.pause();
        sampler.pause();
        sampler.resume();
        sampler.resume();
        wait_until(|| collects.load(Ordering::SeqCst) >= 1);
        sampler.pause();
        let started = Instant::now();
        drop(sampler);
        assert!(started.elapsed() < Duration::from_secs(1));
    }
}
