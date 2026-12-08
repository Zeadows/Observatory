//! Bridges `observatory-core` telemetry to the webview.
//!
//! The sampler thread is owned by [`TelemetryBridge`] (managed Tauri state), so it stops and
//! joins when the app exits. After each sample the worker emits a `telemetry` event carrying a
//! serialisable [`SampleDto`]; the page never polls for live values.
//!
//! GPU readings come from a supervised `nvidia-smi` loop ([`GpuMonitor`]), also owned here.

use observatory_core::gpu::{GPU_SOURCE, GpuMonitor, GpuReader, GpuState};
use observatory_core::history::History;
use observatory_core::telemetry::{
    CPU_SOURCE, MEMORY_SOURCE, SAMPLE_INTERVAL, Sampler, Snapshot, SnapshotReader, SystemCollector,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State};

/// One measurement as sent to the page. `None` means unavailable (shown as a dash).
#[derive(Clone, Debug, Serialize)]
pub struct SampleDto {
    pub cpu_percent: Option<f32>,
    pub memory_used_bytes: Option<u64>,
    pub memory_total_bytes: Option<u64>,
    /// Milliseconds since the sample was taken, or `None` before the first sample.
    pub age_ms: Option<u64>,
    pub cpu_source: &'static str,
    pub memory_source: &'static str,
    pub gpu: GpuDto,
}

/// GPU status and the first GPU's latest reading. Readings are `None` unless `state` is
/// `"running"`.
#[derive(Clone, Debug, Serialize)]
pub struct GpuDto {
    /// `"starting"`, `"running"` or `"unavailable"`.
    pub state: &'static str,
    /// Plain-words reason when unavailable.
    pub reason: Option<String>,
    pub name: Option<String>,
    pub count: usize,
    pub utilization_percent: Option<f32>,
    pub memory_used_bytes: Option<u64>,
    pub memory_total_bytes: Option<u64>,
    pub temperature_c: Option<f32>,
    pub power_watts: Option<f32>,
    pub source: &'static str,
}

impl GpuDto {
    fn new(s: &Snapshot, gpu: &GpuReader) -> Self {
        let info = gpu.info();
        let (state, reason) = match info.state {
            GpuState::Starting => ("starting", None),
            GpuState::Running if s.gpu.is_some() => ("running", None),
            GpuState::Running => ("unavailable", Some("No recent GPU reading".to_string())),
            GpuState::Unavailable(reason) => ("unavailable", Some(reason)),
        };
        let r = if state == "running" { s.gpu } else { None }.unwrap_or_default();
        Self {
            state,
            reason,
            name: info.name,
            count: info.count,
            utilization_percent: r.utilization_percent,
            memory_used_bytes: r.memory_used_bytes,
            memory_total_bytes: r.memory_total_bytes,
            temperature_c: r.temperature_c,
            power_watts: r.power_watts,
            source: GPU_SOURCE,
        }
    }
}

impl SampleDto {
    fn from_snapshot(s: &Snapshot, gpu: &GpuReader, now: Instant) -> Self {
        Self {
            cpu_percent: s.cpu_percent,
            memory_used_bytes: s.memory_used_bytes,
            memory_total_bytes: s.memory_total_bytes,
            age_ms: s
                .sampled_at
                .map(|at| now.saturating_duration_since(at).as_millis() as u64),
            cpu_source: CPU_SOURCE,
            memory_source: MEMORY_SOURCE,
            gpu: GpuDto::new(s, gpu),
        }
    }
}

/// CPU, RAM, GPU and VRAM percentages over a window, oldest first, as
/// `[age_secs, value | null]` pairs.
#[derive(Clone, Debug, Serialize)]
pub struct HistoryDto {
    pub window_secs: u64,
    pub cpu: Vec<(f64, Option<f64>)>,
    pub ram: Vec<(f64, Option<f64>)>,
    pub gpu: Vec<(f64, Option<f64>)>,
    pub vram: Vec<(f64, Option<f64>)>,
}

fn series(history: &History, now: Instant, window: Duration) -> HistoryDto {
    let pairs = |points: Vec<observatory_core::history::Point>| {
        points.into_iter().map(|p| (p.age_secs, p.value)).collect()
    };
    HistoryDto {
        window_secs: window.as_secs(),
        cpu: pairs(history.series(now, window, |s| s.cpu_percent.map(f64::from))),
        ram: pairs(history.series(now, window, Snapshot::memory_percent)),
        gpu: pairs(history.series(now, window, |s| s.gpu?.utilization_percent.map(f64::from))),
        vram: pairs(history.series(now, window, |s| s.gpu?.memory_percent())),
    }
}

/// Owns the sampler and the GPU monitor for the lifetime of the app. Fields drop in order:
/// the sampler stops first, then nvidia-smi is killed.
pub struct TelemetryBridge {
    sampler: Sampler,
    gpu: GpuMonitor,
}

impl TelemetryBridge {
    pub fn start(app: AppHandle) -> std::io::Result<Self> {
        let gpu = GpuMonitor::start();
        let gpu_reader = gpu.reader();
        let collector = SystemCollector::new().with_gpu(gpu.reader());
        let reader_slot: Arc<OnceLock<SnapshotReader>> = Arc::new(OnceLock::new());
        let slot = Arc::clone(&reader_slot);
        let sampler = Sampler::start_with(collector, SAMPLE_INTERVAL, move || {
            if let Some(reader) = slot.get() {
                let dto = SampleDto::from_snapshot(&reader.snapshot(), &gpu_reader, Instant::now());
                // A closed window is not an error worth stopping the sampler for.
                let _ = app.emit("telemetry", dto);
            }
        })?;
        let _ = reader_slot.set(sampler.reader());
        Ok(Self { sampler, gpu })
    }
}

#[tauri::command]
pub fn telemetry_snapshot(bridge: State<'_, TelemetryBridge>) -> SampleDto {
    SampleDto::from_snapshot(
        &bridge.sampler.snapshot(),
        &bridge.gpu.reader(),
        Instant::now(),
    )
}

#[tauri::command]
pub fn telemetry_history(bridge: State<'_, TelemetryBridge>, window_secs: u64) -> HistoryDto {
    let window = Duration::from_secs(window_secs.clamp(10, 15 * 60));
    series(&bridge.sampler.history(), Instant::now(), window)
}

/// Self-test configuration (see `main.rs`).
pub struct SelfTest {
    pub out: Option<PathBuf>,
    pub started: Instant,
    /// Seconds to keep running after the page reports, to measure idle CPU (0 = skip).
    pub idle_secs: u64,
}

/// What the page observed, sent once in self-test mode.
#[derive(Debug, Deserialize, Serialize)]
pub struct PageReport {
    pub samples_received: u32,
    pub cpu_text: String,
    pub ram_text: String,
    #[serde(default)]
    pub gpu_text: String,
    #[serde(default)]
    pub vram_text: String,
    pub chart_points: u32,
}

#[derive(Serialize)]
struct SelfTestReport<'a> {
    page: &'a PageReport,
    seconds_to_report: f64,
    process_tree: ProcessTreeMemory,
    /// CPU used by the whole process tree while idling on the Monitor page.
    idle: Option<IdleCpu>,
}

#[derive(Serialize)]
struct IdleCpu {
    seconds: f64,
    cpu_ms: u64,
    /// Average share of ONE logical CPU over the interval.
    percent_of_one_core: f64,
    /// (process name, CPU ms) for each process in the tree, busiest first.
    by_process: Vec<(String, u64)>,
}

#[derive(Serialize)]
struct ProcessTreeMemory {
    /// (name, working set bytes, private bytes) per process.
    processes: Vec<(String, u64, u64)>,
    /// Sum of working sets; overstates the real cost because shared pages count per process.
    total_working_set_bytes: u64,
    /// Sum of private (committed, unshared) memory: the closer measure of real cost.
    total_private_bytes: u64,
}

fn process_tree_system() -> sysinfo::System {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_memory().with_cpu(),
    );
    system
}

/// CPU time (ms) used so far by this process and each of its descendants.
fn process_tree_cpu_ms() -> std::collections::HashMap<sysinfo::Pid, (String, u64)> {
    let system = process_tree_system();
    let me = sysinfo::Pid::from_u32(std::process::id());
    system
        .processes()
        .iter()
        .filter(|(pid, _)| descends_from(&system, **pid, me))
        .map(|(pid, p)| {
            let name = p.name().to_string_lossy().into_owned();
            (*pid, (name, p.accumulated_cpu_time()))
        })
        .collect()
}

fn descends_from(system: &sysinfo::System, pid: sysinfo::Pid, root: sysinfo::Pid) -> bool {
    let mut current = Some(pid);
    let mut hops = 0;
    while let Some(p) = current {
        if p == root {
            return true;
        }
        hops += 1;
        if hops > 64 {
            return false; // guards against a parent cycle from PID reuse
        }
        current = system.process(p).and_then(|proc_| proc_.parent());
    }
    false
}

/// Memory of this process and all its descendants (WebView2 runs as child processes).
fn process_tree_memory() -> ProcessTreeMemory {
    let system = process_tree_system();
    let me = sysinfo::Pid::from_u32(std::process::id());
    let mut processes: Vec<(String, u64, u64)> = system
        .processes()
        .iter()
        .filter(|(pid, _)| descends_from(&system, **pid, me))
        .map(|(_, p)| {
            let name = p.name().to_string_lossy().into_owned();
            (name, p.memory(), p.virtual_memory())
        })
        .collect();
    processes.sort_by_key(|a| std::cmp::Reverse(a.1));
    ProcessTreeMemory {
        total_working_set_bytes: processes.iter().map(|p| p.1).sum(),
        total_private_bytes: processes.iter().map(|p| p.2).sum(),
        processes,
    }
}

#[tauri::command]
pub fn selftest_report(app: AppHandle, selftest: State<'_, SelfTest>, report: PageReport) {
    let Some(out) = &selftest.out else {
        return; // Only meaningful in self-test mode.
    };
    let seconds_to_report = selftest.started.elapsed().as_secs_f64();
    let process_tree = process_tree_memory();
    let (out, idle_secs) = (out.clone(), selftest.idle_secs);
    // Measure idle CPU off the IPC thread, then write the report and exit.
    std::thread::spawn(move || {
        let idle = (idle_secs > 0).then(|| {
            let before = process_tree_cpu_ms();
            let t0 = Instant::now();
            std::thread::sleep(Duration::from_secs(idle_secs));
            let after = process_tree_cpu_ms();
            let seconds = t0.elapsed().as_secs_f64();
            let mut by_process: Vec<(String, u64)> = after
                .iter()
                .map(|(pid, (name, ms))| {
                    let start = before.get(pid).map_or(0, |(_, b)| *b);
                    (name.clone(), ms.saturating_sub(start))
                })
                .collect();
            by_process.sort_by_key(|a| std::cmp::Reverse(a.1));
            let cpu_ms = by_process.iter().map(|(_, ms)| ms).sum::<u64>();
            IdleCpu {
                seconds,
                cpu_ms,
                percent_of_one_core: cpu_ms as f64 / (seconds * 10.0),
                by_process,
            }
        });
        let full = SelfTestReport {
            page: &report,
            seconds_to_report,
            process_tree,
            idle,
        };
        let json = serde_json::to_string_pretty(&full).unwrap_or_default();
        let code = if std::fs::write(&out, json).is_ok() {
            0
        } else {
            3
        };
        app.exit(code);
    });
}
