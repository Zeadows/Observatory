# Observatory v0.0.1 (early preview)

A local-first AI engineering workstation, early in development. **Native CPU and RAM
telemetry is live** on Overview → Mission Control and Observe → Hardware. Every other page
shows an orange **Planned** notice and the capabilities it is intended to have; nothing on
those pages is clickable. No network calls, credentials, agents, model operations or service
controls exist in this build. GPU/VRAM telemetry is not implemented and is shown as
"Not connected". Direction: `docs/VISION.md`; plan: `docs/ROADMAP.md`.

## Two front ends (branch `phase0-tauri-spike`)

This branch holds the **new unified app** (`app/`, Tauri 2 + plain JavaScript, Phase 0:
Monitor page only) next to the **original egui app** (the root crate). Both use the same
telemetry core, `crates/observatory-core`. The plan is for the new app to replace the egui
app and absorb LOCAL (see `docs/ROADMAP.md`).

```
cargo run -p observatory-app --locked --offline              # new app, debug
cargo run -p observatory-app --release --locked --offline    # new app, optimised
node --test "app/ui/tests/*.test.js"                         # UI logic tests (Node 18+)
```

Headless self-test for the new app (no window appears): set `OBSERVATORY_SELFTEST_OUT` to a
file path and run the exe. It writes a JSON report (what the page rendered, time to first
data, memory of every process) and exits with 0. Add `OBSERVATORY_SELFTEST_IDLE_SECS=30` to
also measure idle CPU.

New-app manual check: the window opens on **Monitor**. Within about a second the dot turns
green ("Updated 0.x s ago"), the CPU and Memory cards show values with bars, and both
5-minute charts start filling from the right. With an NVIDIA GPU, the GPU card shows usage
with the card name, temperature and power, and VRAM shows used of total GiB (compare with
Task Manager → GPU, "Dedicated GPU memory"). Without one, both say **Unavailable** with the
reason. After closing the app no `nvidia-smi.exe` should remain in Task Manager.

## Build, test, run (workspace)

All commands work offline once the Cargo cache is populated (a fresh clone needs one online
`cargo fetch`).

```
cargo build --workspace --locked --offline
cargo test --workspace --locked --offline
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
cargo fmt --all --check
cargo run --locked --offline              # egui app, debug build, opens the window
cargo run --release --locked --offline    # egui app, optimised build
```

## Telemetry at a glance

- Sampled every 500 ms on one background thread (`observatory-telemetry`) owned by the app;
  closing the window stops and joins it.
- CPU %: busy share of all logical CPUs (Windows PDH `100 − % Idle Time`). Task Manager's
  headline "% Processor Utility" includes turbo boost and may read a little higher.
- RAM: bytes, shown in GiB (1024³). "Used" = total − available (≈ Task Manager "In use").
- Unavailable values show `—`. Data older than 3 s is marked **Stale** in orange.
- The window repaints itself after each sample; no mouse movement is needed.

## Code map

`crates/observatory-core/src/` holds the UI-independent parts: `telemetry.rs` (sampler,
collectors), `readings.rs` (pure formatting/freshness rules), `history.rs` (in-session ring
buffer). New app: `app/src-tauri/src/` (Rust commands and events), `app/ui/` (page, styles,
`js/format.js` mirrors the readings rules). egui app: `src/lib.rs` (re-exports the core) · `src/pages/widgets.rs` (cards, rows) ·
`src/pages/observe.rs` (Mission Control, Hardware) · `src/app.rs` (shell, live/offline
modes) · `src/navigation.rs` (protected 49-page catalogue with typed `PageId` and `Status`). Tests live in `tests/`;
current status and next steps are in `docs/HANDOFF.md`.

## Manual acceptance (egui app)

1. `cargo run --release --locked --offline`. The footer should read **Live telemetry** and
   then `updated 0.x s ago` within about a second.
2. Mission Control: CPU and RAM cards show percentages with bars; RAM detail shows
   `used of total GiB`; GPU and VRAM cards say **Not connected**.
3. Leave the mouse still for 10 s: CPU % and the footer age keep changing on their own.
4. Compare with Task Manager → Performance → Memory: "In use" should be close to RAM used.
   Task Manager's headline total is *installed* RAM (e.g. 32 GB); Observatory shows memory
   visible to Windows (e.g. 31.9 GiB), the gap being hardware-reserved memory. CPU should
   follow the same trend as Task Manager (see the note above on Utility vs Time).
5. Start a heavy job (e.g. a build): CPU card and Hardware bar rise within about a second.
6. Observe → Hardware: table of CPU usage, RAM used (with %), RAM total; CPU and RAM
   charts for the last 5 minutes that fill in from the right (hover a chart to read a
   value); Sources listed below; hovering a metric name shows its source.
   Observe → History (Experimental): this session's CPU and RAM with min / average / max
   over up to 15 minutes; it says nothing is saved.
7. Resize to the 800×500 minimum: cards wrap to a second row; nothing is clipped.
8. Click every workspace and a sample of subpages: all 49 routes still open. Each page shows
   its title with a status badge (teal **Implemented** on Mission Control and Hardware,
   orange **Planned** elsewhere) and its description once. Pages other than Mission Control and Hardware show the
   orange Planned notice; Systems → Integrations shows four "Not connected" cards. The only
   clickable controls anywhere are the sidebar entries.
9. Close the window: the process should exit promptly (no hang).

Headless tests verify routes, rendered text, repaint scheduling, the sampler lifecycle and
(via egui's accessibility tree) that no enabled button lacks a handler.
They do not prove click behaviour, visual quality or GPU rendering cost.

## Licence

Copyright (c) 2026 zead. Licensed under either of [MIT](LICENSE-MIT) or
[Apache-2.0](LICENSE-APACHE), at your option. Third-party components keep their own licences:
see [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
