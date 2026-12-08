# Handoff — Observatory Rust app

Last updated 2026-12-09. Active branch `phase0-tauri-spike` (see Branches below; `master` is
untouched). Read `docs/audits/2026-12-08-engineering-audit.md` for the finding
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

## Current s## Current status

**2026-12-09: unified app under way.** The owner approved the unified architecture (Tauri 2,
vanilla JS with no build step, Rust backend, localhost-only Ollama, read-only GPU telemetry)
and autonomous implementation, provided the originals are preserved, every milestone gets
a rollback tag and every milestone is verified. Decision record and Phase 0 measurements:
`docs/architecture/2026-12-09-phase0-and-reference-review.md`. Clean-room specs for
phases 2–5: `docs/architecture/research/2026-12-09-harness-patterns-spec.md`. Phase table:
`docs/ROADMAP.md`.

Phase 0 is **done**: `crates/observatory-core` (telemetry, readings, history; sysinfo only)
is shared by the egui app (root crate) and the new Tauri app (`app/`). Next is **Phase 1**
(shell and design system, Monitor parity, GPU via `nvidia-smi`, pause when minimised).

### Branches and rollback points

| Ref | What |
|---|---|
| `master` | original egui app, untouched |
| `telemetry-stages-0-3` | audit stages 0–5 + M1: the preserved working egui version |
| `unified-architecture` | architecture review, addendum, `design/mockup-shell.html` |
| `phase0-tauri-spike` | core split + Tauri app (current work) |
| tag `rollback/pre-tauri` | state before any Tauri work |
| tag `milestone/phase0-tauri` | Phase 0 verified |

### Rules that bind this work

- `S:\AI\LOCAL` is read-only: copy from it, never write to it (it is not under git).
- `S:\AI\Downloads\final` (reference pack, licence file missing) is read **only by Opus 4.6
  subagents**, which produce prose specs. The lead agent does not open it. No verbatim code
  from it enters this repo unless the owner produces the licence.
- Downloaded projects (goose, oi-kit, final) are never built or run.
- Never read `~/.config/opencode` or any credentials/`.env`.
- Never open the app window; use the headless self-test. Ask before pushing.

### How to verify a change

```
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
cargo test --workspace --locked --offline          # 54 Rust tests
node --test "app/ui/tests/*.test.js"               # 10 UI tests; a directory arg fails on Node 24
cargo build -p observatory-app --release --locked --offline
OBSERVATORY_SELFTEST_OUT=<scratch>/st.json OBSERVATORY_SELFTEST_IDLE_SECS=30 target/release/observatory-app.exe
```

The self-test keeps the window hidden, exits 0 after the page reports real values, and
writes page text, time to data, per-process memory and idle CPU. Phase 0 baseline: data in
2.4 s, ~195 MiB private, 6–7 % of one core idle. WebView2 prints a harmless
"Failed to unregister class Chrome_WidgetWin_0" on exit.

Visual check without the app: copy `app/ui` to a scratch folder, add a mock
`window.__TAURI__` (`core.invoke` for `telemetry_snapshot`/`telemetry_history`,
`event.listen`), inline CSS and JS into one file with the script at the end of `<body>`, and
render it with the HTML preview tool, in both themes and with an empty history.

### Earlier history

2026-12-08: Stages 4 and 5, `docs/VISION.md`, `docs/ROADMAP.md` and M1 (in-session history)
were committed on `telemetry-stages-0-3`. The owner then decided Observatory absorbs LOCAL;
the review and addendum on `unified-architecture` were approved on 2026-12-09.

## Not done yet

- **Stage 6:** project LICENSE and third-party notices (F20), deferred by the owner. The
  Tauri graph adds five unmodified MPL-2.0 crates to list.
- **Phase 5 decisions** (ACP crate, OpenCode permission config and network opt-outs).

ns for the next agent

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
