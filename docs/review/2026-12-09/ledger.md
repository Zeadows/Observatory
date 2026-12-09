# Implementation ledger

One row per stage that was merged. Each stage was built in its own worktree, passed the full
gate and both self-tests, had its diff reviewed, was merged, and got a rollback tag.

Gate:
- `cargo fmt --all --check`
- `cargo clippy --workspace --all-targets --locked --offline -- -D warnings`
- `cargo test --workspace --locked --offline`
- `node --test app/ui/tests/*.test.js`
- `cargo build --release --locked --offline -p observatory-app`
- plain self-test (exit 0)
- chat self-test (`chat_verification.ok`)

Status words: **PASS** (verified, with evidence), **FAIL**, **BLOCKED**, **NOT TESTED**.
"Automated" means a test or the self-test proved it. "Manual" means a person checked it in the
real app or the Windows Sandbox.

| Stage | Priority | Scope | Commit / tag | Gate | Review | Notes |
|---|---|---|---|---|---|---|
| 1 | — | Discovery: reports 01–06, plan, decisions | `0339a23` | n/a (docs) | lead re-checked F1 and advisories | |
| 1b | — | Gap review (07), regression inventory (08), D14 experiment (09), amended plan (00 §7) | docs only | n/a | lead read all three | D14 confirmed silent truncation |
| S1a | P0/P1 | Storage integrity: compact request records (3,000-msg chat 8.3 MiB), durable writes + start-up sweep, newer-version read-only guard, settings BOM/backup-before-reset, damaged files + save failures shown, LOCAL v1 compat layer | merge `091f0e4`, tag `milestone/rev-s1a` | PASS: 357 Rust, 141 UI, chat self-test ok (plain self-test deferred to after S1b: pre-S1b it touched real data) | worker-reviewer: merge-with-fixes; 5 fixes applied (`3ef6e87`) | Read-only banner/Data card seen only in headless preview |
| S1b | P0/P2 | Lifecycle and paths: single-instance plugin 2.5.5 (only new lock entry), data-folder OS lock, self-test isolation, central `paths.rs`, start-up fault pages (13 cases), orderly shutdown (partial reply saved), telemetry pause when hidden | merge (this commit), tag `milestone/rev-s1b` | PASS: 390 Rust, 152 UI, both self-tests exit 0, chat ok, import check 0; real data dir has no lock file after self-tests | worker-reviewer: merge; 2 low fixes applied (`8d21a46`) | Lead fixed one merge seam (`startup_cleanup` now takes `AppPaths`). NOT TESTED (manual): second-launch focus, pause on real minimise, error page in real window |
| S2a | P0 | Content and boundary hardening | in progress | | | |

Baseline before Stage 2: 321 Rust tests, 134 UI tests, both self-tests pass (commit `e840e44`).
