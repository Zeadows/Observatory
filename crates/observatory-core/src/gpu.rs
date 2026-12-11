//! Read-only NVIDIA GPU telemetry from `nvidia-smi`.
//!
//! # Why one long-running `nvidia-smi`
//! A one-shot `nvidia-smi` query costs ~47 ms of CPU (measured), which is ~5 % of a core at one
//! query a second. Loop mode (`-lms 1000`) keeps NVML open and prints one CSV line per GPU each
//! second for a small fraction of that. The process is started with
//! [`crate::child::spawn_supervised`], so it can never outlive Observatory.
//!
//! # Read-only
//! Only `--query-gpu` fields are requested. Nothing here changes clocks, power limits or any
//! other GPU setting.
//!
//! # Units
//! - `utilization_percent`: share of the last sample period in which a kernel ran, 0–100.
//! - Memory: nvidia-smi reports MiB; stored here as bytes (× 1024²).
//! - `temperature_c`: core temperature, °C. `power_watts`: board power draw, W.
//!
//! Unsupported fields (`[N/A]`, `[Not Supported]`) become `None`, never zero.

use crate::child::spawn_supervised;
use std::io::{self, BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Human-readable origin of the GPU readings.
pub const GPU_SOURCE: &str = "nvidia-smi · NVML query loop (1 s)";

/// Fields requested from nvidia-smi, in the order [`parse_line`] expects.
pub const QUERY_FIELDS: &str =
    "index,name,utilization.gpu,memory.used,memory.total,temperature.gpu,power.draw";

/// A reading older than this is treated as unavailable.
pub const GPU_STALE_AFTER: Duration = Duration::from_secs(3);

/// Wait before restarting nvidia-smi after it stops unexpectedly.
const RESTART_DELAY: Duration = Duration::from_secs(15);

const BYTES_PER_MIB: u64 = 1024 * 1024;

/// One GPU measurement. `None` always means unavailable, never zero.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuReading {
    pub utilization_percent: Option<f32>,
    pub memory_used_bytes: Option<u64>,
    pub memory_total_bytes: Option<u64>,
    pub temperature_c: Option<f32>,
    pub power_watts: Option<f32>,
}

impl GpuReading {
    /// VRAM in use as a percentage of total, or `None` if either is missing or invalid.
    pub fn memory_percent(&self) -> Option<f64> {
        let used = self.memory_used_bytes?;
        let total = self.memory_total_bytes?;
        (total > 0 && used <= total).then(|| used as f64 / total as f64 * 100.0)
    }
}

/// One parsed CSV line: which GPU, its name, and its reading.
#[derive(Clone, Debug, PartialEq)]
pub struct GpuLine {
    pub index: u32,
    pub name: String,
    pub reading: GpuReading,
}

fn number(field: &str) -> Option<f64> {
    field.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Parses one line of `--query-gpu=<QUERY_FIELDS> --format=csv,noheader,nounits` output.
/// Returns `None` for anything that is not a data line (for example an error message).
/// Values outside their possible range are dropped individually.
pub fn parse_line(line: &str) -> Option<GpuLine> {
    let fields: Vec<&str> = line.trim().split(',').map(str::trim).collect();
    let [index, name, util, used, total, temp, power] = fields[..] else {
        return None;
    };
    let index = index.parse::<u32>().ok()?;
    let percent = |v: f64| (0.0..=100.0).contains(&v).then_some(v as f32);
    let mib = |v: f64| (v >= 0.0).then(|| (v * BYTES_PER_MIB as f64).round() as u64);
    let (used, total) = match (number(used).and_then(mib), number(total).and_then(mib)) {
        (Some(u), Some(t)) if t > 0 && u <= t => (Some(u), Some(t)),
        (_, t) => (None, t.filter(|t| *t > 0)),
    };
    Some(GpuLine {
        index,
        name: name.to_string(),
        reading: GpuReading {
            utilization_percent: number(util).and_then(percent),
            memory_used_bytes: used,
            memory_total_bytes: total,
            temperature_c: number(temp)
                .filter(|t| (-50.0..=150.0).contains(t))
                .map(|t| t as f32),
            power_watts: number(power)
                .filter(|p| (0.0..=f64::from(f32::MAX)).contains(p))
                .map(|p| p as f32),
        },
    })
}

/// Whether GPU telemetry is working, and why not if it isn't.
#[derive(Clone, Debug, PartialEq)]
pub enum GpuState {
    /// nvidia-smi has been started; no reading yet.
    Starting,
    /// Readings are arriving.
    Running,
    /// No readings, with a plain-words reason for the user.
    Unavailable(String),
}

/// Descriptive GPU facts that do not change every sample.
#[derive(Clone, Debug, PartialEq)]
pub struct GpuInfo {
    pub state: GpuState,
    /// Name of the GPU being reported (the first one, index 0).
    pub name: Option<String>,
    /// Number of GPUs nvidia-smi reports. Only the first is shown for now.
    pub count: usize,
    /// The machine has no `nvidia-smi`, so there is no NVIDIA card to read. Every other
    /// [`GpuState::Unavailable`] may be temporary and says nothing about the hardware.
    pub absent: bool,
}

/// A point on the running GPU energy estimate. Points spanning a gap cannot be compared.
#[derive(Clone, Copy)]
pub struct EnergyPoint {
    epoch: u64,
    joules: f64,
}

impl EnergyPoint {
    pub fn watt_hours_since(self, start: Self) -> Option<f64> {
        (self.epoch == start.epoch && self.joules >= start.joules)
            .then_some((self.joules - start.joules) / 3600.0)
    }
}

/// Sums disjoint active intervals. A missing sample or a gap invalidates the estimate.
#[derive(Default)]
pub struct ActiveEnergy {
    start: Option<Option<EnergyPoint>>,
    watt_hours: Option<f64>,
    missing_samples: bool,
}

impl ActiveEnergy {
    pub fn begin(&mut self, point: Option<EnergyPoint>) {
        self.start.get_or_insert(point);
    }

    pub fn end(&mut self, point: Option<EnergyPoint>) {
        let Some(start) = self.start.take() else {
            return;
        };
        match point.and_then(|end| end.watt_hours_since(start?)) {
            Some(used) => self.watt_hours = Some(self.watt_hours.unwrap_or_default() + used),
            None => self.missing_samples = true,
        }
    }

    pub fn watt_hours(&self) -> Option<f64> {
        self.watt_hours.filter(|_| !self.missing_samples)
    }
}

#[derive(Default)]
struct PowerIntegral {
    epoch: u64,
    joules: f64,
    last: Option<(Instant, f64)>,
}

impl PowerIntegral {
    fn point(&self, now: Instant) -> Option<EnergyPoint> {
        let (at, watts) = self.last?;
        let elapsed = now.saturating_duration_since(at);
        (elapsed < GPU_STALE_AFTER).then_some(EnergyPoint {
            epoch: self.epoch,
            joules: self.joules + watts * elapsed.as_secs_f64(),
        })
    }

    fn clear(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.joules = 0.0;
        self.last = None;
    }

    fn sample(&mut self, now: Instant, watts: Option<f32>) {
        match (self.point(now), watts) {
            (Some(point), Some(_)) => self.joules = point.joules,
            _ => self.clear(),
        }
        self.last = watts.map(|watts| (now, f64::from(watts)));
    }
}

struct Shared {
    power: PowerIntegral,
    info: GpuInfo,
    latest: Option<(Instant, GpuReading)>,
    /// The running nvidia-smi, kept here so `GpuMonitor::drop` can kill it.
    child: Option<Child>,
    stopping: bool,
    /// Set by [`GpuMonitor::pause`]: nvidia-smi is not running and is not restarted until
    /// [`GpuMonitor::resume`].
    paused: bool,
    /// How many times [`GpuMonitor::pause`] took effect. A run that ends after this changed was
    /// ended by a pause, even if a quick resume has already cleared `paused`.
    pauses: u64,
}

/// Cloneable, read-only access to the latest GPU reading. Never blocks on the GPU.
#[derive(Clone)]
pub struct GpuReader {
    shared: Arc<Mutex<Shared>>,
}

impl GpuReader {
    /// The latest reading for GPU 0 if it is fresher than [`GPU_STALE_AFTER`].
    pub fn latest(&self, now: Instant) -> Option<GpuReading> {
        let (at, reading) = lock(&self.shared).latest?;
        (now.saturating_duration_since(at) < GPU_STALE_AFTER).then_some(reading)
    }

    pub fn energy_point(&self) -> Option<EnergyPoint> {
        let shared = lock(&self.shared);
        shared.power.point(Instant::now())
    }

    pub fn info(&self) -> GpuInfo {
        lock(&self.shared).info.clone()
    }
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(|p| p.into_inner())
}

/// Owns the nvidia-smi process and the thread that reads it. Dropping it stops both.
pub struct GpuMonitor {
    reader: GpuReader,
    stop: Option<Sender<()>>,
    worker: Option<JoinHandle<()>>,
}

impl GpuMonitor {
    /// Starts `nvidia-smi` in loop mode. Never fails: problems show up as
    /// [`GpuState::Unavailable`] with a reason.
    pub fn start() -> Self {
        Self::start_with(|| {
            let mut cmd = Command::new("nvidia-smi");
            cmd.arg(format!("--query-gpu={QUERY_FIELDS}")).args([
                "--format=csv,noheader,nounits",
                "-lms",
                "1000",
            ]);
            cmd
        })
    }

    /// Starts the monitor with a custom command (tests use a fake GPU tool).
    pub fn start_with(make_command: impl Fn() -> Command + Send + 'static) -> Self {
        let shared = Arc::new(Mutex::new(Shared {
            power: PowerIntegral::default(),
            info: GpuInfo {
                state: GpuState::Starting,
                name: None,
                count: 0,
                absent: false,
            },
            latest: None,
            child: None,
            stopping: false,
            paused: false,
            pauses: 0,
        }));
        let reader = GpuReader {
            shared: Arc::clone(&shared),
        };
        let (stop, stop_rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("observatory-gpu".into())
            .spawn(move || run(&shared, &stop_rx, &make_command));
        let worker = match worker {
            Ok(w) => Some(w),
            Err(err) => {
                lock(&reader.shared).info.state =
                    GpuState::Unavailable(format!("could not start the GPU reader thread: {err}"));
                None
            }
        };
        Self {
            reader,
            stop: Some(stop),
            worker,
        }
    }

    pub fn reader(&self) -> GpuReader {
        self.reader.clone()
    }

    /// Ends nvidia-smi and keeps it stopped until [`GpuMonitor::resume`] (for example while
    /// the app's window is hidden). The reading is dropped; a running monitor reports
    /// `Starting` again until the next line arrives after resuming. Idempotent.
    pub fn pause(&self) {
        let mut shared = lock(&self.reader.shared);
        if shared.paused {
            return;
        }
        shared.paused = true;
        shared.pauses += 1;
        shared.latest = None;
        shared.power.clear();
        if shared.info.state == GpuState::Running {
            shared.info.state = GpuState::Starting;
        }
        if let Some(child) = shared.child.as_mut() {
            let _ = child.kill(); // ends the reader's blocking read with EOF
        }
    }

    /// Starts nvidia-smi again after [`GpuMonitor::pause`]. Idempotent.
    pub fn resume(&self) {
        {
            let mut shared = lock(&self.reader.shared);
            if !shared.paused {
                return;
            }
            shared.paused = false;
        }
        if let Some(stop) = &self.stop {
            let _ = stop.send(()); // wakes the worker's paused wait
        }
    }

    /// Whether [`GpuMonitor::pause`] is in effect.
    pub fn is_paused(&self) -> bool {
        lock(&self.reader.shared).paused
    }
}

impl Drop for GpuMonitor {
    fn drop(&mut self) {
        {
            let mut shared = lock(&self.reader.shared);
            shared.stopping = true;
            if let Some(child) = shared.child.as_mut() {
                let _ = child.kill(); // ends the reader's blocking read with EOF
            }
        }
        drop(self.stop.take()); // wakes a restart wait
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn set_state(shared: &Mutex<Shared>, state: GpuState) {
    lock(shared).info.state = state;
}

/// Worker loop: run nvidia-smi, read its lines, restart after an unexpected stop.
fn run(shared: &Mutex<Shared>, stop: &Receiver<()>, make_command: &dyn Fn() -> Command) {
    loop {
        if !wait_while_paused(shared, stop) {
            return;
        }
        let mut cmd = make_command();
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = match spawn_supervised(&mut cmd) {
            Ok(child) => child,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                lock(shared).info.absent = true;
                set_state(
                    shared,
                    GpuState::Unavailable(
                        "nvidia-smi was not found. GPU telemetry needs an NVIDIA driver.".into(),
                    ),
                );
                return; // permanent: no point retrying
            }
            Err(err) => {
                set_state(
                    shared,
                    GpuState::Unavailable(format!("nvidia-smi could not start: {err}")),
                );
                if !wait_or_stop(stop, RESTART_DELAY) {
                    return;
                }
                continue;
            }
        };
        let stdout = child.stdout.take();
        let pauses_at_start = {
            let mut s = lock(shared);
            if s.stopping || s.paused {
                let _ = child.kill();
                let _ = child.wait();
                if s.stopping {
                    return;
                }
                continue; // paused while it started: wait at the top of the loop
            }
            s.child = Some(child);
            s.pauses
        };

        let last_other_line = stdout
            .map(|out| read_lines(shared, out))
            .unwrap_or_default();

        let child = lock(shared).child.take();
        let status = child.and_then(|mut c| {
            let _ = c.kill();
            c.wait().ok()
        });
        {
            let s = lock(shared);
            if s.stopping {
                return;
            }
            if s.paused || s.pauses != pauses_at_start {
                // Ended by pause(), not a failure. A quick resume may already have cleared
                // `paused`; its wake-up nudge is stale now, so drop it before restarting.
                drop(s);
                while stop.try_recv().is_ok() {}
                continue;
            }
        }
        let reason = match (last_other_line, status) {
            (Some(line), _) => format!("nvidia-smi stopped: {line}"),
            (None, Some(status)) => format!("nvidia-smi stopped ({status})"),
            (None, None) => "nvidia-smi stopped".to_string(),
        };
        {
            let mut s = lock(shared);
            s.info.state = GpuState::Unavailable(reason);
            s.latest = None;
            s.power.clear();
        }
        if !wait_or_stop(stop, RESTART_DELAY) {
            return;
        }
    }
}

/// Reads until EOF, publishing GPU 0's readings. Returns the last non-data line, which is
/// usually nvidia-smi's own explanation when it fails (e.g. "No devices were found").
fn read_lines(shared: &Mutex<Shared>, out: impl io::Read) -> Option<String> {
    let mut last_other = None;
    let mut max_index_seen = None::<u32>;
    for line in BufReader::new(out).lines() {
        let Ok(line) = line else { break };
        match parse_line(&line) {
            Some(parsed) => {
                max_index_seen = Some(max_index_seen.map_or(parsed.index, |m| m.max(parsed.index)));
                let mut s = lock(shared);
                s.info.count = max_index_seen.map_or(0, |m| m as usize + 1);
                if parsed.index == 0 && !s.paused && !s.stopping {
                    let now = Instant::now();
                    s.power.sample(now, parsed.reading.power_watts);
                    s.latest = Some((now, parsed.reading));
                    s.info.name = Some(parsed.name);
                    s.info.state = GpuState::Running;
                }
            }
            None if !line.trim().is_empty() => last_other = Some(line.trim().to_string()),
            None => {}
        }
    }
    last_other
}

/// Waits `interval` before a restart. `false` when the monitor was dropped; a resume nudge
/// ends the wait early.
fn wait_or_stop(stop: &Receiver<()>, interval: Duration) -> bool {
    !matches!(
        stop.recv_timeout(interval),
        Err(RecvTimeoutError::Disconnected)
    )
}

/// Sleeps while the monitor is paused. `false` when it was dropped meanwhile.
fn wait_while_paused(shared: &Mutex<Shared>, stop: &Receiver<()>) -> bool {
    while lock(shared).paused {
        if stop.recv().is_err() {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1024 * 1024;

    #[test]
    fn integrates_board_power_and_refuses_gaps() {
        let now = Instant::now();
        let mut power = PowerIntegral::default();
        power.sample(now, Some(180.0));
        let start = power.point(now).unwrap();
        power.sample(now + Duration::from_secs(1), Some(360.0));
        let end = power.point(now + Duration::from_secs(2)).unwrap();
        assert_eq!(end.watt_hours_since(start), Some(0.15));
        assert!(power.point(now + Duration::from_secs(4)).is_none());
        power.sample(now + Duration::from_secs(4), Some(360.0));
        let resumed = power.point(now + Duration::from_secs(4)).unwrap();
        assert_eq!(resumed.watt_hours_since(start), None);
        power.sample(now + Duration::from_secs(5), None);
        assert!(power.point(now + Duration::from_secs(5)).is_none());
    }

    #[test]
    fn active_energy_excludes_pauses_and_requires_samples_in_every_active_interval() {
        let now = Instant::now();
        let at = |seconds| now + Duration::from_secs(seconds);
        let mut power = PowerIntegral::default();
        let mut energy = ActiveEnergy::default();
        assert_eq!(energy.watt_hours(), None);

        power.sample(at(0), Some(180.0));
        energy.begin(power.point(at(0)));
        energy.end(power.point(at(1)));
        assert_eq!(energy.watt_hours(), Some(0.05));

        // The pause may even span a gap. Only the active intervals need valid samples.
        power.sample(at(12), Some(360.0));
        energy.begin(power.point(at(12)));
        energy.end(power.point(at(13)));
        assert!((energy.watt_hours().unwrap() - 0.15).abs() < 1e-10);

        energy.begin(power.point(at(13)));
        power.sample(at(14), None);
        energy.end(power.point(at(14)));
        assert_eq!(energy.watt_hours(), None);
    }

    #[test]
    fn parses_a_sample_nvidia_smi_line() {
        let line =
            parse_line("0, NVIDIA GeForce Example 100, 1, 1800, 10240, 53.38, 32.78").unwrap();
        assert_eq!(line.index, 0);
        assert_eq!(line.name, "NVIDIA GeForce Example 100");
        let r = line.reading;
        assert_eq!(r.utilization_percent, Some(1.0));
        assert_eq!(r.memory_used_bytes, Some(1800 * MIB));
        assert_eq!(r.memory_total_bytes, Some(10240 * MIB));
        assert_eq!(r.temperature_c, Some(53.38));
        assert_eq!(r.power_watts, Some(32.78));
        let pct = r.memory_percent().unwrap();
        assert!((pct - 17.578).abs() < 0.01, "{pct}");
    }

    #[test]
    fn unsupported_fields_are_none_not_zero() {
        let r = parse_line("1, Tesla T4, [N/A], 100, 15360, [Not Supported], [N/A]")
            .unwrap()
            .reading;
        assert_eq!(r.utilization_percent, None);
        assert_eq!(r.temperature_c, None);
        assert_eq!(r.power_watts, None);
        assert_eq!(r.memory_used_bytes, Some(100 * MIB));
    }

    #[test]
    fn impossible_values_are_dropped() {
        let r = parse_line("0, X, 140, 20000, 10240, 400, -5")
            .unwrap()
            .reading;
        assert_eq!(r.utilization_percent, None, "over 100 %");
        assert_eq!(r.memory_used_bytes, None, "used > total");
        assert_eq!(
            r.memory_total_bytes,
            Some(10240 * MIB),
            "total alone is still valid"
        );
        assert_eq!(r.memory_percent(), None);
        assert_eq!(r.temperature_c, None);
        assert_eq!(r.power_watts, None);
    }

    #[test]
    fn non_data_lines_are_rejected() {
        for line in [
            "",
            "No devices were found",
            "Field \"bogus\" is not a valid field to query.",
            "0, only, three",
            "x, name, 1, 2, 3, 4, 5",
        ] {
            assert_eq!(parse_line(line), None, "{line:?}");
        }
    }

    #[test]
    fn stale_readings_are_unavailable() {
        let reader = GpuReader {
            shared: Arc::new(Mutex::new(Shared {
                power: PowerIntegral::default(),
                info: GpuInfo {
                    state: GpuState::Running,
                    name: None,
                    count: 1,
                    absent: false,
                },
                latest: Some((Instant::now(), GpuReading::default())),
                child: None,
                stopping: false,
                paused: false,
                pauses: 0,
            })),
        };
        let now = Instant::now();
        assert!(reader.latest(now).is_some());
        assert!(reader.latest(now + GPU_STALE_AFTER).is_none());
    }

    #[test]
    fn missing_tool_is_reported_in_plain_words() {
        let monitor = GpuMonitor::start_with(|| Command::new("observatory-no-such-gpu-tool"));
        let reader = monitor.reader();
        let deadline = Instant::now() + Duration::from_secs(5);
        while reader.info().state == GpuState::Starting && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        match reader.info().state {
            GpuState::Unavailable(reason) => assert!(reason.contains("not found"), "{reason}"),
            other => panic!("expected Unavailable, got {other:?}"),
        }
        assert_eq!(reader.latest(Instant::now()), None);
        assert!(reader.info().absent);
    }

    /// A stand-in for nvidia-smi: one process that prints `lines`, then keeps running for 30 s
    /// (Windows: PowerShell; Linux, S9: `sh` that becomes `sleep`, so it stays one process).
    #[cfg(any(windows, target_os = "linux"))]
    fn fake_tool(lines: &[&str]) -> Command {
        #[cfg(windows)]
        {
            let quoted: Vec<String> = lines.iter().map(|l| format!("'{l}'")).collect();
            let script = format!("{}; Start-Sleep 30", quoted.join("; "));
            let mut cmd = Command::new("powershell");
            cmd.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
            cmd
        }
        #[cfg(target_os = "linux")]
        {
            let quoted: Vec<String> = lines.iter().map(|l| format!("'{l}'")).collect();
            let script = format!("printf '%s\\n' {}; exec sleep 30", quoted.join(" "));
            let mut cmd = Command::new("sh");
            cmd.args(["-c", &script]);
            cmd
        }
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn reads_lines_from_a_fake_tool_and_stops_cleanly() {
        // One process (like nvidia-smi) that prints two GPUs' lines, then keeps running.
        let monitor = GpuMonitor::start_with(|| {
            fake_tool(&[
                "0, Fake GPU, 42, 512, 1024, 50, 100",
                "1, Second, 0, 0, 1024, 40, 10",
            ])
        });
        let reader = monitor.reader();
        let deadline = Instant::now() + Duration::from_secs(20);
        while reader.info().count < 2 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        let info = reader.info();
        assert_eq!(info.state, GpuState::Running);
        assert_eq!(info.name.as_deref(), Some("Fake GPU"));
        assert_eq!(info.count, 2);
        let r = reader.latest(Instant::now()).expect("fresh reading");
        assert_eq!(r.utilization_percent, Some(42.0));
        assert_eq!(r.memory_percent(), Some(50.0));

        let started = Instant::now();
        drop(monitor); // must kill the tool and join promptly, not wait 30 s
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "{:?}",
            started.elapsed()
        );
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn pause_ends_the_tool_and_resume_starts_it_again() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let starts = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&starts);
        let monitor = GpuMonitor::start_with(move || {
            counted.fetch_add(1, Ordering::SeqCst);
            fake_tool(&["0, Fake GPU, 42, 512, 1024, 50, 100"])
        });
        let reader = monitor.reader();
        let wait_for = |state: GpuState| {
            let deadline = Instant::now() + Duration::from_secs(20);
            while reader.info().state != state && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(reader.info().state, state);
        };
        wait_for(GpuState::Running);
        assert_eq!(starts.load(Ordering::SeqCst), 1);

        monitor.pause();
        assert!(monitor.is_paused());
        assert_eq!(reader.info().state, GpuState::Starting);
        assert_eq!(reader.latest(Instant::now()), None);
        // The tool was killed (its child slot empties) and nothing restarts it while paused.
        let deadline = Instant::now() + Duration::from_secs(5);
        while lock(&reader.shared).child.is_some() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(
            lock(&reader.shared).child.is_none(),
            "nvidia-smi still running"
        );
        thread::sleep(Duration::from_millis(300));
        assert_eq!(starts.load(Ordering::SeqCst), 1, "restarted while paused");

        monitor.resume();
        assert!(!monitor.is_paused());
        wait_for(GpuState::Running);
        assert_eq!(starts.load(Ordering::SeqCst), 2);

        monitor.pause();
        let started = Instant::now();
        drop(monitor); // a paused monitor still stops promptly
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn a_quick_minimise_and_restore_never_reports_the_tool_as_stopped() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let starts = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&starts);
        let monitor = GpuMonitor::start_with(move || {
            counted.fetch_add(1, Ordering::SeqCst);
            fake_tool(&["0, Fake GPU, 42, 512, 1024, 50, 100"])
        });
        let reader = monitor.reader();
        // Watches every state until Running comes back; Unavailable must never appear.
        let watch_until_running = |round: usize| {
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                let state = reader.info().state;
                assert!(
                    !matches!(state, GpuState::Unavailable(_)),
                    "round {round}: {state:?}"
                );
                if state == GpuState::Running {
                    return;
                }
                assert!(Instant::now() < deadline, "round {round}: never ran again");
                thread::sleep(Duration::from_millis(2));
            }
        };
        watch_until_running(0);
        for round in 1..=3 {
            // Resume straight after pause: the killed tool has not been reaped yet.
            monitor.pause();
            monitor.resume();
            watch_until_running(round);
            assert_eq!(starts.load(Ordering::SeqCst), round + 1, "round {round}");
        }
        // The restart came from the resume, not the failure path's restart delay.
        thread::sleep(Duration::from_millis(300));
        assert_eq!(reader.info().state, GpuState::Running);
        assert_eq!(starts.load(Ordering::SeqCst), 4);
    }
}
