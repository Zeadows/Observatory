# Observatory v0.0.1 (early preview)

A local-first AI engineering workstation, early in development. **Native CPU and RAM
telemetry is live** on Overview → Mission Control and Observe → Hardware. Every other page
shows an orange **Planned** notice and the capabilities it is intended to have; nothing on
those pages is clickable. No network calls, credentials, agents, model operations or service
controls exist in this build. GPU/VRAM telemetry is not implemented and is shown as
"Not connected". Direction: `docs/VISION.md`; plan: `docs/ROADMAP.md`.

## Build, test, run

All commands work offline once the Cargo cache is populated (a fresh clone needs one online
`cargo fetch`).

```
cargo build --locked --offline
cargo test --locked --offline
cargo clippy --all-targets --locked --offline -- -D warnings
cargo fmt --check
cargo run --locked --offline              # debug build, opens the window
cargo run --release --locked --offline    # optimised build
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

`src/lib.rs` (module map) · `src/telemetry.rs` (sampler, collectors) · `src/readings.rs`
(pure formatting/freshness rules) · `src/history.rs` (in-session ring buffer) · `src/pages/widgets.rs` (cards, rows) ·
`src/pages/observe.rs` (Mission Control, Hardware) · `src/app.rs` (shell, live/offline
modes) · `src/navigation.rs` (protected 49-page catalogue with typed `PageId` and `Status`). Tests live in `tests/`;
current status and next steps are in `docs/HANDOFF.md`.

## Manual acceptance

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
