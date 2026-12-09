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
| S2a | P0 | Content/boundary hardening: linear Markdown + 7 other end-anchored regexes fixed (100 KB corpus < 50 ms), image header fail-closed before decode, look-alike check on all links + ask-before-open after file reads, UNC refused (usage/import), pdf.js worker CSP (self-test probe), Rust single source of Developer mode, handle-based reads (TOCTOU), D19 structured redacted logs + retention + diag_export, panic payload redaction, self-test gate test | merge `6e1836b`, tag `milestone/rev-s2a` | PASS: 413 Rust, 169 UI, both self-tests exit 0, chat ok, import 0, no nvidia-smi left. Lead's independent timing: 14 adversarial 200 KB inputs all < 85 ms | worker-reviewer: merge-with-fixes (2 regex hot paths, panic text); fixed (`3a568e1`, `a1a9f31`) | Symlink tests need Developer Mode/admin (junctions run). BMP/AVIF now refused. Usage walk has no cap/cancel. NOT TESTED (manual): link-confirm wording, worker CSP in real WebView2 |
| S3 | P1 | Data manifest + migration framework (snapshot, rollback, missing manifest = oldest), backup (user-chosen folder via native picker from Rust, SHA-256 manifest, allow-list, consistent under store locks, verified), restore (dry run, bound to the previewed manifest hash, staged, applied on restart after a pre-restore backup, journalled commit point, rollback, unknown files kept aside), 30-day trash with attachments (restore, restore all, delete forever, typed empty), smart LOCAL import (skip identical, append verified prefix, diverged copies with new ids, provenance, no duplicates, backup first, progress, cancel, LOCAL read-only), export destination; deps sha2 + tauri-plugin-dialog (D2, D3, D3a) | merge `2e0784b`, tag `milestone/rev-s3` | PASS: `scripts/check.ps1` all passed on merged main (480+ Rust, 180 UI, both self-tests, licences, installer safety) | worker-reviewer: merge-with-fixes (leftover rollback hazard, manifest, kept files, staging binding, delete timeout); all fixed | NOT TESTED: native folder picker (needs window), S3 screens in real window, real LOCAL import (deliberately: owner check first) |
| S4 | P2 | Installer: upgrade = update mode (no delete box, data kept; in-place detection normalised), delete box guarded (reparse points at any depth, fail-closed listing, exact two folders), WebView2 embedBootstrapper (Microsoft-signed, SHA-256 recorded) + 0.0.0.0 repair; D4 kept old folder (silent installs can't be made reliable); one workspace version; RELEASING.md, checksums, THIRD-PARTY-LICENSES.txt; tests excluded from bundle (gen/ui); CI (SHA-pinned, read-only); Sandbox kit + per-step command files | merge `ee779b3`, tag `milestone/rev-s4` | PASS: `scripts/check.ps1` all passed on merged main (fmt, clippy, tests, node, release, both self-tests, licences up to date, installer data-safety 40 pass / 2 skipped symlink) | worker-reviewer: merge; 7 low fixes applied | NOT TESTED: real installer run (Sandbox checklist), CI on GitHub, WebView2 repair download, no rust-toolchain.toml (would break offline builds) |

Baseline before Stage 2: 321 Rust tests, 134 UI tests, both self-tests pass (commit `e840e44`).
