# Handoff — Observatory Rust app

Last updated 2026-12-08. Branch `telemetry-stages-0-3` (branched from `master` at `d3aeee6`;
`master` is untouched). Read `docs/audits/2026-12-08-engineering-audit.md` for the finding
IDs (F1…F22) used below.

## Done (audit stages 0–3)

| Stage | Commit subject | Fixes |
|---|---|---|
| — | Add engineering audit report and runtime probe evidence | — |
| 0 | Stage 0: guard rails and library split | F15, F16, F19 (BOM/CRLF, fmt) |
| — | Add failing regression tests for audit defects F1-F5, F12 | tests first, red |
| 1 | Stage 1: owned sampler with joinable shutdown and injectable collectors | F1 root cause, F7, F8, F10, F11 |
| 2 | Stage 2: live data wiring, automatic repaint and a truly offline constructor | F2, F3, F5 (footer), offline F4 |
| 3 | Stage 3: telemetry display on Mission Control and Hardware | F4, F5, F9 (labels), F12 |

Gate for every stage: `cargo fmt --check`, zero compiler warnings,
`cargo clippy --all-targets --locked --offline -- -D warnings`, `cargo test --locked --offline`.

## Not done yet (do not start without the owner's go-ahead)

- **Stage 4, honest placeholders (F6, F13, F18):** ~20 enabled no-op buttons remain on
  Recent Activity, Models, Agents, Creative, Traces, History and Laboratory Experiments
  (only the Alerts severity filter was disabled in stage 3 to clear a lint). Integrations
  cards never render (`library.rs` matches a non-existent "Library" title). Placeholder
  pages print their heading twice. Mission Control still shows its planned-tool chips twice
  and a bare `---` under Active Workloads.
- **Stage 5:** typed page IDs instead of title-string dispatch (F17).
- **Stage 6:** project LICENSE and third-party notices (F20) — owner decision.
- GPU/VRAM telemetry, Atlas and any architectural change: explicitly deferred by the owner.

## Conventions for the next agent

- Add a metric source by implementing `telemetry::Collector`; never query hardware on the
  UI thread. Format every value through `readings` (dash for missing, GiB = 1024³).
- `ObservatoryApp::new` must stay offline; use `ObservatoryApp::with_collector` with a
  scripted collector to test live behaviour deterministically.
- Tests use eframe's `#[doc(hidden)]` `CreationContext::_new_kittest` / `Frame::_new_kittest`.
  They are stable only because eframe is pinned to `=0.33.3`; re-check them on any upgrade.
- Write the failing test first, keep it in `tests/`, and record the red output in the
  commit message.
