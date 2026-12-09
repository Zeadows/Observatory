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
| W1 | P0/P1 | S1a storage, S1b lifecycle+paths, S2a hardening (parallel worktrees) | in progress | | | |

Baseline before Stage 2: 321 Rust tests, 134 UI tests, both self-tests pass (commit `e840e44`).
