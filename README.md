# Observatory scaffold v0.0.1

A navigable design prototype of a local-first AI engineering workstation. **Native CPU and
RAM telemetry is live** on Overview → Mission Control and Observe → Hardware. Every other
page is a labelled placeholder: no network calls, credentials, agents, model operations or
service controls exist in this build. GPU/VRAM telemetry is not implemented and is shown as
"Not connected".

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
(pure formatting/freshness rules) · `src/pages/widgets.rs` (cards, rows) ·
`src/pages/observe.rs` (Mission Control, Hardware) · `src/app.rs` (shell, live/offline
modes) · `src/navigation.rs` (protected 49-page catalogue). Tests live in `tests/`;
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
6. Observe → Hardware: table of CPU usage, RAM used (with %), RAM total; Sources listed
   below; hovering a metric name shows its source.
7. Resize to the 800×500 minimum: cards wrap to a second row; nothing is clipped.
8. Click every workspace and a sample of subpages: all 49 routes still open.
9. Close the window: the process should exit promptly (no hang).

Headless tests verify routes, rendered text, repaint scheduling and the sampler lifecycle.
They do not prove click behaviour, visual quality or GPU rendering cost.
