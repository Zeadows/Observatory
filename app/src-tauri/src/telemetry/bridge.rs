//! Bridges `observatory-core` telemetry to the webview.
//!
//! The sampler thread is owned by [`TelemetryBridge`] (managed Tauri state). After each sample
//! the worker emits a `telemetry` event carrying a serialisable [`SampleDto`]; the page never
//! polls for live values.
//!
//! GPU readings come from a supervised `nvidia-smi` loop ([`GpuMonitor`]), also owned here.
//!
//! Lifetime: Tauri ends the process with `std::process::exit`, which never drops managed
//! state, so dropping is not how this stops. [`TelemetryBridge::shutdown`] (called from
//! `lifecycle/shutdown.rs` on exit) stops and joins the sampler, then ends nvidia-smi and
//! joins its reader. If the process dies without that (a crash, Task Manager), the
//! kill-on-close Job Object (`observatory-core/src/child.rs`) still ends nvidia-smi.
//!
//! While the window is hidden or minimised, [`TelemetryBridge::set_paused`] stops sampling and
//! nvidia-smi (not just the drawing), so a hidden Observatory costs next to nothing; the
//! history then has a gap for that time.

use crate::applog;
use crate::diag::selftest::{self, ChatSelfTest};
use observatory_core::gpu::{GPU_SOURCE, GpuMonitor, GpuReader, GpuState};
use observatory_core::history::History;
use observatory_core::telemetry::{
    CPU_SOURCE, MEMORY_SOURCE, SAMPLE_INTERVAL, Sampler, Snapshot, SnapshotReader, SystemCollector,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};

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
    pub game_mode: crate::game_mode::Status,
    /// The program that started Game mode (this session's last one).
    pub game_trigger: Option<crate::game_mode::Trigger>,
    /// A compatible server on this PC keeps its model loaded through Game mode.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub game_server_kept: bool,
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
    fn from_snapshot(
        s: &Snapshot,
        gpu: &GpuReader,
        now: Instant,
        game: &crate::game_mode::GameMode,
    ) -> Self {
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
            game_mode: game.status(),
            game_trigger: game.trigger(),
            game_server_kept: game.server_kept(),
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

/// The running parts. Fields drop in order: the sampler stops first, then nvidia-smi ends.
struct Parts {
    sampler: Sampler,
    gpu: GpuMonitor,
}

/// Owns the sampler and the GPU monitor until [`TelemetryBridge::shutdown`]. The readers keep
/// answering (with the last values) after that.
pub struct TelemetryBridge {
    parts: Mutex<Option<Parts>>,
    reader: SnapshotReader,
    gpu_reader: GpuReader,
    game: Arc<crate::game_mode::GameMode>,
}

impl TelemetryBridge {
    pub fn start(app: AppHandle, game: Arc<crate::game_mode::GameMode>) -> std::io::Result<Self> {
        let gpu = GpuMonitor::start();
        let gpu_reader = gpu.reader();
        let collector = SystemCollector::new().with_gpu(gpu.reader());
        let reader_slot: Arc<OnceLock<SnapshotReader>> = Arc::new(OnceLock::new());
        let slot = Arc::clone(&reader_slot);
        let last_gpu_state: Mutex<Option<String>> = Mutex::new(None);
        let game_status = Arc::clone(&game);
        let sampler = Sampler::start_with(collector, SAMPLE_INTERVAL, move || {
            if let Some(reader) = slot.get() {
                let dto = SampleDto::from_snapshot(
                    &reader.snapshot(),
                    &gpu_reader,
                    Instant::now(),
                    &game_status,
                );
                log_gpu_state(&last_gpu_state, &dto.gpu);
                // A closed window is not an error worth stopping the sampler for.
                let _ = app.emit("telemetry", dto);
            }
        })?;
        let _ = reader_slot.set(sampler.reader());
        Ok(Self {
            reader: sampler.reader(),
            gpu_reader: gpu.reader(),
            game,
            parts: Mutex::new(Some(Parts { sampler, gpu })),
        })
    }

    pub fn gpu_reader(&self) -> GpuReader {
        self.gpu_reader.clone()
    }

    pub fn snapshot_reader(&self) -> SnapshotReader {
        self.reader.clone()
    }

    fn parts(&self) -> std::sync::MutexGuard<'_, Option<Parts>> {
        self.parts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Pauses (`true`) or resumes (`false`) sampling and nvidia-smi. Returns whether anything
    /// changed (false after shutdown or when it already was so).
    pub fn set_paused(&self, paused: bool) -> bool {
        let parts = self.parts();
        let Some(p) = parts.as_ref() else {
            return false;
        };
        if p.sampler.is_paused() == paused {
            return false;
        }
        if paused {
            p.sampler.pause();
            p.gpu.pause();
        } else {
            p.gpu.resume();
            p.sampler.resume();
        }
        true
    }

    /// Stops and joins the sampler, then ends nvidia-smi and joins its reader. Returns whether
    /// it was running. Later calls do nothing.
    pub fn shutdown(&self) -> bool {
        let parts = self.parts().take();
        let running = parts.is_some();
        drop(parts);
        running
    }
}

/// Writes one log line when the GPU monitor's state changes (starting, running, unavailable
/// and why), never one per sample.
fn log_gpu_state(last: &Mutex<Option<String>>, gpu: &GpuDto) {
    let now = match &gpu.reason {
        Some(reason) => format!("{} ({reason})", gpu.state),
        None => gpu.state.to_owned(),
    };
    let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
    if last.as_deref() != Some(now.as_str()) {
        applog::info(&format!("nvidia-smi monitor: {now}"));
        *last = Some(now);
    }
}

#[tauri::command]
pub fn telemetry_snapshot(bridge: State<'_, TelemetryBridge>) -> SampleDto {
    SampleDto::from_snapshot(
        &bridge.reader.snapshot(),
        &bridge.gpu_reader,
        Instant::now(),
        &bridge.game,
    )
}

#[tauri::command]
pub fn telemetry_history(bridge: State<'_, TelemetryBridge>, window_secs: u64) -> HistoryDto {
    let window = Duration::from_secs(window_secs.clamp(10, 15 * 60));
    series(&bridge.reader.history(), Instant::now(), window)
}

/// Self-test configuration (see `main.rs`).
pub struct SelfTest {
    pub out: Option<PathBuf>,
    pub started: Instant,
    /// Seconds to keep running after the page reports, to measure idle CPU (0 = skip).
    pub idle_secs: u64,
    /// Both self-tests' environment: the temporary data folder and the fake Ollama.
    pub env: Option<Arc<ChatSelfTest>>,
    /// The end-to-end chat self-test (`OBSERVATORY_SELFTEST_CHAT`) is on.
    pub chat: bool,
    /// `OBSERVATORY_SELFTEST_HIDDEN_IDLE=1`: telemetry is paused as for a hidden window before
    /// idle CPU is measured.
    pub hidden_idle: bool,
}

impl SelfTest {
    /// The chat self-test's environment, when that test is running.
    fn chat_env(&self) -> Option<&Arc<ChatSelfTest>> {
        self.env.as_ref().filter(|_| self.chat)
    }
}

/// What the page is told at start-up: whether it runs in self-test mode and, for the chat
/// self-test, what to type and which model to pick.
#[derive(Serialize)]
pub struct SelfTestMode {
    enabled: bool,
    chat: bool,
    prompt: Option<&'static str>,
    model: Option<&'static str>,
    /// 2d-5: what to ask the side chat, and the canary port previews must never reach.
    side_prompt: Option<&'static str>,
    canary_port: Option<u16>,
    /// S5: what the context steps type (see `js/selftest-context.js`).
    context: Option<serde_json::Value>,
    /// S6a: the history steps' chats and texts (see `js/selftest-history.js`).
    history: Option<serde_json::Value>,
}

#[tauri::command]
pub fn selftest_mode(selftest: State<'_, SelfTest>) -> SelfTestMode {
    let chat = selftest.out.is_some() && selftest.chat_env().is_some();
    SelfTestMode {
        enabled: selftest.out.is_some(),
        chat,
        prompt: chat.then_some(selftest::PROMPT),
        model: chat.then_some(selftest::MODEL),
        side_prompt: chat.then_some(crate::diag::selftest_preview::SIDE_PROMPT),
        canary_port: selftest.chat_env().map(|c| c.canary.port),
        context: chat.then(crate::diag::selftest_context::mode),
        history: chat.then(crate::diag::selftest_history::mode),
    }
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
    // Only the chat self-test sends these (see `js/selftest.js`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_reply_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_saved: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_list_titles: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings_rendered: Option<bool>,
    /// Errors the page caught (`window.onerror`, unhandled rejections).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub js_errors: Option<Vec<String>>,
    /// Why the page gave up on the chat steps, when it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_error: Option<String>,
    /// 2d-5 (see `diag/selftest_preview.rs`): the preview isolation and side chat steps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side_chat: Option<serde_json::Value>,
    /// "What was sent" › Copy request (JSON): the core's `chat_request_body` answer for the
    /// self-test's reply, as the page got it (or `{ "error": … }`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_body: Option<serde_json::Value>,
    /// S5: the retry, context overflow and compaction steps (`js/selftest-context.js`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<serde_json::Value>,
    /// S6a: the virtualised list, windowed messages and versions steps (`js/selftest-history.js`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<serde_json::Value>,
    /// S8a: the setup step (`js/selftest-setup.js`): the system check, the Local AI control and
    /// a download through the fake Ollama.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<serde_json::Value>,
    /// S11: maths and coloured code under the real CSP (`js/selftest-richtext.js`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub richtext: Option<serde_json::Value>,
    /// How long each part of the chat self-test took on the page, in milliseconds (to see
    /// where the time goes against `SELFTEST_TIMEOUT`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timings_ms: Option<serde_json::Value>,
}

#[derive(Serialize)]
struct SelfTestReport<'a> {
    page: &'a PageReport,
    seconds_to_report: f64,
    process_tree: ProcessTreeMemory,
    /// CPU used by the whole process tree while idling on the Monitor page.
    idle: Option<IdleCpu>,
    #[serde(skip_serializing_if = "Option::is_none")]
    chat_verification: Option<Verification>,
}

/// The chat self-test's verdict: what the page reported checked against the files the app wrote.
#[derive(Serialize)]
struct Verification {
    ok: bool,
    problems: Vec<String>,
    /// The log the run wrote (it lives in a temporary folder that is deleted at exit).
    log_lines: Vec<String>,
}

#[derive(Serialize)]
struct IdleCpu {
    /// Whether telemetry was paused as for a hidden window (`OBSERVATORY_SELFTEST_HIDDEN_IDLE`).
    telemetry_paused: bool,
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
        let Some(proc_) = system.process(p) else {
            return false;
        };
        // A parent that started after its child is a reused PID, not the real parent (a
        // long-running browser whose launcher died can otherwise look like our child).
        current = proc_.parent().filter(|parent| {
            system
                .process(*parent)
                .is_some_and(|q| q.start_time() <= proc_.start_time())
        });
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
    let chat = selftest.chat_env().cloned();
    let hidden_idle = selftest.hidden_idle;
    // Measure idle CPU off the IPC thread, then write the report and exit.
    std::thread::spawn(move || {
        let idle = (idle_secs > 0).then(|| {
            let telemetry_paused = hidden_idle
                && app
                    .try_state::<TelemetryBridge>()
                    .is_some_and(|t| t.set_paused(true));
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
                telemetry_paused,
                seconds,
                cpu_ms,
                percent_of_one_core: cpu_ms as f64 / (seconds * 10.0),
                by_process,
            }
        });
        let chat_verification = chat.map(|chat| {
            let (problems, log_lines) = chat.verify(&report);
            Verification {
                ok: problems.is_empty(),
                problems,
                log_lines,
            }
        });
        let failed = chat_verification.as_ref().is_some_and(|v| !v.ok);
        if let Some(v) = &chat_verification {
            applog::info(&format!(
                "self-test chat verification: {}",
                if v.ok { "ok" } else { "FAILED" }
            ));
            for problem in &v.problems {
                eprintln!("self-test FAILED: {problem}");
            }
        }
        let full = SelfTestReport {
            page: &report,
            seconds_to_report,
            process_tree,
            idle,
            chat_verification,
        };
        let json = serde_json::to_string_pretty(&full).unwrap_or_default();
        let code = if std::fs::write(&out, json).is_err() {
            3
        } else if failed {
            4
        } else {
            0
        };
        app.exit(code);
    });
}
