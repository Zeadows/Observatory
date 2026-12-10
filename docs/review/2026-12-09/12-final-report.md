# Review 12: final requirement report (before 0.1.0)

*2026-12-09, stage S7b. Branch `worktree-agent-aeaa3d539ec25371e` from `phase0-tauri-spike` at
`f2778a7` (S1a, S1b, S2a, S2b, S3, S4, S5, S6a, S6b merged), then with S7a (`4beebac`: docs,
design notes for D18 and D20, the owner-approved removal of the egui app) merged in as `0c911d6`.
The gate and the self-tests were re-run on the merged code; the store, Markdown and UI
measurements in 11 were taken just before the merge, on code that S7a did not change.*

The owner's rules for this report: *"Report each requirement as PASS, FAIL, BLOCKED or NOT
TESTED, supported by evidence. Never claim successful verification without performing it."* and
*"Clearly distinguish automated verification, manual verification, unresolved defects and
untested assumptions."*

**Words used**
- **PASS (auto)**: a test, the gate or a self-test proved it, and it was run again in this stage.
- **PASS (doc)**: a document or decision record is the deliverable and it exists; read in this stage.
- **NOT TESTED (manual)**: needs a person, a real window, the Windows Sandbox or the real Ollama.
  Nobody has done it yet. **No manual check has been done by anyone in this programme.**
- **FAIL**: checked, and the requirement is not met (yet).
- **BLOCKED**: cannot be checked until something else happens.
- Many rows are **PASS (auto) + NOT TESTED (manual)**: the logic is proven, the look or the real
  window is not.

## 1. Summary

58 requirement rows in sections 2, 3 and 4 (10 deliverables, 23 findings, 25 decisions and the general
instruction). A row with mixed parts is counted under its weakest part (FAIL, then BLOCKED, then
NOT TESTED, then PASS with a part not tested, then PASS).

| Status | Rows |
|---|---|
| PASS, nothing outstanding (auto or doc) | 26 |
| PASS (auto) with a named part NOT TESTED (manual, live or Sandbox) | 31 |
| NOT TESTED (D23: Sandbox checklist never run) | 1 |
| BLOCKED | 0 |
| FAIL | 0 |

B8 and D7 were FAIL (open) when S7b wrote this report; the lead then made the 0.1.0 release
artefacts (version bump `9f455ee`, installer, checksums, notes), so both are now PASS with the
Sandbox run NOT TESTED.
**No functional defect was found in this stage.** Five of report 04's performance targets are
still missed (section 5, items 4–8). Open questions for the owner are in section 6.

Automated evidence in this stage (`scripts/check.ps1`, "All checks passed", full log in the gate
section at the end): fmt, clippy `-D warnings`, **574 Rust tests passed / 0 failed / 5 ignored**
(live-Ollama and opt-in; 597 before the merge, the difference is the 23 egui-screen tests removed
with the egui app), **270 UI tests passed** (265 + 5 added in S7b), release build, plain
self-test (page after 2.7 s), chat self-test (`chat_verification.ok = true`, page after 12.1 s),
third-party files up to date, installer data-safety test 40 passed / 0 failed / 2 skipped
(symbolic links need admin or Developer Mode in the test environment).

## 2. The brief's deliverables (00-plan §6)

| # | Requirement | Status | Kind | Evidence | Remaining |
|---|---|---|---|---|---|
| B1 | Prioritised findings and implementation plan | PASS (doc) | — | `00-plan.md`, reports 01–07, 09; ledger | — |
| B2 | Security, dependency and licence review | PASS (doc) + NOT TESTED (`cargo audit`) | review | 03, 06, 07; licences: `update-third-party.ps1 -Check` passed today (247 shipped crates, no GPL/LGPL, 5 MPL-2.0 unmodified) | See section 8: `cargo audit` has never been run; the six crates added since (D1, D3, D3a) have no advisory check on record except the single-instance plugin |
| B3 | Performance measurements | PASS (auto) | headless | 04 (baseline), `11-performance-remeasure.md` (this stage) | Real-window numbers NOT TESTED (11 lists them) |
| B4 | Competitive feature-gap assessment | PASS (doc) as of 2026-12-09 | review | 05; section 9 below | Currency not re-checked online (this stage is offline) |
| B5 | Reviewed and improved source | PASS (auto) | gate | 9 stages merged, each with gate + independent review + fixes (ledger) | — |
| B6 | Repairs and enhancements | PASS (auto) + NOT TESTED (manual) | gate | Sections 3–4 | Real window, Sandbox, live Ollama |
| B7 | Automated regression tests and manual checklist | PASS (auto) | gate | `10-regression-run.md` (88 feature rows, 77 commands); section 7 checklist | 8 rows manual only |
| B8 | Versioned installer, checksum, release notes | PASS + NOT TESTED (Sandbox) | auto + doc | Version 0.1.0 (`9f455ee`); `Observatory_0.1.0_x64-setup.exe`, 7,138,655 bytes, SHA-256 `6ce27412…990093` in `SHA256SUMS.txt`; `check-installer.ps1` all passed; data-safety 40/0/2; full gate passed on `9f455ee`; notes in `docs/releases/v0.1.0.md` | The installer has not been run (Sandbox checklist, owner) |
| B9 | Architecture and maintenance documentation | PASS (doc) | doc | Merged with S7a and read in this stage: `docs/ARCHITECTURE.md`, `docs/ADDING-A-COMMAND.md`, `docs/RELEASING.md`, the chat contract, the D18/D20 design notes, `docs/architecture/2026-12-09-egui-retirement.md` | — |
| B10 | Remaining limitations and future work | PASS (doc) | — | Sections 5, 6, 8 of this report; HANDOFF "Not done yet" | — |

## 3. Findings from the plan (00-plan §2)

| # | Finding | Status | Kind | Evidence | Remaining defects or limits |
|---|---|---|---|---|---|
| F1 | Long chats break at ~850 messages (quadratic records) | PASS | auto | `chat::request_record::tests::growth_is_linear_not_quadratic`, `a_3000_message_chat_stays_under_10_mib_and_opens_fast`; `durability_tests::a_save_that_would_pass_the_read_limit_is_refused_and_the_file_is_unchanged`; re-measure: a 3,000-message chat is 10 MiB and opens (11) | System prompt and tool definitions still stored per record (linear). Versions can grow a chat to the 32 MiB cap: the save is then refused with a plain message; deleting versions is not built (owner decision, section 6) |
| F2 | No single-instance guard | PASS + NOT TESTED (manual) | auto | `lifecycle::instance::tests` (3), `lifecycle::lock::tests` (4, across two processes), `lifecycle::startup::tests::a_second_start_on_the_same_folder_is_refused_while_the_first_runs` | Second launch focusing the real window: Sandbox §3 |
| F3 | Upgrade offers "delete data" | PASS + NOT TESTED (manual) | auto | `scripts/test-installer-safety.ps1` 40/0/2 today, incl. "upgrade (in place), even with /DELETEAPPDATA: nothing deleted" | Real installer runs: Sandbox §4–6, §8, §11. Protects upgrades *from* the first build that carries the hook |
| F4 | No backup or restore; deletes permanent | PASS + NOT TESTED (manual) | auto | `data::backup`, `data::restore` (crash at every step, commit point, tamper), `data::trash`, `data::manifest` tests; `backup.test.js` (11) | Native folder picker and the restart-applied restore never run in a real window |
| F5 | Newer-version files silently damaged | PASS | auto | `chat::storage_tests::a_chat_from_a_newer_version_opens_read_only_and_is_never_rewritten`; `settings::tests::a_newer_settings_file_is_read_but_never_saved_over`; `local_v1::tests::a_newer_upload_description_is_never_rewritten`; `index_tests::a_newer_versions_index_is_not_trusted_and_never_overwritten` | — |
| F6 | Context overflow silent | PASS + NOT TESTED (live) | auto | D14 (09) proved the silent cut and that `truncate:false` is honoured (`stream:false`); `s5_tests::an_over_long_request_is_refused_typed_and_never_truncated`; ST `verify_overflow_chat` | Streaming `/api/chat` with `truncate:false` against the real Ollama: S5 live check |
| F7 | Chat list and search do not scale | PASS (list) / limit (search) | auto | `index_tests` (10); re-measure (11): list at 20,000 chats warm in ms instead of 14 s; virtual list and windowed messages (`history.test.js`) | Search still reads every chat file (flat memory, cancellable, but seconds at 20,000) |
| F8 | No flush before rename, stale temp files, half uploads | PASS | auto | `durability_tests` (10) incl. `killing_the_process_mid_save_never_damages_a_chat`; `chat::storage_tests::start_up_removes_left_over_temporary_files_and_moves_orphaned_uploads` | The folder itself is not fsynced on Windows (documented) |
| F9 | Damaged files and failed saves invisible | PASS | auto | `damaged_chats_are_listed_with_the_reason_and_moved_aside_on_request`; `a_reply_that_cannot_be_saved_reaches_the_page_with_the_reason`; `storage.test.js` (5) | — |
| F10 | Closing loses a streaming reply; start-up failures invisible | PASS + NOT TESTED (manual) | auto | `lifecycle::shutdown::tests::exit_saves_a_streaming_reply_as_stopped_within_the_bound`; `lifecycle::startup::tests` (13); `lifecycle.test.js` fault page | Close the real window mid-reply; fault page in a real window (Sandbox §7) |
| F11 | Silent Ollama retries | PASS + NOT TESTED (live) | auto | `ollama::tests::no_policy_makes_more_than_three_attempts` and 7 more; `s5_tests::a_busy_ollama_is_retried_visibly_…`; ST `verify_retry_chat` | What a real busy Ollama sends (S5 live check) |
| F12 | No provider abstraction | PASS | auto | `ollama::tests::the_ollama_provider_streams_and_reads_context_through_the_trait`, `only_local_providers_are_accepted`; `s5_tests::the_capability_check_still_sees_every_request` | Settings and Skills keep the loopback client for model management (documented) |
| F13 | Page can raise permissions with one call | PASS + NOT TESTED (manual) | auto | `permissions::tests` (token, raise, dialog mapping, stacked dialogs); `settings_values_are_checked`; `permissions.test.js › "permissions change only through the permission commands"` | **The native confirmation dialog has never been seen in a real window** (button order, default, Esc come from reading rfd 0.18.0) |
| F14 | pdf.js worker has no CSP | PASS | auto (real WebView2) | `worker_csp::tests` (4); chat self-test `page.preview.worker` (eval, Function, fetch to canary and IPC blocked; canary 0 connections) | `new WebSocket`/`new Worker` in a worker don't throw (blocked asynchronously; proven by the canary) |
| F15 | Telemetry runs while hidden | PASS + NOT TESTED (manual) | auto | `gpu::tests::pause_ends_the_tool_and_resume_starts_it_again`, `a_quick_minimise_and_restore_…`; re-measure (11): paused, nvidia-smi is ended and idle falls from 9.3–12.1 % to 1.5–2.8 % of one core | A real minimise/restore. 04's R6 target (≤ 0.3 %) is missed: WebView2 keeps rendering (section 5) |
| F16 | Accessibility (focus, contrast, announcements) | PASS + NOT TESTED (manual) | auto | `contrast.test.js` (4: every token pair AA, ring 3:1, forced colours, reduced motion); `announce.test.js` (18) | NVDA/Narrator, a real contrast theme, real 200 % scaling, reduced-motion setting. Radio groups without arrow keys (05 A4) unchanged |
| F17 | Edit/regenerate destroy answers | PASS + NOT TESTED (manual) | auto | `branches::tests` (12), `s6a_tests` (11); ST versions steps | Real LOCAL opening a chat with `branches` |
| F18 | Import: same id, progress, cancel, free space | PASS | auto | `data::smart_import::tests::an_earlier_copy_is_recognised_and_never_duplicated`, `data::import::tests::smart_import_sorts_every_chat_and_never_duplicates_on_repeat`; `backup.test.js` progress | Plan 3.5's "20,000-chat import cancels cleanly" was **not** measured at that size (cancel is tested on small sets) |
| F19 | Plain self-test touches real data | PASS | auto | `diag::selftest::tests::the_self_test_environment_is_a_fresh_temporary_folder_with_the_fake_ollama`; both self-tests ran today in temp folders | — |
| F20 | No CI; command lists and JS imports unenforced; core tests in the egui crate | PASS | auto | `commands_match_everywhere_…`, `every_command_is_registered_declared_and_granted_once`, `ipc.test.js` (S7b); a broken import fails both self-tests (real module graph); the 30 core tests now live in `crates/observatory-core/tests/` and passed in the merged gate | CI ran on GitHub and passed (run 48242732517, commit `6214a09`, 2026-12-09), after the lead fixed three timing-sensitive tests and a licence-file sort that differed between PowerShell 5.1 and 7 |
| F21 | Licence texts not shipped; tests inside the app | PASS | auto | `release_tests::installer_ships_licences_and_uses_the_hooks`, `embedded_page_is_app_ui_without_its_tests`; third-party check passed today | — |
| F22 | Install folder `%LOCALAPPDATA%\Observatory` | PASS (decision) | doc | D4 ruling: kept, because silent installs can't be moved reliably (RELEASING §8) | — |
| Low | Unsigned builds; version in six places; no tags/checksums; paths in log; link exfiltration; TOCTOU | PASS except signing | auto | `release_tests::version_is_written_once_in_the_workspace`; `applog::tests::owner_folders_become_aliases_…`; `security.test.js` outbound-link question; `dev::service::tests::a_folder_swapped_for_a_junction_between_check_and_read_is_refused`, `a_file_replaced_by_a_hard_link_after_the_check_is_refused_by_its_handle` | Unsigned by decision (D7). Release tags `v*` not yet made (B8) |

## 4. Owner decisions D1–D23 and the general instruction

| # | Decision (short) | Status | Kind | Evidence | Remaining |
|---|---|---|---|---|---|
| D1 | Single-instance plugin, registered first, plus an OS lock | PASS + NOT TESTED (manual) | auto | `lifecycle::instance::tests::the_plugin_is_registered_first_and_never_in_self_test_mode`, `a_second_launch_restores_shows_then_focuses`; lock tests across processes | Real double launch (Sandbox §3) |
| D2 | `sha2`, reuse the locked version | PASS | auto | `sha2 = "=0.11.3"` was already in `Cargo.lock` before S3 (the lockfile diff since `e840e44` adds only the six D1/D3/D3a packages); backup tests hash with it | — |
| D3 | Native dialog from Rust only; raises confirmed; bound to scope and action | PASS + NOT TESTED (manual) | auto | `permissions::tests` (raise prompts name their scope; one-time tokens not reusable or transferable; every rfd answer mapped; the plugin's Esc-as-yes mapping refused); `the_page_cannot_reach_a_dialog_or_file_plugin` | Dialog in a real window |
| D3a | rfd, tauri-plugin-fs (never registered), no webview dialog/fs permission | PASS | auto | `commands_match_everywhere_and_the_page_gets_no_dialog_or_fs_permission`; `main.rs` registers only `tauri_plugin_dialog` and the single-instance plugin (read today) | No advisory check on record for rfd 0.18.0, tauri-plugin-dialog 2.9.0, tauri-plugin-fs, tauri-plugin, objc2-uniform-type-identifiers |
| D4 | `Programs` folder only if reliable, else keep | PASS (kept) | doc | RELEASING §8 gives the reason (`/S` installs have no early hook point) | — |
| D5 | Delete box: unticked, never on upgrade, refuses links; else remove | PASS + NOT TESTED (manual) | auto | data-safety test 40 passed today (junctions, reparse points at any depth, listing errors, in-place detection); 2 symbolic-link cases **skipped** (no privilege) | Sandbox §8, §10; the 2 symlink cases on a machine with Developer Mode |
| D6 | Evergreen WebView2, detect a missing runtime | PASS (S4) + NOT TESTED (manual) | auto in S4 | `check-installer.ps1` (Microsoft signature on the embedded bootstrapper) passed in S4 (ledger); **not re-run in S7b** (no installer was built) | Running the bootstrapper on a PC without WebView2 (Sandbox §9 covers "already present" only) |
| D7 | Manual versioned releases, SHA-256, notes, inventories, build docs; unsigned; prepare signing | PASS + NOT TESTED (Sandbox) | auto + doc | `release_tests` (4); `checksums.ps1`; THIRD-PARTY files checked; RELEASING §1–12 incl. §11 signing preparation; the 0.1.0 artefacts in B8 | See B8 |
| D8 | No tray/autostart; closing ends owned processes only | PASS | auto | no tray or autostart code; `lifecycle::shutdown::tests` (3); `child::tests::closing_the_job_kills_its_processes`; check after the self-tests: no `nvidia-smi.exe` left (11) | Real window close: manual |
| D9 | Versioned backups, chosen destination, consistent, dry run, pre-restore backup, staged, rollback, no credentials | PASS + NOT TESTED (manual) | auto | `data::backup`, `data::restore`, `data::picker`, `data::safety` tests; `backup.test.js › "backup, restore and export never send a path"` | Native picker; a restore through a real restart. No credential store exists, unknown files are left out by the allow-list |
| D10 | 30-day trash, restore one/all, delete, empty, attachments | PASS | auto | `data::trash` tests, `s3_tests::a_chat_and_its_uploads_move_out_and_back_byte_for_byte`, `s6a_tests::trash_and_restore_keep_every_version_byte_for_byte`; `backup.test.js` trash (2) | Look in a real window |
| D11 | Smart import: skip identical, append prefix, diverged as copies, preview, no duplicates on repeat | PASS | auto | smart-import tests (above); `import_dry_run_reports_without_writing`; `backup.test.js › "the smart import lists new, identical, appended, copied and damaged"` | **Real LOCAL import is the owner's last step** |
| D12 | LOCAL v1 layer, unknown fields kept, round trip | PASS | auto | `local_v1::tests` (11) incl. byte-for-byte round trips, unknown fields, summaries, versions | The real LOCAL app reading Observatory-written files: NOT TESTED |
| D13 | Keep data location; central paths; user picks backup/export destinations | PASS + NOT TESTED (manual) | auto | `paths::tests::no_other_module_builds_observatory_paths` (3 tests); export/backup through the Rust-side picker | Native picker |
| D14 | One bounded local Ollama experiment | PASS | manual, done by the lead with the owner's approval | `09-d14-context-experiment.md` (Ollama 0.40.21, llama3.1:8b, 10 requests) | — |
| D15 | Manual compaction; originals kept; show context, reply room, summaries, excluded; warn; never discard silently | PASS + NOT TESTED (live) | auto | `chat::context::tests` (8); `s5_tests::a_summary_round_trip_never_touches_the_original_messages`; `context.test.js` (meter, 85 % warning, hold above 100 %, ranges) | Chat templates accepting the summary as a user message (S5 live check) |
| D16 | ≤ 3 visible retries, backoff, temporary failures only, cancel, manual retry, no duplicate message or tool call | PASS + NOT TESTED (live) + **open question** | auto | retry tests (above); `retry_after_a_failure_resends_the_same_turn_without_a_second_question`; `a_stream_cut_after_content_is_never_retried` (so no tool round is retried automatically) | Manual **Retry** after a reply that failed during a tool round regenerates it, so the model may call tools again (each call re-checked by the engine). See section 6 |
| D17 | Four profiles, enforced in Rust at execution, explicit scopes, R/W/X separate, session approvals, default deny, no self-raise | PASS + NOT TESTED (manual) | auto | `permissions::tests` incl. `nothing_inside_a_chat_file_tool_output_or_a_skill_can_raise_a_profile`, `new_chats_default_to_chat_only_and_never_get_tools`, `revoking_mid_reply_refuses_the_next_call`; ST lookup through the engine | Only read exists; web profiles are greyed out; no shell tool exists, so nothing claims folder-limited execution. Dialog in a real window |
| D18 | Search/retrieval design; SearXNG preferred; off by default | PASS (doc) | doc | `docs/architecture/2026-12-09-d18-search-design.md` (read): search interface with SearXNG first, off by default and explicit whenever data leaves the machine, SSRF and DNS-rebinding protection, retrieved content treated as untrusted, settings with defaults and resets, test plan, candidate crates for approval | A design only: no web access exists in 0.1.0 (no network tool in `dev::`; Chat + Web profiles greyed out) |
| D19 | Structured, aliased, redacted logs; opt-in detail; rotation and retention; cleaned exports | PASS | auto | `applog::tests` (15) incl. credentials, aliases, retention, panics, export; ST `verify_log` (no message text) | Verbose mode is an environment variable, not a setting; redaction of paths is pattern-based |
| D20 | Local MCP design, approvals per server/tool, no remote | PASS (doc) | doc | `docs/architecture/2026-12-09-d20-mcp-design.md` (read): nothing configured automatically, no remote servers, verified executable and minimal environment, time limits, cancel and clean-up, per-tool approvals through the S2b engine, logging and "What was sent", test plan | A design only: no MCP code exists in 0.1.0 |
| D21 | Minimal provider trait, Ollama only | PASS | auto | provider tests (F12) | — |
| D22 | GitHub Actions, SHA-pinned, minimal permissions, synthetic only, matching local commands | PASS | auto | `.github/workflows/ci.yml`: actions pinned by full SHA (checkout, setup-node, cache), `contents: read`; `scripts/check.ps1` is the local match | Ran and passed on GitHub: run 48242732517 on `6214a09` (the lead pushed; agents did not). Earlier failing runs were fixed at the cause: growth checks instead of wall-clock limits in three tests, and stable ordinal sorts in `update-third-party.ps1` |
| D23 | Sandbox `.wsb` and full checklist for the owner | PASS (kit) / NOT TESTED (run) | doc | `tools/sandbox/` (`.wsb`, `CHECKLIST.md` §0–11, fixtures, `prepare-kit.ps1`, per-step commands); covers fresh install, duplicate launch, upgrade, downgrade, reinstall, silent, damaged data, uninstall kept/removed, junction safety | The owner runs it |
| G | Amend, don't stack; priorities P0–P5; stages with rollback points and a ledger; no release before the gates pass; keep automated, manual, defects and assumptions apart | PASS (doc) | doc | ledger (9 rows, tags `milestone/rev-*` exist today), this report's sections | Release not declared (section 10) |

The "keep it" items of 00-plan §1 (loopback-only Ollama, permissions in Rust, strict CSP and no
`innerHTML` with untrusted text, isolated preview, LOCAL's byte-exact format, no GPL) still hold:
their tests (`only_loopback_addresses_are_accepted`, `redirects_are_refused`,
`chat code never uses HTML-string APIs`, `no app code writes HTML strings into the page`, the
preview isolation probe, `local_v1::tests`, the third-party check) passed today.

## 5. Unresolved defects

**None found in S7b.** Every test passed; no measurement showed a regression that breaks a
requirement. Items that behave as designed but that the owner may call defects:

1. **Writing many new chats is about 2× slower than in report 04** (store-level import into an
   empty store: 1,000 chats 3.0 s vs 1.7 s; 20,000 chats 72 s vs 37.5 s) because every file is
   now flushed to disk before its rename (F8). Re-import of existing chats is faster than
   before. Trade-off, not a fault. Caveat: the bench times `ChatStore::import_from`, which the
   app no longer calls; the app's smart import (`data/import.rs`) writes each new chat with
   `insert_new`, which uses the same flushed write, so the per-file cost carries over, but **the
   smart import's own time at 1,000–20,000 chats was not measured**. Reproduce:
   `11-performance-remeasure.md`, "Import".
2. **A list right after many files changed re-reads them** (the index's 2-second "racy" rule):
   100 chats written within the last 2 s list in ~30 ms instead of ~1 ms. By design.
3. `chat_create` is declared but the page never calls it, and `diag_export` has no button (both
   known; `ipc.test.js` lists them).

**Report 04 performance targets not met** (measured in 11; the fixes worked, these are the
gaps left, none blocks a requirement of the brief):

4. Paused (hidden) idle is 1.5–2.8 % of one core, not ≤ 0.3 % (R6). The Rust side and
   nvidia-smi stop; WebView2 keeps rendering. A real minimise was not measured.
5. Listing 20,000 chats with **no** saved index (first start after the upgrade) takes 5.1 s,
   not ≤ 500 ms (R2); with the index it is 136 ms cold and 44 ms warm.
6. The page payload at 800 messages is ~2.2 MiB (estimated), just over R5's 2 MiB.
7. Re-importing 20,000 existing chats takes 8.1 s at store level, not ≤ 1 s (R9).
8. The list re-render at 20,000 chats measured 1.9 s in headless Edge, not ≤ 50 ms (R4); the
   figure includes the mock bridge's own sorting and was not separated from it.

Known limits carried from the stages (ledger and HANDOFF), not new: search reads every file;
system prompt and tool definitions stored per record; folder not fsynced; versions cannot be
deleted; the out-of-memory reply card has no "See VRAM / Unload" buttons; radio groups without
arrow keys; the Usage folder walk has no cap or cancel; connection resets are not retried;
the Skills page memory display uses the model setting, not the effective context.

## 6. Open questions for the owner (not defects until ruled on)

1. **D16 and manual Retry.** Automatic retries never repeat a tool call. A *manual* Retry after a
   reply failed mid tool round regenerates the reply, so the model may ask for the same lookups
   again (each is re-checked by the permission engine, and only read tools exist). Is that
   acceptable, or should Retry replay recorded tool results? (HANDOFF S5, "kept on purpose")
2. **Deleting old versions** (S6a): the first feature that deletes part of a chat. Needed before
   a heavily edited chat reaches the 32 MiB cap. Confirm, and whether it goes to the trash.

## 7. Untested assumptions

Each is believed true from code reading or unit tests, but nothing has shown it in the real
setting.

1. The native confirmation dialog (rfd 0.18.0 task dialog) shows Cancel first and as default,
   and Esc, close and Alt+F4 are a "no", as read from rfd's Windows code (S2b).
2. The real Ollama honours `truncate:false` on **streaming** `/api/chat` the same as on
   `stream:false` (D14 tested only `stream:false`), and its 400 wording still parses.
3. `/api/ps` reports `context_length` for a loaded model on the installed Ollama; the default
   context is 4096 when unset.
4. A busy Ollama answers 503 or 429; a cold start is "connection refused" and is retried.
5. The calibrated estimate stays within 30 % of `prompt_eval_count` on normal replies (the
   truncation backstop must not fire falsely).
6. Chat templates accept a summary sent as a user message.
7. The real LOCAL app opens Observatory-written chats, including ones with `branches` or
   `summaries` keys (the LOCAL v1 encoder keeps them; LOCAL itself not run).
8. A smart import of thousands of chats takes about as long as the store-level import measured
   in 11 (same flushed write per file; the classification work on top was not timed at scale).
9. The chat index's racy-file rule holds on FAT and network drives (unit-tested on NTFS only).
10. The installer hooks behave in a real NSIS run as in the harness (Sandbox).
11. The embedded WebView2 bootstrapper installs the runtime on a PC without one.
12. Headless Edge over the preview bundle looks like WebView2 in the real window (every screen
    since Phase 2 was checked only this way).
13. No advisory affects the crates added since discovery (rfd, tauri-plugin-dialog,
    tauri-plugin-fs, tauri-plugin, objc2-uniform-type-identifiers) or any crate since
    2026-12-09 (section 8).
14. ~~The GitHub Actions workflow runs green on `windows-latest`.~~ Verified: run 48242732517
    passed on `6214a09`.

## 8. Security, dependency and licence review status

- **`cargo audit`**: not installed in the test environment (checked: no `cargo-audit` or `cargo-deny`
  binary, no local advisory database). Not run, and this stage is offline. **NOT TESTED.**
- **Advisory status, as of 2026-12-09 (discovery):** report 06 checked RustSec for the locked
  versions at risk (serde_json 1.0.157, url 2.5.9, tokio 1.54.1, cookie 0.18.3: not affected;
  chrono 0.4.45: informational, unmaintained) and the lead settled RUSTSEC-2026-0659 (fixed in
  serde_json ≥ 1.0.156) and the pdf.js CVE-2026-16633 (fixed in 6.2.108; 6.5.438 shipped)
  (00-plan). tauri-plugin-single-instance 2.5.5 had no advisory (01).
- **Since then** the lockfile changed only by six added packages (`git diff e840e44 HEAD --
  Cargo.lock`): tauri-plugin-single-instance (checked), rfd, tauri-plugin-dialog,
  tauri-plugin-fs, tauri-plugin, objc2-uniform-type-identifiers (**no advisory check on
  record**). No locked version of an existing crate changed.
- **Licences:** `scripts/update-third-party.ps1 -Check` passed today: THIRD-PARTY-NOTICES.md and
  THIRD-PARTY-LICENSES.txt match the lockfile. No GPL/LGPL/AGPL; 5 MPL-2.0 crates unmodified,
  texts shipped. pdf.js Apache-2.0 with its LICENSE.
- **Security tests** ran and passed today: `security_tests`, `permissions::tests`,
  `worker_csp::tests`, `applog::tests`, `dev::` path policy, `security.test.js`,
  `markdown.test.js` adversarial corpus, chat self-test isolation, worker CSP and canary probes.
- **For the owner**: run `cargo install cargo-audit` (or `cargo-deny`) once online, then
  `cargo audit` in the repo; read GHSA-hq66-cqwq-w95j for pdf.js once (06).

## 9. Competitor assessment (report 05) status

Report 05 is dated December 2026 and cites official docs and changelogs of that month. **It was
not re-checked online in this stage** (offline rule), so it stands as of its date. Where
Observatory now stands against its feature-gap table after S1–S6:

| Gap in 05 | Then | Now | Evidence |
|---|---|---|---|
| Edit any message, versions ‹ 1/2 › (rated High) | last message only, destructive | **Done**: any question editable, old replies kept as versions, switch control | S6a |
| Export all / backup and restore (High) | per-chat export only | **Done**: verified folder backups, staged restore, 30-day trash, export to a chosen folder | S3 |
| Allow once / always / reject (High) | Allow/Deny per call | **Done**: Deny / once / this chat / always for this folder, saved rules list with reset | S2b |
| Rule model allow/ask/deny with tighten-only policies (High) | allowed folders | **Done** for read (deny > ask > allow, profiles, narrow-only grants); write/exec/web not built | S2b |
| Hardware + inference correlation (High differentiator) | separate places | **Partly**: per-request timeline (measured vs estimated) in What was sent, event log on Monitor; no per-turn GPU/VRAM link yet | S5 |
| Server/runtime log view (Medium) | log folder only | **Partly**: in-app Recent events card (500 events, no content) | S5 |
| Context honesty (not in 05's table; 03 F1) | silent truncation | **Done**: refuses instead of cutting, effective context, estimate, manual summaries | S5 |
| Accessibility (05 A1–A5) | focus 1.4:1, AA failures | **Done** in tests (AA tokens, 2 px ring, forced colours, announcer); screen reader not tried | S6b |
| Settings search (05 T3) | none | **Done** | S6b |
| Side-by-side compare (High) | none | **Not built** (plan 5.6 optional) | — |
| Folders/projects, tags, fork from a message, prompt library, personas, knowledge collections, MCP, in-app model download, global hotkey, usage dashboards | none | **Not built** (roadmap; MCP and web are designs, D18/D20) | — |

Already ahead in 05 and still ahead: "What was sent" (now also per version, with retries,
permissions and a timeline), the VRAM fit check, the loaded-models view (now near the top of
the Monitor), loopback-only privacy.

## 10. The owner's manual checklist

Do these in order. Write PASS / FAIL / NOT TESTED for each; nothing from item 2 on has been done
by any agent.

1. **Prepare the release build: done by the lead** (`9f455ee`: version 0.1.0, full gate passed,
   installer built, `check-installer.ps1` passed, `SHA256SUMS.txt` written,
   `docs/releases/v0.1.0.md`). What is left of this item: run `tools/sandbox/prepare-kit.ps1`.
2. **Windows Sandbox installer checklist** (`tools/sandbox/CHECKLIST.md`, all of §0–11): download
   check, fresh install, duplicate launch and data lock, reinstall, upgrade, downgrade, damaged
   data at start-up, uninstall with data kept and removed, WebView2 present, junction safety,
   silent install/uninstall. Record the build's SHA-256 in its Result table.
3. **Real-window checks** on your PC (installed 0.1.0, your normal account):
   - every page in both themes at 1280 px and at 800×500; the Monitor wide layout from ~1400 px
   - double launch focuses the open window; minimise for 10 s: no `nvidia-smi.exe`; restore: live
   - the native confirmation: raise a chat to Coding; Cancel is the default; Esc and the close
     button refuse; then allow
   - the shortcuts: Ctrl+K, Ctrl+Shift+O, Ctrl+Shift+F, Ctrl+F (chat and Settings), `/` in
     Settings, Ctrl+B (and that it is remembered), Ctrl+Shift+S, ↑ in an empty box, Esc to stop a
     reply; chart keys ←/→/Home/End/Esc
   - Copy message, Copy code, Copy link; drag a file in, paste an image, remove a chip
   - Jump to latest; the Sources line; About › Version shows 0.1.0
   - Back up to a folder you choose, restore it (applies at the next start), trash and restore
     a chat, Empty trash with the typed words
   - Close the window while a reply streams: the partial text is kept as stopped
   - Scroll a long chat and a long chat list: smooth, no jumps
4. **Screen reader and high contrast**: NVDA or Narrator hears a reply start and finish once,
   "Showing version 2 of 3." once, retries and the overflow message; a Windows contrast theme
   shows focus and selected states; the reduced-motion setting stops animations; 200 % display
   scaling.
5. **Live Ollama check** (HANDOFF "S5 live check", one bounded session, synthetic text): an
   oversized streaming chat gets a 400, not a silent cut, and the message reads right;
   `/api/ps` shows `context_length`; what a busy Ollama returns and that a cold start is
   retried; the estimate is within 30 % of `prompt_eval_count` on a few models; a summary is
   accepted as a user message; the default context of your Ollama version. Then the first real
   conversation.
6. **Security housekeeping**: `cargo audit` once online; read GHSA-hq66-cqwq-w95j.
7. **Last: the real LOCAL import.** Only after 1–5 pass. Make a backup first (the import also
   makes one), run "Check first", read the report, then Import. Keep LOCAL's folder untouched
   (the import only reads it).

## 11. Release-readiness statement

**Observatory 0.1.0 is ready for owner verification. It is not release-ready.**

The automated gates have genuinely passed: the full local gate on the release commit `9f455ee`,
the installer checks, and GitHub Actions (run 48242732517). The 0.1.0 installer, its checksum and
its release notes exist (B8, D7). The release gates that are the owner's have not been run: the
Windows Sandbox checklist, the real-window checks, the screen-reader and high-contrast checks and
the live Ollama check are all NOT TESTED. Per the owner's rule, *"Do not declare Observatory
release-ready until the required verification gates have genuinely passed"*, the release can be
declared only after checklist items 2–5 in section 10 pass (item 1, the release build, is done).

## Gate evidence

`powershell -File scripts/check.ps1` on the merged code (`0c911d6`: this branch's S7b test
files plus S7a), run in this stage. Every step printed `ok`, and the run ended with **"All
checks passed."**

| Step | Result |
|---|---|
| toolchain, `cargo fmt --check` | ok |
| `cargo clippy -D warnings` | ok |
| `cargo test` | **574 passed, 0 failed, 5 ignored** (395 app, 93 chats, 42 ollama, 30 core in 5 files, the rest small suites) |
| `node --test` | **270 passed, 0 failed** (265 + 5 added in S7b) |
| release build | ok |
| plain self-test | ok, page reported after 2.7 s |
| chat self-test | ok, page after 12.1 s (chat 374 ms, context 2,081 ms, history 924 ms, monitor 2,030 ms, settings 51 ms, side chat and preview 5,636 ms); `chat_verification.ok = true` |
| third-party files | up to date; 247 crates, 38 distinct licence texts |
| installer data-safety test | 40 passed, 0 failed, 2 skipped (symbolic links need admin or Developer Mode) |

The same gate also passed before the merge (597 Rust / 5 ignored, 270 UI, both self-tests,
third-party, installer 40/0/2). Documentation edits made after this run do not affect it.
