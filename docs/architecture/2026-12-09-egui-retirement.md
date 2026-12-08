# Retiring the egui app (plan, 2026-12-09)

Status: **plan only.** Nothing described here has been done yet. The root crate (`.` in the
workspace) still builds, still runs, and its tests still run as part of the gate.

## Why

The Tauri app (`app/`) replaces the egui app. The owner approved this in the unified
architecture review (`2026-12-08-unified-architecture-review.md` and the phase 0 record
`2026-12-09-phase0-and-reference-review.md`). Monitor already covers what the egui pages
showed: CPU, RAM, GPU and VRAM, 1/5/15-minute history, and charts you can hover. Keeping the
egui app has three costs:

- Every `cargo build/test/clippy --workspace` compiles eframe, egui, wgpu, glow and winit
  (about 15 crates in `Cargo.lock` exist only for it). That slows every gate.
- Two front ends share `crates/observatory-core`, so a core change has to be checked against
  both.
- Its 49-page catalogue and "Planned" pages describe a product that the Roadmap page in the
  new app now describes.

## What must not be lost

1. **The core's tests live in the root crate.** `crates/observatory-core/src/{telemetry,
   readings,history}.rs` have no unit tests of their own. Their tests are integration tests in
   the root `tests/` folder, which reach them through `observatory::{telemetry, readings,
   history}`, the re-exports in `src/lib.rs`. Deleting the root crate as it stands would
   silently drop about 30 tests of the shipped telemetry core. These tests must move first:
   - `tests/readings.rs`, `sampler_lifecycle.rs`, `telemetry_contract.rs` and
     `telemetry_units.rs` use the core only. Move them as they are.
   - `tests/history.rs` mixes core tests with egui page tests. Move the six core tests
     (`ring_buffer_…`, `default_capacity_…`, `series_…`, `stats_…`, `chart_segments_…`,
     `sampler_records_…`).
   - `tests/common/mod.rs` is built on egui (`screen_input`, `render_text`). The core tests use
     only its `GIB` constant and `sample_snapshot()`. Copy those two into the core's test folder
     and leave the egui helpers behind.
   - In the moved tests, change `observatory::` to `observatory_core::`.
2. **The preserved working version.** Branch `master` (the original egui app) and branch
   `telemetry-stages-0-3` (audit stages 0–5 plus M1) stay untouched. They are the rollback.
   Tag the last commit that still has the egui member before removing it.
3. **The audit trail.** `docs/audits/2026-12-08-engineering-audit.md` and its finding IDs
   (F1…F22) refer to egui code. Keep the document. Add a note at its top saying the egui code
   it cites lives on `telemetry-stages-0-3`.

## Stage 1: freeze (now)

The egui app is frozen from this date:

- No new features and no fixes except build breaks caused by shared changes.
- `crates/observatory-core` changes are made for the Tauri app. If one breaks the egui app,
  make the smallest fix that keeps it compiling. Don't add egui features to match.
- The egui sections in `docs/HANDOFF.md` ("Conventions for the next agent": `PageId`,
  `pages::planned`, the kittest notes, the off-screen rasterizer) apply only to the frozen app.
- README points here and no longer describes the egui app as a product.

## Stage 2: move the core tests (one commit, before removal)

1. Create `crates/observatory-core/tests/` and move the tests listed under "What must not be
   lost". Add only the dev-dependencies they need, using crates already in `Cargo.lock`. No
   new crates.
2. Run `cargo test -p observatory-core --locked --offline` and check that the moved tests run.
   The count should rise by the number of tests moved.
3. Run the full gate. The workspace total stays the same, because the tests moved and none
   were deleted.

## Stage 3: remove the member (one commit, after the owner says so)

1. Tag the commit before removal, for example `rollback/pre-egui-removal`.
2. Turn the root `Cargo.toml` into a virtual workspace manifest:
   - Keep `[workspace]` with `members = ["crates/observatory-core", "crates/observatory-ollama",
     "crates/observatory-chats", "app/src-tauri"]` and `resolver = "3"`.
   - Move `version`, `edition`, `license` and `authors` into `[workspace.package]` if member
     crates should inherit them.
   - Drop the root `[package]`, `[dependencies]` (eframe, sysinfo) and `[dev-dependencies]`.
3. Delete `src/` and the egui-only tests: `catalogue.rs`, `layout.rs`, `live_app.rs`,
   `placeholders.rs`, `routes.rs`, `regressions.rs` (check that nothing core-only is left in it
   first), and the egui half of `history.rs`.
4. Run `cargo update --workspace --offline` (or let `--locked` fail and refresh the lock
   offline). Check that eframe, egui, egui-wgpu, egui-winit, egui_glow, glow, wgpu* and winit
   have left `Cargo.lock`.
5. Regenerate `THIRD-PARTY-NOTICES.md` from `cargo metadata`, as HANDOFF describes. The
   shipped list should not change, because the notices cover observatory-app's dependencies.
   Check this.
6. Update the docs:
   - README: remove "The old egui app".
   - HANDOFF: delete the egui conventions and note the tag.
   - ROADMAP: mark egui parity as closed.
7. Gate:
   - `cargo fmt --all --check`, clippy, `cargo test --workspace`, the Node tests, the
     release build of observatory-app, and both self-tests.
   - The Rust test count drops by exactly the number of egui-only tests deleted. Record both
     numbers in the commit message.

## Risks

- **sysinfo.** The root crate pins `sysinfo =0.37.2`, and `observatory-core` declares the same
  pin itself (checked 2026-12-09). Removing the root dependency changes nothing for the core.
- **Doc links.** `docs/audits` and `docs/architecture` link into `src/`. Those links will point
  at nothing on the main branch. This is acceptable because the files stay on
  `telemetry-stages-0-3`, but the note in the audit document is needed.
- **Muscle memory.** `cargo run --release --locked --offline` without `-p` currently starts the
  egui app. With a virtual manifest it fails with "a bin target must be available". That is
  the intended signal. README already documents `-p observatory-app`.

## Decision needed from the owner

Stage 2 needs no decision. It only moves tests, and it can happen in any clean-up. Stage 3
deletes the app the owner used before. Do it only after the owner has accepted the Tauri
Monitor in the real window (HANDOFF: "awaiting owner visual acceptance").
