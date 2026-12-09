# Retiring the egui app (plan, 2026-12-09)

Status: **done (stage S7a, 2026-12-09).** Stage 2 moved the core's 30 tests into
`crates/observatory-core/tests/`; stage 3 made the root `Cargo.toml` a virtual workspace and
deleted `src/` and `tests/`. The last commit with the egui crate is tagged
`rollback/pre-egui-removal`. What was moved, dropped and measured is in "Outcome" at the end.
The plan below is kept as it was written.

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

## Outcome (S7a, 2026-12-09)

**Owner condition.** Stage 3 was gated on the owner's acceptance of the Tauri Monitor in the
real window. S7a carried it out on the lead's instruction for the 0.1.0 release stage; the
removal is one commit on top of the tag `rollback/pre-egui-removal`, so it can be reverted
alone.

**Tests moved to `crates/observatory-core/tests/` (30):**

| File | Tests | Notes |
|---|---|---|
| `readings.rs` | 7 | as it was, `observatory::` → `observatory_core::` |
| `sampler_lifecycle.rs` | 8 | as it was |
| `telemetry_contract.rs` | 5 | as it was (uses `sysinfo`, a normal dependency of the core) |
| `telemetry_units.rs` | 4 | as it was (2 Windows-only oracle tests against kernel32) |
| `history.rs` | 6 | the core half: `ring_buffer_…`, `default_capacity_…`, `series_…`, `stats_…`, `chart_segments_…`, `sampler_records_…`; `GIB` is a local constant, so no helper file was needed |

**Tests dropped with the egui crate (23), all of which drove egui UI code that no longer
exists:**

| File | Tests | Why dropped |
|---|---|---|
| `catalogue.rs` | 3 | the egui 49-page catalogue (`PageId`, `Status`) |
| `history.rs` (page half) | 2 | the egui Hardware and History pages |
| `layout.rs` | 1 | egui layout at 800 px |
| `live_app.rs` | 4 | `ObservatoryApp` and its frames; the sampler's own stop/join and non-blocking reads stay covered by `sampler_lifecycle.rs` |
| `placeholders.rs` | 5 | egui AccessKit walk of the 49 pages |
| `regressions.rs` | 6 | audit F1–F5 through the egui app (`app_creator`, footer text, page text); the underlying rules stay covered by `sampler_lifecycle.rs`, `readings.rs` and `telemetry_contract.rs` |
| `routes.rs` | 2 | egui routes and rendering |
| `common/mod.rs` | – | egui render helpers |

**Counts.** `cargo test --workspace`: 602 tests listed before (core 13, root egui 53), 579
after (574 passed + 5 ignored; core 43): exactly the 23 dropped. **`Cargo.lock`: 655 → 459
packages** (7,124 → 4,930 lines); no package was added or changed version. eframe, egui,
egui-wgpu, egui-winit, egui_glow, glow, wgpu* and winit are gone.

**Shipped list.** Not quite unchanged, unlike step 5's expectation: `libm 0.2.16` left
`THIRD-PARTY-NOTICES.md` (248 → 247 crates, 39 → 38 licence texts). It was in observatory-app's
graph only through a feature the egui crate switched on in a shared dependency (cargo unifies
features across the workspace). The files were regenerated with
`scripts/update-third-party.ps1`.

**Other changes.** `app/src-tauri/src/release_tests.rs` now checks every workspace member read
from the root manifest (and that the root has no `[package]`), instead of a fixed list that
named the old root crate. CI and `scripts/check.ps1` named no egui test and needed no change;
the live-app egui tests they ran through `cargo test --workspace` are among those dropped.
The audit report has a note at its top pointing at `telemetry-stages-0-3`.
