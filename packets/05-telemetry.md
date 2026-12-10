Create only src/telemetry.rs.

Implement a native CPU/RAM sampler using sysinfo 0.37.2.
No egui, network, external processes or new dependencies.

Public interface:

Snapshot: derive Clone, Copy, Debug, Default.
Public fields:
cpu_percent: Option<f32>
memory_used_bytes: Option<u64>
memory_total_bytes: Option<u64>
sampled_at: Option<std::time::Instant>

Snapshot::memory_percent(&self) -> Option<f64>

Sampler::start() -> Self
Sampler::snapshot(&self) -> Snapshot

Use a single background thread.
Keep one sysinfo::System instance.
Refresh CPU usage and memory every 500ms.
Respect sysinfo::MINIMUM_CPU_UPDATE_INTERVAL.
Warm up CPU sampling before reporting its value.
Validate finite CPU values within 0-100.
Reject invalid memory totals or used > total.
Return None for unavailable measurements.

Share the latest snapshot safely.
Do not accumulate unbounded history.
Stop and join the worker thread on Drop.

Use installed sysinfo source as the API reference.

Run:
cargo test --locked --offline --test telemetry_contract

Do not modify the tests.
Report PASS only if tests pass.
Stop after two failed repair attempts.
