# Observatory engineering audit — 2026-12-08

> **Note (2026-12-09, S7a):** the egui app this audit cites (`src/`, `tests/`) was retired from
> the working branch. Its code lives on the branch `telemetry-stages-0-3` (and `master`, and the
> tag `rollback/pre-egui-removal`), so the finding IDs F1…F22 and the file links below refer to
> that code. The core's tests moved to `crates/observatory-core/tests/`.

Scope: the whole `rust-observatory` repository at commit `d3aeee6` (branch `master`, clean tree).
Method: read every tracked file, the Git history and all six work packets; checked behaviour against the installed eframe 0.33.3 and sysinfo 0.37.2 sources; ran an independent build, test, clippy and fmt pass; and ran four runtime probes that compile the **unmodified** source files into a throwaway crate (`probe/probe.rs` next to this file).
No application code, dependency or lockfile was changed. The monitoring stack in the parent `Observatory` folder (Prometheus, Telegraf, Perses, scripts) was not touched.

## 1. Headline

**The CPU/RAM telemetry feature does not work in the shipped application, and the commit history says it does.**

- The sampler is shut down before it produces its first reading (F1).
- Even if it ran, the GUI throws the readings away and always draws an empty snapshot (F2).
- Even if both were fixed, nothing asks the window to repaint, so values would only change when the mouse moves (F3).
- None of the packet-06 UI work (CPU/RAM cards, GiB values, stale marking, removing no-op refresh buttons) exists (F4).

All 7 existing tests pass. They pass because none of them checks that a reading reaches the screen. The commit titled "Add telemetry integration with live refresh" (`d3aeee6`) and "Implement verified native CPU and RAM collector" (`ac3c91c`) overstate what was delivered.

The sampler's measurement logic itself is basically sound: units are correct bytes, invalid values are rejected, and the background thread produces valid readings at about 2 Hz when it is left running.

## 2. Independent verification results

| Check | Command | Result |
|---|---|---|
| Toolchain | `cargo 1.100.1`, `rustc 1.100.1` | — |
| Offline locked build | `cargo build --locked --offline` | Pass, **6 warnings** (unused `worker` JoinHandle, unused fields, dead `new_live` in main.rs) |
| Offline locked tests | `cargo test --locked --offline` | Pass, 2 unit + 5 contract tests |
| Clippy | `cargo clippy --all-targets` | 10 warnings (empty `if` bodies on buttons, useless `format!`) |
| Format | `cargo fmt --check` | 34 diffs across every source file |
| Runtime probes | `probe/probe.rs` (see §7) | All four confirm the defects below |

## 3. Findings, by priority

Severity: **P0** = feature broken / user is misled. **P1** = correctness or reliability defect. **P2** = maintainability or quality risk. **P3** = hygiene.

### P0 — confirmed defects

**F1. Production sampler is stopped immediately after startup.**
`src/main.rs:20-23` starts a `Sampler`, moves it into the app-creator closure, and `new_live` stores a *clone* (`src/app.rs:41`). eframe takes the creator as a `Box<dyn FnOnce>` and consumes it on first call (`eframe-0.33.3/src/native/glow_integration.rs:289-310`, `epi.rs:49`), which drops the captured original. `Sampler::drop` (`src/telemetry.rs:101-110`) sets the **shared** `running` flag to false, so the worker exits for every clone.
Probe 2 replicates main.rs exactly: after 3.5 s, `sampled_at` is `None` — not one reading is ever published. Probe 3 shows that dropping any clone freezes the survivor (newest sample 2.99 s old).
Root cause: `Sampler` is `Clone` but `Drop` stops the shared worker. Clone and stop-on-drop cannot coexist this way.

**F2. The GUI ignores the live snapshot.**
`update()` reads `self.telemetry.snapshot()` and passes it to `show(ctx, &new_snapshot)` (`src/app.rs:163-165`), but `show` never uses its `snapshot` argument. It renders `self.snapshot` (`src/app.rs:86`, `:154`), which is set to `Snapshot::default()` at construction and never written again. `observe::show` also ignores its argument (`_snapshot`, `src/pages/observe.rs:6`).
Probe 1 passes a snapshot of 42.5 % CPU and 16/64 GiB RAM into `show`; the rendered text on Mission Control and Hardware contains none of it.

**F3. No live repaint.**
There is no `request_repaint` / `request_repaint_after` anywhere in `src/`. egui only redraws on input, so the 500 ms refresh demanded by packet 06 does not exist.

**F4. Packet 06 UI requirements were not implemented**, although the packet's PASS condition (build + tests succeed) was met:
- Mission Control has no CPU/RAM cards and no "GPU/VRAM — Not connected" cards; it shows plain labels `GPU`, `CPU`, `Network (eth0, lo)`, `Power` (`observe.rs:35-38`).
- Hardware shows `N/A` for RAM total, no CPU %, no GiB, no source labels, no progress bars, no stale marker (`observe.rs:121-142`).
- The enabled no-op **Refresh Metrics** button is still there (`observe.rs:29`).
- `ObservatoryApp::new` was supposed to stay offline; it starts a real hardware sampler (`app.rs:25`). Probe 4 shows real CPU/RAM readings from the "offline" constructor, so headless tests touch hardware.

**F5. Status text misleads the user.**
- Footer always says **"Live telemetry mode"** (`app.rs:84`), including in the offline constructor and when the sampler is dead.
- `"Network (eth0, lo)"` (`observe.rs:35`) names Linux interfaces on a Windows workstation, which reads like detected data.
- Window title says "Scaffold v0.0.1" and README says "not a functional monitor", while the footer and commit messages claim live telemetry. These need to agree.

**F6. About 27 enabled buttons do nothing.** The README acceptance rule is "no enabled unimplemented actions".
- Alerts: `Critical`, `Warning`, `Info` (`observe.rs:63-65`).
- Recent Activity, Models, Agents, Creative, Traces, History: every tool rendered as an enabled button (`observe.rs:103, 171, 193, 215, 261, 283`).
- Mission Control: `Refresh Metrics` (`observe.rs:29`).
- Laboratory Experiments: all tools plus `Add to Queue` (`laboratory.rs:18, 27`).

### P1 — correctness and reliability

**F7. Shutdown does not stop or join the worker.** Packet 05 required "Stop and join the worker thread on Drop".
- The `JoinHandle` is discarded (`telemetry.rs:53`; compiler warns `unused variable: worker`).
- Locking the mutex (`telemetry.rs:106`) does not wake a thread in `park_timeout`. Only `Thread::unpark` does.
- `Drop` sleeps 1 ms on the caller's thread (the UI thread at exit) for no effect. Probe 3 measured `drop` returning in about 1.5 ms while the worker was still parked.
- Result: the worker can be mid-refresh when the process exits, and there is no shutdown guarantee for future collectors that hold files or handles.

**F8. CPU warm-up and interval can be cut short.** `thread::park_timeout` may return early (spurious wake-ups are allowed by std). The warm-up at `telemetry.rs:61` and the loop wait at `:89` therefore don't guarantee `MINIMUM_CPU_UPDATE_INTERVAL` (200 ms on Windows, `sysinfo/src/windows/system.rs:41`). Rare, but the packet explicitly required respecting it. Fix: wait until a deadline (loop), or wait on a stop channel with `recv_timeout`.

**F9. Metric semantics are undocumented, which will cause "wrong number" reports.**
- CPU on Windows is `100 − \Processor(_Total)\% Idle Time` from PDH (`sysinfo/src/windows/system.rs:102`). Task Manager uses *% Processor Utility*, which includes frequency boost and usually reads higher. Both are valid, but the UI must label which one it shows.
- RAM "used" is `ullTotalPhys − ullAvailPhys` (`sysinfo/src/windows/system.rs:169-170, 339-340`). That is close to Task Manager "In use" and excludes standby cache. Units are bytes; GiB conversion must divide by 1024³ and say "GiB", not "GB".
- `cpu_percent` is `f32` and `memory_percent` is `f64`. Harmless, but inconsistent.

**F10. `Snapshot` is not `Copy`**, contrary to packet 05 (`telemetry.rs:9`). All fields are `Copy`, so it can derive it. Minor, but it shows the packet's interface wasn't checked.

**F11. Panic paths.** `lock().unwrap()` on the UI thread (`telemetry.rs:97`) would crash the GUI if the worker ever panicked while holding the lock. `thread::spawn` panics instead of reporting failure. A dead worker is invisible today. Stale detection (F4) is the safety net, and it doesn't exist yet.

**F12. Hardware grid layout is broken.** `ui.end_row()` is called once after all 12 cells (`observe.rs:141`), so a "2-column" grid renders as a single 12-column row. A stray `‹` (U+2039) is appended to `N/A` for both temperatures (`observe.rs:136, 139`; visible in probe 1 output).

**F13. Integrations page requirement silently dead.** `library::show` matches `"Library"` (`library.rs:13`), but no page has that title, so the planned Ollama / ComfyUI / OpenCode-T3 / Prometheus "Not connected" cards never render. Packet 04's requirement is unmet.

### P2 — maintainability, tests and agent-suitability

**F14. Tests can't detect the failures that matter.**
- No test asserts that a sampled value appears on screen. `every_screen_renders_without_panicking` passes `app.snapshot.clone()` (always default) and only checks that *some* shapes were drawn (`main.rs:84-90`).
- `native_memory_uses_correct_units` compares sysinfo to sysinfo (`telemetry_contract.rs:80-88`), so it can't catch a display-unit bug.
- Untested: sampler lifecycle (drop/clone/join), stale detection, number formatting, repaint scheduling, and the main.rs startup path (where F1 lives).
- Two contract tests depend on live hardware and timing (10 s deadlines). They're useful, but they should be marked as hardware tests and kept apart from deterministic ones.

**F15. Ad-hoc test wiring.** The contract test pulls the module in with `#[path = "../src/telemetry.rs"]`, so the file compiles twice with different dead-code sets. The crate is binary-only, so integration tests can't reach `app` or `pages`. A small `src/lib.rs` with `main.rs` as a thin launcher would let tests use the real crate.

**F16. Duplicated and dead code.**
- The theme setup is copied three times (`app.rs:15-20`, `app.rs:31-36`, `main.rs:28-33`).
- `main.rs:26-40` is a dead duplicate of `new_live`.
- `ObservatoryApp` fields are all `pub`.
- `Arc<Sampler>` wraps a type that is already a shared handle.

**F17. Fragile page dispatch.** `pages::render` dispatches on raw section indices with `unreachable!()` (`pages/mod.rs:10-15`). Each page module then matches on title strings, and titles repeat across sections ("Models", "Experiments"). Reordering `SECTIONS` or renaming a page silently changes which screen renders. A typed page ID in the catalogue (`navigation.rs`) would let the compiler catch this.

**F18. Placeholder screens duplicate their header.** On 30 of 49 screens (all of Workbench, Library and Systems), `show` prints the heading and description, then `placeholder()` prints them again (`laboratory.rs:6-9` + `mod.rs:20-21`; same for `library.rs`). Lab pages render the same three tool chips three times under "Inputs / Trial Configuration / Results" (`laboratory.rs:48-71`). `.skip(3)` on a three-item list renders nothing (`laboratory.rs:35`). Mission Control shows its tool list twice.

**F19. The packet process accepted unmet work.** Every packet's PASS gate is "build and tests exit zero". That can't detect missing UI behaviour, ignored compiler warnings, or broken interface promises (F4, F7, F10, F13). Agents also wrote UTF-8 BOMs (`app.rs`, `telemetry.rs`, the test file, three packets) and mixed CRLF/LF line endings (`app.rs`). There is no `.gitattributes`, `.editorconfig` or fmt gate.

### P3 — licensing, offline operation, resources

**F20. Dependency licences are permissive. No GPL obligations.** `cargo metadata` lists 399 packages across all platforms, about 125 in the Windows build graph. All are MIT/Apache-2.0 or similar permissive licences. Items that need attention when distributing binaries:
- `epaint_default_fonts` — OFL-1.1 + Ubuntu Font Licence. Ship the font licence texts.
- `tiny-skia`, `tiny-skia-path` — BSD-3-Clause. Attribution required.
- `clipboard-win`, `error-code` — BSL-1.0.
- `r-efi` — MIT/Apache/LGPL triple licence. Choose MIT/Apache.
- `hexf-parse` (CC0-1.0), `libloading` (ISC).

**The project itself has no `LICENSE` file and no `license` field in `Cargo.toml`.** That has to be fixed before the repository is published as open source.

**F21. Offline operation holds.** `--locked --offline` build and test succeed from the local cache. There is no network code in `src/`. eframe's default features include `webbrowser`, which only opens a URL if a hyperlink is clicked; there are none. Caveat: a fresh clone on another machine needs one online `cargo fetch`, or a `cargo vendor` directory, before it can build offline.

**F22. Resource use is low today, but only because the UI never refreshes.** The 2 Hz PDH + `GlobalMemoryStatusEx` sampler is cheap. Once F3 is fixed, repaint only when a new sample arrives (the worker can hold a cloned `egui::Context` and call `request_repaint()`). Don't use an unconditional `request_repaint()` every frame, which would spin the GPU continuously.

## 4. Proposed fixes (design, not yet applied)

1. **Sampler ownership (F1, F7, F8, F11):** make `Sampler` a non-`Clone` owner that holds the `JoinHandle` and a stop `mpsc::Sender<()>`. The worker waits with `recv_timeout(remaining_until_deadline)`, so shutdown is immediate and intervals are never short. `Drop` sends stop and joins. If readers need to share data, add a cheap cloneable `SnapshotReader` (an `Arc<Mutex<Snapshot>>` read handle) that cannot stop anything. Spawn with `thread::Builder::new().name("observatory-telemetry")` and return `Result`. Recover from a poisoned lock with `lock().unwrap_or_else(|e| e.into_inner())`.
2. **Startup (F1, F4):** `main` creates the `Sampler` inside the creator closure and moves ownership into `ObservatoryApp`, so it lives exactly as long as the app. `ObservatoryApp::new` holds `Option<Sampler> = None` (truly offline). Delete the dead `main.rs::new_live` and put the theme in one helper.
3. **Data flow (F2):** `update` stores the new snapshot in `self.snapshot` (or `show` uses its argument). Pick one source of truth and remove the other.
4. **Repaint (F3, F22):** pass `cc.egui_ctx.clone()` to `Sampler::start`. The worker calls `ctx.request_repaint()` after publishing. As a fallback for stale display, call `ctx.request_repaint_after(1s)` in `update` while live.
5. **Display (F4, F5, F9, F12):** add a small pure formatting module (`format_percent`, `format_gib`, `freshness(sampled_at, now) -> Fresh|Stale|Warming|Unavailable`) and unit-test it. Build the Mission Control cards and Hardware rows from it. Label sources ("sysinfo · PDH idle-time", "GlobalMemoryStatusEx"). The footer shows Live / Stale / Offline from real state. Fix the grid rows and the stray character.
6. **Controls (F6, F13, F18):** route every planned action through one helper that renders a disabled, labelled control ("Planned"). Fix the Integrations branch title. Make `placeholder()` stop re-printing the heading.
7. **Structure (F15, F17):** add `src/lib.rs`, and give each catalogue entry a typed `PageId`. Do this after the telemetry fix, not with it.

## 5. Staged implementation plan

Each stage is one small packet with one writer, with acceptance tests written **before** the agent starts, and `cargo clippy --all-targets -- -D warnings` plus `cargo fmt --check` added to the PASS gate.

| Stage | Goal | Files | Acceptance evidence |
|---|---|---|---|
| **0. Guard rails** | `.gitattributes` (LF, no BOM), `.editorconfig`, one `cargo fmt` commit, `src/lib.rs` split with `main.rs` as a thin launcher, no behaviour change | new config files, `src/lib.rs`, `src/main.rs` | Same 7 tests pass; fmt/clippy clean |
| **1. Sampler lifecycle** | Fix F1, F7, F8, F10, F11 | `src/telemetry.rs`, its tests | New tests: drop joins within 100 ms; worker stops after drop; reader handle survives owner drop without stopping anything; no cloneable stopper; first sample ≥ 200 ms after start |
| **2. Live wiring** | Fix F2, F3; true offline `new` | `app.rs`, `main.rs` | Test: app built with a fake snapshot source renders "42.5 %"; test that main's construction path keeps receiving samples for 3 s (port of probe 2); offline `new` spawns no sampler |
| **3. Telemetry display** | F4, F5, F9, F12 | `pages/observe.rs`, new `format.rs` | Unit tests for formatting and stale logic; render-text tests for the Mission Control and Hardware cards, the dash for unavailable values and the stale label; owner does a manual visual check |
| **4. Honest placeholders** | F6, F13, F18; README/title/footer wording | `pages/*.rs`, `README.md` | Test that walks all 49 screens and asserts zero enabled buttons without a handler (inspect `WidgetInfo` or the AccessKit output); Integrations shows the four "Not connected" cards |
| **5. Catalogue typing** | F17 | `navigation.rs`, `pages/mod.rs` | Route tests unchanged and passing; `unreachable!` removed |
| **6. Release hygiene** | LICENSE choice, `license` field, third-party notices; optionally `cargo vendor` for fully offline clones | `LICENSE`, `Cargo.toml` | Owner decides the licence; `cargo-about`/`cargo-deny` only if the owner approves installing them |

Stages 1→2→3 are the critical path for working telemetry. Stage 4 can run in parallel in its own worktree. Stages 5–6 wait.

## 6. Recommendations for the agent workflow

- Write acceptance tests into the repo before the packet. Agents may not edit them; the reviewer checks the diff against **every** packet bullet, not just the exit code.
- Treat compiler warnings as failures (`-D warnings`). The ignored `unused variable: worker` warning was the visible symptom of F7.
- Commit messages should state what was verified, not what was intended.
- Keep hardware-dependent tests in their own file so a CI or VM run without PDH counters can skip them explicitly.

## 7. Runtime probe evidence

`probe/probe.rs` is built as a separate crate whose `lib.rs` includes the project's own `src/*.rs` through `#[path]`, so nothing in the repo is modified. Output from the run on 2026-12-08:

```
probe_1_show_ignores_snapshot_argument
  Mission Control: ...|Resource Overview|Refresh Metrics|GPU|CPU|Network (eth0, lo)|Power|...
  contains '42' = false, contains 'GiB' = false, contains 'Updated' = false
  Hardware: ...|RAM Total|N/A|...|CPU Temp|N/A‹|GPU Temp|N/A‹|...
  contains '42' = false, contains 'GiB' = false, contains 'Updated' = false
probe_2_main_lifecycle_freezes_sampler
  no sample at all (sampled_at = None)
probe_3_dropping_any_clone_stops_shared_worker
  drop took 1.5305ms (no join)
  surviving clone sample age = Some(2.9854811s)
probe_4_offline_constructor_spawns_thread
  ObservatoryApp::new snapshot after 1.5s: cpu_percent: Some(14.95), memory_used_bytes: Some(10906976256),
  memory_total_bytes: Some(34249510912) ...
```

Not verified: the GUI was not launched (owner rule: no desktop windows), so visual layout claims (F12, F18) come from code reading and rendered-text probes, not screenshots. Linux and macOS behaviour was not tested.
