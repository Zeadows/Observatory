# Observatory: comprehensive review, findings and implementation plan

*2026-12-09. Stage 1 (discovery) output. Nothing in the app has been changed for this programme
yet. Detailed evidence lives in the six area reports next to this file:*

| Report | Area |
|---|---|
| `01-lifecycle-installer.md` | installer, upgrade/uninstall, single instance, shutdown, releases |
| `02-data-integrity.md` | every write path, versions, backup/restore, import, recovery tests |
| `03-providers-agents-security.md` | Ollama client, context, tools/permissions, security boundary |
| `04-performance-observability.md` | measurements on synthetic data (up to 20,000 chats), polling, Monitor |
| `05-ux-design-competitive.md` | every page in both themes, accessibility, competitor feature gap |
| `06-dependencies-architecture.md` | 248 shipped crates, advisories, licences, structure, docs, CI |

The lead re-checked the most important claims: the quadratic chat-file growth (mechanism
confirmed in `chat/request_record.rs`: each reply lists every earlier message), and the two
advisories report 06 could not settle (RUSTSEC-2026-0659 fixed in serde_json ≥ 1.0.156, we lock
1.0.157; CVE-2026-16633 fixed in pdf.js 6.2.108, we ship 6.5.438). Both are clear.

## 1. What is sound (keep it)

- Security boundary: Ollama is loopback-only and cannot be repointed; no model downloads, no
  cloud fallback; permissions are enforced in Rust; no `innerHTML` with untrusted text, no
  inline handlers; strict CSP; the HTML preview is isolated; the 51 commands agree across
  `main.rs`, `build.rs` and capabilities. (03, 06)
- Storage design: one JSON file per chat in LOCAL's byte-exact format, atomic writes, per-chat
  locks that prevent lost updates *inside one process*, import never writes to LOCAL. (02)
- Dependencies: Tauri 2.13.0 and pdf.js 6.5.438 are current; locked crates are at patched
  versions; no GPL/LGPL; `THIRD-PARTY-NOTICES.md` matches the lockfile exactly. (06)
- Streaming render cost is fine; idle CPU 0.5–1 % on Settings; ~315 MiB private memory. (04)
- Competitively, Observatory already leads on transparency ("What was sent"), the fit check and
  the loaded-models view. (05)

## 2. Findings, ranked

**Critical**
1. **Long chats break at about 850–900 messages.** Every reply's "What was sent" record lists
   every earlier message, so the file grows quadratically (11 MiB at 500 messages, 33 MiB at
   900). Past the 32 MiB limit the chat cannot open, vanishes from the list, and the next reply
   fails to save, with the failure only in the log. (04 F1, confirmed by the lead)

**High**
2. **No single-instance guard.** Two copies write the same files with process-local locks:
   198 of 400 concurrent saves were lost in a test; both copies also start `nvidia-smi`. (01, 02, 04)
3. **Upgrade puts "Delete the application data" one click away.** Tauri's default upgrade path
   runs the old uninstaller interactively. The fix must ship *before* the installer is used
   for real, because the uninstaller that runs is the installed one. (01)
4. **No backup or restore**; deletes are permanent. (02)
5. **Newer-version files are silently damaged** by this version (settings lost per-model data
   on first save; newer chat files rewritten). (02)
6. **Context overflow is probably silent.** No trimming, estimate or compaction; the meter
   only reflects the last reply. Needs one live Ollama check to confirm. (03)
7. **Chat list and search do not scale.** list() reads and parses every file: 0.5 s / 256 MiB
   at 1,000 chats, 14 s / 4.7 GiB at 20,000; runs twice per turn; typed searches are never
   cancelled; the UI renders every row (3 s at 20,000) and every message (1.2 s at 2,000). (02, 04)

**Medium**
8. Writes are not flushed before rename (power cut → empty chat that silently disappears);
   leftover `.tmp` files are never cleaned; half-copied uploads block re-import. (01, 02)
9. Damaged files and failed saves are invisible to the user ("interrupted", no reason). (02)
10. Closing the window loses a streaming reply; the documented shutdown clean-up never runs;
    start-up failures are invisible. (01)
11. Silent Ollama retries: up to 10 over ~100 s, not shown or recorded. (03)
12. No provider abstraction yet (the approved plan asked for one); Ollama's format runs
    through the permission path. (03)
13. The page can raise permissions with one unconfirmed call (not exploitable today). (03)
14. The pdf.js worker has no CSP. (03, known residual)
15. Telemetry keeps sampling and `nvidia-smi` keeps running while hidden/minimised. (04)
16. Accessibility: focus ring 1.4:1 (light) / 2.2:1 (dark) and invisible in forced colours;
    light-theme muted text, links, status colours and primary buttons below 4.5:1; status line
    re-announced every second, finished replies never announced. (05)
17. Edit/regenerate destroy the previous answer (no branching); only the last message is
    editable. (05)
18. Import: same-id chats never pick up new LOCAL messages; no progress, cancel or free-space
    check; 37 s for 20,000 chats. (02, 04)
19. The plain self-test can touch the real app-data folder (clears stale uploads, may create
    `skills/`). (04)
20. No CI; command-list agreement and JS import validity are not enforced by tests (a broken
    import already slipped through once); ~30 core tests live in the egui crate due for
    removal. (06)
21. The installer does not ship full third-party licence texts or pdf.js's licence file;
    `app/ui/tests` ships inside the app. (06)
22. Install folder is `%LOCALAPPDATA%\Observatory`; Tauri has no setting for
    `%LOCALAPPDATA%\Programs\Observatory` (an installer hook can do it for interactive
    installs). (01)

**Low**: unsigned builds; version typed in six places; no release tags/checksums; the log holds
paths; a link in a reply could carry file text out in one click; TOCTOU between check and read
(becomes high once write tools exist); Monitor's Loaded-models card below the fold; wording
inconsistencies; stale HANDOFF/ROADMAP statements; `isEvalSupported` passed to pdf.js 6 (no-op).

## 3. Scope honesty

Several items in the brief describe features that **do not exist yet**: web access, MCP,
subagents, agent orchestration, coding profiles with write/exec tools, a second provider,
saved metric history. This programme will **design** them (report 03 has the designs:
deny > ask > allow, backend-enforced profiles, subagent grants that can only narrow the
parent's authority, MCP and ACP through one approval engine) and build the **foundations**
they need now (provider interface, permission engine, event log). Building the features
themselves is roadmap Phases 3–5 and follows the 0.1.0 release, so that the daily-use app is
reliable first.

## 4. Implementation sequence

Each stage: plan → implement in a worktree (one writer per checkout) → full gate + both
self-tests → independent review of the diff → merge → milestone tag → HANDOFF updated. Gate:
`cargo fmt --check`, clippy `-D warnings`, `cargo test --workspace`, `node --test`, release
build, plain self-test, chat self-test (fake Ollama). Destructive tests use synthetic data in
temp dirs only. The real LOCAL archive is not imported until Stage 3 passes.

### Stage 2: safety, data integrity, lifecycle (first; mostly independent items)

| # | Work | Fixes | Acceptance |
|---|---|---|---|
| 2.1 | **Request records stop growing quadratically**: store per-reply message *references* (index + length) instead of copies, keep the rebuild-on-demand "What was sent"; one-pass trimming; migrate existing records lazily on read | F1 | A synthetic 3,000-message chat stays under 10 MiB, opens in < 300 ms, "What was sent" still exact in tests |
| 2.2 | **Single instance** (plugin if approved, else named-mutex "already running" exit); skipped in self-test mode; second launch focuses/restores the window | F2 | Second launch never creates a second process holding the data dir (test via two spawned processes on a temp data dir) |
| 2.3 | **Durable writes**: flush before rename, start-up clean-up of stale temp files and half-copied uploads | F8 | Crash-injection tests (kill between write and rename) leave every chat readable |
| 2.4 | **Show problems**: damaged files listed in Settings › Data with "keep a copy / remove"; failed saves reach the page with the reason (e.g. disk full) | F9 | Synthetic damaged file and simulated disk-full both show a message in the UI test |
| 2.5 | **Version guard**: refuse to rewrite chats/settings written by a newer version (read-only + banner); keep unknown keys | F5 | A "future" settings file round-trips untouched; test |
| 2.6 | **Orderly shutdown**: cancel streams and save the partial reply as "stopped"; run the shutdown clean-up; panic hook to the log; visible start-up failure | F10 | Test: close during a fake stream → partial reply saved; panic writes a log line |
| 2.7 | **Installer safety**: upgrade defaults to "do not uninstall" (hook/template); the delete-data box refuses junctions and says exactly what it removes; new installs to `%LOCALAPPDATA%\Programs\Observatory` while existing installs stay where they are | F3, F22 | Generated `installer.nsi` reviewed; Windows Sandbox walk-through (Stage 3.6) |
| 2.8 | **Security residuals**: pdf.js worker CSP (proved by a self-test probe); refused folders out of chips (Rust is the only source of "Developer mode on"); open-once-then-check file reads; symlink tests that fail instead of skip under a flag; native confirmation before raising permissions; outbound-link warning when the reply used file lookups; retries ≤ 3 and shown | F11, F13, F14, low items | Each has a regression test in `security_tests.rs` or the self-test |
| 2.9 | **Self-test isolation**: the plain self-test never touches the real data dir | F19 | Test asserts the data dir is a temp dir in self-test mode |
| 2.10 | **Telemetry pause** when hidden/minimised (keep a slow 5 s heartbeat for the Loaded card only if visible) | F15 | Idle CPU with window minimised measured before/after |

### Stage 3: backup, recovery, migration, import, installer reliability

| # | Work | Acceptance |
|---|---|---|
| 3.1 | **Data manifest + migration framework**: `observatory-data.json` with a schema version per store; migrations as pure functions; snapshot before any migration; chat files stay LOCAL `version:1`, Observatory additions are additive keys | Failed-migration test restores the snapshot |
| 3.2 | **Backup**: Settings › Data › "Back up now" writes a dated folder with a SHA-256 manifest (chats, settings, skills, uploads; not logs, exports or caches; no secrets exist today) | Round-trip test: back up → wipe temp dir → restore → byte-identical |
| 3.3 | **Restore**: validate + dry-run report, applied on next start after a snapshot of the current data | Corrupted-backup test is refused with a clear reason |
| 3.4 | **Trash**: deleted chats go to Observatory's own trash for 30 days; "Delete all" requires the existing typed confirmation and also goes to trash | Restore-from-trash test |
| 3.5 | **Import hardening**: dry-run report (new / same / differs / damaged), "differs" handled by keeping both, progress, cancel, free-space check, automatic backup before import | 20,000-chat synthetic import cancels cleanly and shows progress |
| 3.6 | **Installer verification** in Windows Sandbox: fresh install, reinstall, upgrade, downgrade, shortcuts, icon, Add/Remove entry, uninstall with/without the box | Checklist with screenshots (needs the owner's OK to run Sandbox, or the owner runs it) |
| 3.7 | **Release plumbing**: one version source (workspace version, none in `tauri.conf.json`), `docs/RELEASING.md`, `vX.Y.Z` tags, `SHA256SUMS.txt`, release notes; full licence texts and pdf.js licence in the installer; tests excluded from the bundle | Generated installer shows the Cargo version; licence files present in the install dir |

### Stage 4: providers, context, permissions foundation, observability, engineering

| # | Work | Acceptance |
|---|---|---|
| 4.1 | **Context honesty**: a token estimate for the next request before sending, a clear warning when it exceeds the model's context, **manual compaction** that shows exactly what was summarised and is undoable | Fake-Ollama tests; one live check if approved |
| 4.2 | **Provider interface** (minimal trait: list, details, chat stream, cancel, unload) with Ollama as the only implementation; local vs cloud flag in the type, cloud refused | Ollama path unchanged in tests; a fake second provider compiles and runs in tests |
| 4.3 | **Permission engine** (deny > ask > allow, backend-enforced, per-chat profile, project scope; Developer-mode *visibility* separate from *permission*); ask-card scopes "once / this chat / always for this folder" with a Settings list and reset | Engine unit tests incl. subagent-grant narrowing; UI cannot raise without native confirmation |
| 4.4 | **Chat index + list/search scaling**: index file outside `chats/`, rebuilt on mismatch; cancel stale searches; list refreshed once per turn; virtualised chat list; windowed message rendering for long chats | 20,000 chats: list < 200 ms, < 300 MiB; 2,000-message chat paints < 300 ms |
| 4.5 | **Observability**: in-session event log (model load/unload, retries, errors, permissions, cancellations) shown in a Diagnostics view; per-request timeline in "What was sent"; reply-to-hardware link; measured / estimated / unavailable labels everywhere | Each event type has a test; labels audited |
| 4.6 | **Engineering**: minimal GitHub Actions CI (fmt, clippy, tests, node tests); command-list drift test; static JS import test; move the ~30 core tests out of the egui crate; `rust-toolchain.toml`; find why the app suite takes 76 s | CI green on the private repo |

### Stage 5: interface, accessibility, functionality

| # | Work | Acceptance |
|---|---|---|
| 5.1 | Focus ring 2 px solid + forced-colours rule; light-theme tokens and the danger button to ≥ 4.5:1 | Contrast script passes for every token in both themes |
| 5.2 | Screen reader: status line not live; "Reply finished / failed" announced | Code review + Narrator check by the owner |
| 5.3 | Monitor: Loaded models near the top; wide layout above 1600 px; chart empty states; Fit disabled when empty | Preview renders at 1280, 1600, 2560 |
| 5.4 | **Branching** on edit and regenerate (‹ 1/2 ›), any user message editable, "What was sent" per version | Old answers always reachable; tests |
| 5.5 | Actionable errors (out of memory → "See VRAM", "Unload other models…"); wording pass ("context", "Fits in VRAM"); narrow-window behaviour; settings search; radio-group keyboard consistency | Preview renders + Node tests |
| 5.6 | Optional, if time allows: side-by-side model compare | — |

### Stage 6: regression and release 0.1.0

Full gate, both self-tests, the performance benchmarks re-run against Stage 1 numbers,
installer built and verified (3.6), `SHA256SUMS.txt`, release notes, architecture overview,
"how to add a command" and "how to release" docs, and a final requirement table with
PASS / FAIL / BLOCKED / NOT TESTED and evidence. Then the owner's real-window check, and only
after that the import of the real LOCAL archive (with the automatic pre-import backup).

**Dependencies between stages**: 2.1 and 2.2 first (data loss). 3.1 (manifest/migrations)
before 3.2–3.5 and before 4.4's index. 4.3 before any write tool, web access, MCP or subagent.
5.4 (branching) after 2.1 (record format) and 3.1 (migration). Release after everything.

## 5. Decisions for the owner (lead's recommendation first)

| # | Decision | Recommendation |
|---|---|---|
| D1 | `tauri-plugin-single-instance` 2.5.5 (Apache-2.0 OR MIT, official, no advisories, 1 new lockfile entry, one online `cargo fetch`) | **Approve**. The no-crate alternative can only exit; it cannot safely focus the open window |
| D2 | `sha2` as a direct dependency for backup checksums (already in the lockfile via Tauri's tooling) | **Approve** |
| D3 | A Rust-side native confirmation dialog for raising permissions (`tauri-plugin-dialog`, official, or `rfd`) | **Approve the official dialog plugin**, used from Rust only |
| D4 | Install folder for new installs: `%LOCALAPPDATA%\Programs\Observatory` (existing installs stay put) | **Yes** |
| D5 | Uninstaller "delete app data" box | **Keep**, with the junction guard and exact wording |
| D6 | WebView2 | **Online bootstrapper only** (Windows 11 has it); offline 127 MB build only if ever needed |
| D7 | Updates and signing | **Manual versioned releases with checksums; no updater; unsigned** for personal use; revisit if shared |
| D8 | Tray, start with Windows, background running | **Not in 0.1.0**; design later, off by default |
| D9 | Backup form and contents | **Folder + SHA-256 manifest**; chats, settings, skills, uploads; not logs/exports; restore applies on restart |
| D10 | Deleted chats | **Observatory trash, 30 days** |
| D11 | Import when LOCAL has a newer copy of an imported chat | **Keep both** (LOCAL's as a new chat), reported in the dry run |
| D12 | Chat files stay LOCAL `version:1` with additive keys | **Confirm** |
| D13 | Custom data / attachment location | **Defer** |
| D14 | One throwaway long prompt to a small installed Ollama model to confirm context overflow | **Approve** (or the owner runs it) |
| D15 | Compaction | **Manual only**, visible and undoable |
| D16 | Retries | **At most 3, shown live** |
| D17 | Permission profiles: Chat only (default), Chat + web, Coding, Coding + web | **Approve** the model; web profiles stay unavailable until a web backend is chosen |
| D18 | Web search backend (local SearXNG vs a public API) and fetch allow-list | **Decide later** (Phase 4) |
| D19 | Paths in logs | **Replace the user profile with `%USERPROFILE%`**, keep the rest |
| D20 | MCP | **Stdio only, every tool off by default, no remote MCP**, Phase 4 |
| D21 | Second provider (LM Studio / llama.cpp, loopback only) | **Later**; the interface lands now |
| D22 | GitHub Actions on the private repo (uses free private-repo minutes) | **Approve** |
| D23 | Windows Sandbox for installer tests (opens a Sandbox window) | **Owner runs it** from a checklist, or approves an agent doing it at a time the owner chooses |

## 6. Requirement status at the end of Stage 1

| Requirement (brief §11) | Status | Evidence |
|---|---|---|
| Prioritised findings and implementation plan | **PASS** | this file + reports 01–06 |
| Security, dependency and licence review | **PASS (review only)** | 03, 06; fixes pending in Stage 2/3 |
| Performance measurements | **PASS (baseline)** | 04 tables; re-measure in Stage 6 |
| Competitive feature-gap assessment | **PASS** | 05 feature-gap table |
| Reviewed and improved source | NOT TESTED | starts in Stage 2 |
| Repairs and enhancements | NOT TESTED | Stages 2–5 |
| Automated regression tests and manual checklist | NOT TESTED | each stage adds tests; checklist in Stage 6 |
| Versioned installer, checksum, release notes | NOT TESTED | Stage 3.7 / 6 |
| Architecture and maintenance documentation | NOT TESTED | Stage 6 |
| Remaining limitations and future work | NOT TESTED | Stage 6 |

## 7. Amended sequence (after the owner's decisions, the gap review 07, the regression inventory 08 and the D14 experiment 09)

The owner's rulings are in `decisions.md` and override section 5 where they differ. Each stage
is built in its own worktree, passes the full gate and both self-tests, has its diff reviewed
independently, gets merged and tagged `milestone/rev-<stage>`, and is entered in `ledger.md`.
Stages in the same wave own separate files and run in parallel.

**Wave 1 (P0/P1: data loss, crashes, the security hardening found so far)**
- **S1a: storage integrity** (`crates/observatory-chats`, `chat/request_record.rs`, settings service)
  - request records stop growing quadratically, migrated lazily, trimmed in one pass (F1, critical)
  - writes flushed before rename; stale temp files and half-copied uploads cleaned at start-up
  - version guard: newer files opened read-only and never rewritten; unknown keys kept
  - settings: a file with a byte-order mark is accepted; a damaged or wrong-shape file is backed up before any reset
  - damaged files listed for the user; failed saves reported to the page with the reason
  - LOCAL v1 compatibility moved into a dedicated layer, with round-trip tests (D12)
- **S1b: lifecycle and paths** (`main.rs`, start-up, `diag/`, `telemetry/`, a new `paths` module)
  - D1 single-instance plugin, registered first, plus an OS lock on the data folder (std `File::try_lock`)
  - both self-tests bypass the guard and always use a temp data dir
  - one module resolves every Observatory path (D13); the models folder and the LOCAL path move out of browser storage into settings
  - start-up faults shown in a fallback error window instead of crashing (`logs` or `chats` is a file, unreadable data)
  - orderly shutdown: streams cancelled, the partial reply saved as stopped, the documented clean-up actually runs, panic hook writes to the log
  - telemetry paused while hidden or minimised
- **S2a: content and boundary hardening** (Markdown renderer, attachments, links, preview, dev tools, applog)
  - Markdown parsing made linear (07: ReDoS), with a test corpus and a time budget per frame
  - image size check before decoding, also when the header can't be read
  - the deceptive-link check applied to plain links
  - an outbound-link warning when the reply used file lookups
  - UNC paths refused in the Usage and import boxes
  - pdf.js worker CSP, proven by a self-test probe
  - refused folders removed from the chips; one source for "Developer mode on"
  - files opened once, then checked and read through the same handle (TOCTOU)
  - symlink tests that fail rather than skip under a flag
  - D19 log redaction and structured logs
  - self-test listeners compiled out of release builds where practical

**Wave 2 (P0 permissions; P1 backup and import; P2 installer and release; can run together)**
- **S2b: permission engine** (D3, D17)
  - deny > ask > allow, enforced in Rust when a tool runs, with profiles
  - read, write and execute kept separate; explicit workspace scopes; approvals tied to scope and action, lasting for the session
  - raising a permission needs a native confirmation, from Rust only
  - Developer-mode visibility kept separate from permission
  - subagent grants can only narrow their parent's authority (built as a type and tested, even though subagents don't exist yet)
  - ask-card scopes, and a list of saved permissions in Settings with reset
- **S3: data manifest, migrations, backup and restore, trash, smart import** (D9, D10, D11, D2)
  - backup and export destinations chosen by the user through the native dialog, from Rust only
- **S4: installer and release**
  - D4: test the move to `Programs` and keep it only if it's reliable
  - D5: delete-data guard, or remove the box
  - never uninstall during an upgrade; detect a missing WebView2 runtime
  - D7: one version source, `RELEASING.md`, SHA-256 checksums, release notes, dependency inventory, full licence texts; tests excluded from the bundle
  - D22 CI with actions pinned by SHA
  - D23 Sandbox `.wsb` and checklist

**Wave 3 (P3)**
- **S5: context and inference** (D15, D16, D21)
  - `truncate:false` on every request
  - effective context read from `/api/ps`
  - an estimate before sending, with a warning before overflow
  - truncation detected by comparing `prompt_eval_count` with the estimate
  - manual, non-destructive compaction showing summaries and excluded messages
  - at most three visible retries with backoff, only for temporary failures, never repeating a tool call
  - a minimal provider trait
  - an in-session event log shown in a Diagnostics view

**Wave 4 (P4)**
- **S6: interface**
  - focus ring and contrast
  - screen-reader announcements
  - Monitor layout
  - chat index, a virtualised list and windowed message rendering (performance)
  - branching on edit and regenerate
  - actionable errors, wording, the narrow window, settings search
  - loading, empty and error states checked against inventory 08

**Wave 5 (P5 and release)**
- **S7**
  - design docs for D18 (search) and D20 (MCP)
  - architecture overview, "add a command" and "release" docs
  - moving the egui tests
  - the full regression run against inventory 08
  - performance re-measured against report 04
  - installer 0.1.0 with checksums and notes
  - the final PASS / FAIL / BLOCKED / NOT TESTED report

The owner then runs the Sandbox checklist and the real-window check. The real LOCAL import comes
only after S3's backup, restore and migration tests pass and the owner has checked the app.
