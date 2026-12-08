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
| 4 | Stage 4: honest placeholders | F6, F13, F18, F5 (title) |
| 5 | Stage 5: typed page ids and page status | F17 |

Gate for every stage: `cargo fmt --check`, zero compiler warnings,
`cargo clippy --all-targets --locked --offline -- -D warnings`, `cargo test --locked --offline`.

## Current status

2026-12-08: owner approved Stages 4 and 5, a vision/roadmap document and continued
read-only work; Stage 6 (licence) is deferred. Stages 4 and 5 are committed (46 tests pass).
`docs/VISION.md` and `docs/ROADMAP.md` hold direction and the milestone plan. Roadmap M1
(in-session history: Hardware trend charts, History page Experimental) is committed; 54
tests pass.

**Direction change (owner, 2026-12-08):** Observatory is to absorb the owner's separate web
chat dashboard at `S:\AI\LOCAL` (Node + plain JS, not under git: treat as read-only) and
become one all-in-one AI workstation. The architecture review is written on branch
`unified-architecture`: `docs/architecture/2026-12-08-unified-architecture-review.md`
(recommends C: Tauri 2 + Rust core, LOCAL's frontend reused, Node server translated to Rust,
no open port) with a migration inventory, design direction and 8 owner decisions (§8).
Providers/harnesses addendum: `docs/architecture/2026-12-08-providers-and-harnesses.md`
(ACP v1 over stdio for external harnesses, OpenCode first after the foundation; normalised
event model and Observatory-owned thread records designed into chat parity; explicit
out-of-scope list). Static shell mockup: `design/mockup-shell.html` (open in a browser; sample data).
**Stopped here for the owner's decision.** Do not fetch Tauri, migrate LOCAL, or add
dependencies until the owner answers §8 of the review (now including the addendum's D1–D5). Roadmap M2+ is paused.

Branches: `master` (original, untouched), `telemetry-stages-0-3` (stages 0–5 + M1, the
preserved working egui version), `unified-architecture` (review docs + mockup; future
Phase 0 spike goes on its own branch from here).

## Not done yet (do not start without the owner's go-ahead)

- **Stage 6:** project LICENSE and third-party notices (F20) — deferred by the owner.
- GPU/VRAM telemetry, Atlas and any architectural change: explicitly deferred by the owner.

## Conventions for the next agent

- Add a metric source by implementing `telemetry::Collector`; never query hardware on the
  UI thread. Format every value through `readings` (dash for missing, GiB = 1024³).
- `ObservatoryApp::new` must stay offline; use `ObservatoryApp::with_collector` with a
  scripted collector to test live behaviour deterministically.
- Tests use eframe's `#[doc(hidden)]` `CreationContext::_new_kittest` / `Frame::_new_kittest`.
  They are stable only because eframe is pinned to `=0.33.3`; re-check them on any upgrade.
- Pages are identified by `navigation::PageId`; `pages::render` dispatches on it. To build a
  page: give it a body function, add its arm to `pages::render`, and change its `status` in
  `SECTIONS` (the badge and `tests/catalogue.rs` keep status and screen in agreement).
  Never dispatch on a title or a section index.
- Unimplemented pages go through `pages::planned`; parts of a working page that are still
  planned use `widgets::planned_section`. Never draw an enabled button without a handler:
  `tests/placeholders.rs` walks all 49 pages through egui's AccessKit tree and fails on one.
- Visual check without a window: an off-screen software rasterizer renders pages to PNG
  (scratch crate, not in the repo; it depends on this crate by path plus `image =0.25.10`).
  Re-create it if needed: tessellate `FullOutput.shapes`, rasterize the meshes with the font
  atlas from `textures_delta`.
- Write the failing test first, keep it in `tests/`, and record the red output in the
  commit message.
