# Handoff — Observatory Rust app

With no saved model, Chat and Side Chat use the first installed local model in the Ollama list shown by Observatory that can chat (embedding-only models are passed over). The fallback is not saved. With no installed model, the existing install prompt applies.

Last updated 2026-12-24 (quick ask, the tray, project memory and Workflows part 1 merged; nothing from 2026-12-24 seen in the real window yet; 0.6.0 published 2026-12-17). Active branch `main` on the public repo, which started fresh on 2026-12-11. The earlier
history, tags and branches (`phase0-tauri-spike`, `master` and others below) are in the private
`Zeadows/Observatory-archive`. Read `docs/audits/2026-12-08-engineering-audit.md` for the finding
IDs (F1…F22) used below.

**Parked on 2026-12-24.** I'm not testing Observatory right now, so nothing new starts here: no new
stage, no fixes and no reviews until I pick it up again. When I do, the first thing is the hand check
in `docs/HAND-CHECK-2026-12-24.md`; the Windows account sandbox stays on hold behind it.

**Next step (2026-12-24): the hand check.** Eight stages were merged today and none has been seen in the
real window. The list, shortest first, is `docs/HAND-CHECK-2026-12-24.md`. No new stage starts until
that is done; fixes for what it finds are fine.

**On hold: the Windows account sandbox.** Opt-in "stronger protection" that runs commands under a
separate local Windows account (one administrator prompt; default stays approvals only). Decided
2026-12-24, plan unchanged, delayed until after the hand check. Branch `t3/sandbox-windows-account`
(local only, identical to main `83c8a04`, nothing built yet); its working copy is
`t3-eaffd12a-6f7f9d90d0f1f7c0` under the T3 worktrees folder and stays as it is. Findings from the two
rejected prototypes: `docs/architecture/2026-12-24-windows-command-sandbox.md` (code on the unmerged
branch `t3/sandbox-windows-writes`). Nothing that needs administrator rights is to run on my PC during
the build; those tests run on the CI's Windows machines.

**Docs map:** how it fits together `docs/ARCHITECTURE.md`; adding a Tauri command
`docs/ADDING-A-COMMAND.md`; releases `docs/RELEASING.md`; the command shapes
`docs/architecture/2026-12-09-phase2c-chat-contract.md`; designs not yet built: web search
`docs/architecture/2026-12-09-d18-search-design.md`, MCP
`docs/architecture/2026-12-09-d20-mcp-design.md`; the review programme
`docs/review/2026-12-09/` (plan, decisions, ledger); the harness plan `docs/architecture/2026-12-10-harness-plan.md`; effort and permission modes `docs/architecture/2026-12-10-effort-and-permissions.md`; command safety lists `docs/architecture/2026-12-10-command-safety-lists.md`; roadmap and where features live `docs/architecture/2026-12-10-roadmap-and-placement.md`; deferred items `docs/BACKLOG.md`; what changed `CHANGELOG.md`.

## Current state (2026-12-24)

- **S17 Workflows part 1 is merged to main (2026-12-24, two reviews and a re-check of the safety fixes, CI green on Windows and Linux; built on `t3/workflows-graph`).**
  Labs › Workflows: a node graph with its own engine. Design and reasons:
  `docs/architecture/2026-12-24-workflows.md`; commands, events and files: the contract doc,
  "Stage S17". Rust: `app/src-tauri/src/workflows/`. Page: `app/ui/js/pages/workflows.js`,
  `app/ui/js/workflows/`, `css/workflows.css`. Canvas: litegraph 0.17.2 (MIT), vendored
  unchanged in `app/ui/vendor/litegraph/`; no later version may be taken, they are GPL.
  - Both reviews (the editor, and safety) are done and their findings are fixed. The safety fixes have not
    been reviewed again.
    `app/ui/tests/workflows-editor.test.js` runs the real editor on the vendored library with a stub page
    (`wf-stage.js`): add a case there for anything about undo, groups, pasting or pressing.
  - A new box is an entry in `catalogue.rs`, a function in `boxes/` and, only if it draws something
    of its own, a few lines in `wffield.js`. After that, run the test
    `the_pages_copy_of_the_catalogue_is_right` with `WRITE_FIXTURES=1`, and add a case to `workflow-sockets.json`.
  - The library declares its hooks as class fields, which hide methods of a subclass: assign them in
    `WfCanvas`'s constructor. It also stops `pointerup` before the canvas element hears it.
  - Not verified: the real window (WebView2 and WebKitGTK), the system file dialogs, a real model, a
    trackpad, a screen reader, a screen with scaling, Game mode with a real game, and Linux. The page was
    only driven in a headless browser with mock data (`app/preview`, flags `wf…` in `mock.js`), where
    400 boxes drew in about 6 ms a frame.
  - Knowledge collections and both kinds of connection are the shared ones: `KnowledgeService::retrieve`
    and `remote_ollama::Destination`. A box never offers tools, plug-in tools included.
  - Left out on purpose: the coding agent as a box, PDFs in File and Folder, pinch on a touch screen.
    Part 2 is images (stable-diffusion.cpp) and the MIT templates.

- **S18a quick ask and the tray are merged to main (2026-12-24, reviewed once, CI green on Windows and Linux; built on branch `t3/quick-ask-tray`, main with the MCP
  plug-ins merged in).** Design, Linux findings and the manual checklist:
  `docs/architecture/2026-12-24-quick-ask-and-tray.md`; commands: the contract doc, "Stage S18a".
  - Rust: `quick_ask/` (`shortcut` rules, `mod` keeps the setting and the registration in step,
    `system` the plugin, `window` the box), `tray/` (`mod` decisions, `bridge` the icon),
    `chat/service/quick.rs` (the daily chat), `switch::Plan::QuickAsk` (starts fresh). Page:
    `quick.html`, `quickmain.js`, `quickask.js`, `quicktray.js`, `settings/quickaskcard.js`,
    `settings/traycard.js`. Tests: `quick_ask/tests.rs`, `tray/tests.rs`,
    `chat/service/quick_tests.rs`, `app/ui/tests/quickask.test.js`.
  - Unverified: everything that needs a desktop. No real shortcut was registered, no tray icon or box
    was shown, and focus, "always on top" and a full-screen game were not tried. The Linux code was
    only type-checked. The box, cards and dialog were seen in a headless browser with the mock bridge.
  - Don't add `tray-icon` to the app's own `tauri` dependency: the AppImage would then carry
    GPL-3.0-only libraries (`crates/observatory-tray-icon/Cargo.toml`). The first Linux build should
    confirm that the AppImage holds no `libayatana-*`.
  - Left for later: background jobs (`tray::entries`), "Look at this", starting with Windows, the
    Wayland shortcut portal.
- **Stage 7 is merged (2026-12-24, after two reviews):** a connection to a
  server that speaks the OpenAI chat API (Settings › Model › Your own server). Design, sources and
  the full list of what works and doesn't:
  `docs/architecture/2026-12-24-compatible-server-connection.md`.
  - Code: `crates/observatory-ollama/src/compat.rs` (the second `InferenceProvider`),
    `remote_ollama.rs` (both connections, `Kind`), `chat/service/turn.rs`, `compact.rs` and
    `side_chat/service.rs` (all streams go through the provider), `settings/servercard.js` and
    `serverfmt.js`. Tests: `compat_tests.rs`, `chat/service/server_tests.rs`,
    `remote_ollama.rs`, `app/ui/tests/compatibleserver.test.js`.
  - main (knowledge collections, branches and replay) is merged in. The existing tests for another
    computer now run for both kinds of connection (`test_support.rs`: `both_kinds`,
    `connect_elsewhere`), so a new consent test should use them too.
  - Unverified: it has only met fake servers. No real `llama-server` (or KoboldCpp, TabbyAPI) was
    run (the latter two are expected to work, from reading their source), no second computer was used, and nothing was looked at in the real window (the new
    card, the picker's labels, narrow widths, large text). Check a real `llama-server` first:
    tool calls, the thinking switch, the cached-token row and a request that is too long. Then
    KoboldCpp: a long reply with tools (it sends nothing until it is done) and its context length.
  - Not built: API keys, more than one saved server, and the later options in the design note.
- **H7 project memory is merged to main** (2026-12-24, reviewed once with a security focus, CI green on Windows and Linux; built on `t3/project-memory`). A quick ask never gets notes.
  An independent review found 14 things: 11 are fixed, 2 are known limits in the design note, and
  1 (missing tests) is filled in. The fixes have not been reviewed again.
  Design: `docs/architecture/2026-12-24-project-memory.md`; commands and record fields: the contract
  doc, "Stage H7". Rust: `app/src-tauri/src/memory/` (`store`, `select`, `text`, `settings`,
  `service`, `bridge`), `chat/service/memory.rs` (notes in a reply, the `remember` tool), the
  verdict in `permissions/engine.rs`. Page: `settings/memorytab.js`, `settings/noteform.js`,
  `chat/memorycard.js`, `chat/memoryused.js`, `chat/memoryfmt.js`. Tests: `memory/tests.rs`,
  `chat/service/memory_tests.rs`, `permissions/memory_tests.rs`, one in `permissions/plugin_tests.rs`
  (needs the fake plug-in server built), `app/ui/tests/memory.test.js`.
  - Not verified: the real window (the Library page, the draft form, the card, narrow widths, large
    text, a screen reader), the system file dialogs, a real embedding or chat model, Linux. Whether
    small models propose useful notes, and whether 600 tokens is the right budget, is unmeasured.
  - Worth knowing: a proposal always asks, so nothing in the engine may answer `memoryProposal`
    before the card; a new kind of thing the model can read must be added to `read_by_steps` or
    `read_with_question`, or the card will not name it.
  - Not built on purpose: `OBSERVATORY.md`, automatic summaries, notes for a model on another computer.
- **S16 knowledge collections are merged** (2026-12-24), after an independent review.
  Design: `docs/architecture/2026-12-24-knowledge-collections.md`; commands and record fields: the
  contract doc, "Stage S16". Rust: `app/src-tauri/src/knowledge/` (`store`, `passages`, `index`,
  `search`, `service`, `limits`, `bridge`), `chat/service/knowledge.rs`, and `retrieval.rs`, which
  holds the embedding and ranking code the workspace context (H5) now shares. Page:
  `settings/knowledgetab.js`, `chat/knowledgechip.js`, `chat/knowledgeused.js`,
  `chat/knowledgefmt.js`.
  - Not verified: the real window, the system file dialog, a real embedding model or chat model,
    pdf.js on real PDFs in a job, Linux, and a big folder's speed. The similarity floor (0.45) is
    H5's and has not been tuned on real documents. I looked at the page and the chip only in a
    headless browser with the mock bridge.
  - The independent review found 13 problems and all are fixed on the branch, each with a test. The
    parts worth knowing: `Source.left_out` remembers every file that was looked into and is not a
    document (`skipped` holds only what the rules left out); the file limit counts documents, one
    at a time, in `Job::run_all`; rows under an unreadable folder stay (`Listed::unknown`); stored
    paths pass `policy::check_path_text` before the disk is asked; a backup copies one collection
    under one lock (`StoreLocks::hold_collections`), so a question waits while a big one is copied.
  - Left for later: sending passages to another computer after asking, a folder watcher, citations
    in the reply, Office files and OCR.

- **Roadmap order changed 2026-12-24:** `docs/architecture/2026-12-24-roadmap-research.md`
  (research on similar apps, engines and sandboxing; Workflows now built in the app). First
  build under it: sandbox step 1 for Windows, on branch `t3/sandbox-windows-writes`.
- **Windows command sandbox: not shipped (2026-12-24).** Two no-admin mechanisms were built and
  measured, and neither is good enough: a write-restricted token leaves deletes open and breaks
  Node and Python; AppContainer contains commands well but Node hangs, pytest and Git Bash
  fail. Findings and the comparison table: `docs/architecture/2026-12-24-windows-command-sandbox.md`.
  The prototypes stay on branch `t3/sandbox-windows-writes` (unmerged). Open decision for me: a
  separate Windows account for commands (one admin prompt at setup) or Microsoft's MXC.

- **Linux command sandbox and the sandbox report: merged, its limits proved on Linux 6.8
  (2026-12-24, after two security reviews and a re-check).** Landlock and seccomp around
  every command on Linux, `command.sandbox` in every started command's record on both systems, and
  a line for it in the command's details, "What was sent" and Replay. Design, limits, the test list
  and "What is proved": `docs/architecture/2026-12-24-linux-command-sandbox.md`.
  - Linux CI runs 51475743137 and 51480494978: every escape test passed at Landlock levels 1, 2, 3
    and 4, with local connections allowed and blocked, and read-only Git could change nothing. .NET 8
    to 11 build one project; several need `-m:1`.
  - **Next:** the Linux run of what came after: numbered cache folders, deleting deep trees, and
    names without paths in the record. Read its "Sandbox tests" step.
  - Not seen in the real window: the new line in the command details, "Block local connections" and
    the cache row in Settings › Usage.
  - Not built: a setting for folders commands may change besides the workspace (adding the folder to
    the workspace is the workaround), and hiding private files from commands.
- **S15 chat branching and replay (2026-12-24, merged after an independent review,
  not seen in the real window).** Design `docs/architecture/2026-12-24-branching-and-replay.md`, commands in the
  chat contract's S15 section. Rust: `chat/service/branching.rs`, `edits::undo_beside`,
  `PermissionEngine::leave_branch`, `branches.rs` in `observatory-chats`. Page: `chat/branchpanel.js`,
  `branchfmt.js`, `replayfmt.js`. Tests: `permissions/branch_tests.rs`, `branches_tests.rs`,
  `app/ui/tests/branches.test.js`, and the chat self-test's branch step.
  - Its safety review (2026-12-24) found nine things, all fixed on the branch: a panic on Try again
    or Edit inside a summarised part with a remote model (`switch::unchosen_summary`), a Chat Only
    version keeping the other version's workspace access, "Allow for this chat" stored before its
    card was known to be waiting, and smaller ones. The fixes have not been reviewed.
  - **Not checked:** the real window, a real model, a screen reader, Linux.

- **MCP plug-ins (D20), first version: merged, unverified in the real window** (2026-12-24;
  the findings of two security reviews and of the
  re-check are fixed, the last fixes are not reviewed again). Rust in `app/src-tauri/src/mcp/`
  (`config` stored entries, `seal` the key that proves a confirmation, `launch` file checks and start, `client` JSON-RPC over stdio,
  `manager` lifecycle, `offer` tools per reply, `service`/`bridge` commands, `presets`), the
  reply side in `chat/service/plugins.rs`, the decisions in `permissions/engine.rs`
  (`plugin_verdict`, `after_outside`). Page: `settings/pluginstab.js`, `chat/pluginpicker.js`,
  `chat/pluginfmt.js`. Contract: "Stage D20" in the phase 2c contract. Tests run against
  `app/src-tauri/examples/fake-mcp-server.rs`; a plain `cargo test` builds it, a run with a test
  name needs `cargo build -p observatory-app --example fake-mcp-server` first. **Not done:** seen
  in the real window, the native confirmation with a real program, any real plug-in (OpenZIM MCP
  with its emptied environment included), Linux, and a self-test step.

- **0.6.0 is published** (2026-12-17, `Zeadows/Observatory-releases`, Windows installer and
  `.deb`, notes `docs/releases/v0.6.0.md`). It holds every fix from the final review
  (`docs/review/ASTRA_FINAL_REVIEW_2026-12-17.md`, F1–F12), each reviewed by Opus before
  merging, and the items below.
  - Merged: F4, F5 (restore writes the safety state before its commit point; launches re-check
    the remote change count under `mode::launch_lock`) and F3, F7, F10, F12 plus summary
    provenance (removing a folder gives the connection a new scope id and each remote request
    checks every folder/capability pair the reply started with: `Setup::remote_grants`,
    `remote_request_allowed`; `switch::plan_visible` refuses a plan covered by a summary; a
    history choice records the summaries it covered; `chat_history_choice` with `undo` puts the
    replaced choice back when the attempt sends nothing; `permpicker.restore` never widens and
    always puts the profile back).
  - Merged: F6, F8, F9, F11 and §6 (pruning removes only proved Undo records, only the files
    each names, and never a folder holding files its record doesn't name; a linked store with
    anything unproved refuses with "Undo records are full"; cleanup consent is tied to each
    record's bytes and file list and to a vector file's size and time; `scripts/check.ps1` sets
    `OBSERVATORY_REQUIRE_JUNCTION_TESTS=1` when it can make a junction; each request round in
    "What was sent" uses its own Delivery state and a summary-only record keeps the furthest;
    Usage speed pairs each request's output with its own writing time). The reply timer still
    starts after model choice and saving the question, so Usage calls it "Reply time, tools
    included"; strict link runs on Linux and in CI are still unverified.
  - Merged: F1, F2 (Verified needs reported passes in the runner's own format; a known
    failure stays open through filtered reruns, unnamed skips for any runner, refused runs and
    removed folders; a failed Jest/Vitest test file is a failure even with exit code 0).
  - Merged: a per-chat "Ask next time" line above
    the message box (`chat/historynote.js`, `#chat-history-note`) shows the history choice saved
    for the connection in use now and deletes it for that chat and connection only.
    `chat_history_choice` got two values: `saved` (reads it, changes nothing) and `forget`
    (deletes the entry and its undo backup; refused if the connection changed). Tested in
    `switch_tests.rs` and `app/ui/tests/historynote.test.js`; not seen in the real window. A reply already running keeps the
    choice it started with.
- Done for the release: VISION is local and open source only (no cloud providers); review
  screenshots (`docs/review/**/*-shots/`) are ignored and stay on this PC; the calibration note
  was checked (no hardware or personal paths); a failed Linux signing puts the earlier
  signature back (`scripts/publish-release.ps1`, tested in `scripts/test-publish-release.ps1`).
- Still to do: tag `v0.6.0` on the release commit (I push tags), then check
  the recipient labels, the "Ask next time" line, the re-approval card, the mixed test warning, the multi-folder Undo
  dialog and the history dialog's summary wording in the real window at narrow width and large
  type.
- Small follow-ups from the reviews (not blocking): Side Chat can leave out more than it needs
  when a summary question is open; a remote run whose end fails to save blocks local launches
  until restart; the undo of a history choice is not cleared by a successful send in Rust
  (only the page stops it).
- **Never checked:** the real window for any of the 2026-12-17 work, a real second computer,
  and the link and junction tests on Linux.
- **Known gaps kept on purpose:** cleanup deletes after a re-check, not relative to an open
  folder handle, so a swap in the gap between the two is still possible (limited to the store's
  own file names, never recursive).
- **Afterwards (row 8):** measure idle load, long histories and task success per unit of time
  and tokens before expanding the harness.

## Harness check tooling

Stage 5d's tooling is merged (from `bench-v2`). The runner records native prompt cache counts
and time to first streamed output, writes a manifest, and reports pass^k and
per-repetition Wilson intervals. The interleaved effort comparison matches tasks
and model digests and reports a paired interval and exact McNemar test. The seeded
Polyglot sample verifies dependency-free exercises before inference.

Use the [bench commands](../bench/README.md#stage-5d-harness-check) and the
[report template](bench/harness-check-template.md) for the GPU run. The tooling
work used fixtures and fakes.

**Calibration done 2026-12-12** (Medium, one repetition, 82 minutes): tool 19/20, project
10/10, agent 3/8, coding 11/30. Details and the proposed main run (coding and agent, Medium and
High interleaved, about 3 hours) are in `docs/bench/2026-12-12-calibration.md`. Baseline before 5e done the same day
(`docs/bench/2026-12-12-baseline.md`): agent 5/8, coding 10/30 with approvals under the `owner` policy; High vs Medium
on agent +25 points (not significant); the outside connection is MSVC's `vctip.exe` telemetry.
The calibration's Independent review section corrects the initial step-ceiling and
success-claim counts. Polish D merged 2026-12-12, and its 5e findings are in the ledger.

**5e batch 1** updates the starter guidance and makes Coding report test evidence from
after the last edit. Tool definitions stay stable when budgets close, and the next request
keeps up to 1,500 characters of the model's visible text alongside its calls. The bench
saves its four named Ollama environment settings, the host stop reason, the complete last
captured reply and protected-test edits. The scoring rules are unchanged. Rerun on 2026-12-12 with two repetitions
(`docs/bench/2026-12-12-after-5e-batch1.md`): agent 7/8 in both (baseline 5/8), coding 12 and 11 of 30
(baseline 10), no run marked verified while failing, cache reuse 86%. 27 of 40 failures ran out of steps.
**5e batch 2 merged 2026-12-12** (diagnosis in private notes: whole-file churn, 42 refusals from a repeated program
name, 21 of 27 failures untested after the last edit, six cut-offs from a full context): command preflight, a
three-step test reserve, a rewrite note and payload retirement near capacity with a `contextFull` stop.
Measured the same day (`docs/bench/2026-12-12-after-5e-batch2.md`): no context cut-offs (6 before), but no pass
gain (34 of 76 attempts against 37, within noise); running out of steps is still the main failure.
**Next:** measure the step budget as a variable, correct `repo/` prefixes in lookups, and run a stronger model.

**Tuning proposal (2026-12-13):** `docs/architecture/2026-12-13-local-ai-tuning.md` ranks the next changes. Top items: always send a working context size in Developer mode (Ollama's default is 4096 on cards under 24 GB), sampling settings per mode, and finding the lever behind High's gain. Benching is paused; the Qwen4 run was stopped at 28 of 76 on purpose.

**Done 2026-12-13:** merged the lookup path fix, the everyday suite (now 13 tasks), bench tooling (first-run arm, shared-task comparison, full option telemetry, fairer grading) and layer-aware Fit with load verification. Ledger rows added. Next GPU step: the first everyday run, `--first-run` vs the tuned 9B, then the one-variable screen in the proposal's "Order of work".

**Docs truth and bench CI (2026-12-17, branch `t3/docs-truth-bench-ci`, since merged).** Steps 6
and 10a of `docs/review/ASTRA_FULL_REVIEW_2026-12-17.md` (M5). README now has one table of what
each profile can read, change and run on this PC and on another computer, the permission modes,
resets, the limits of Undo, every outside connection, and where each kind of data is kept and how
to remove it; ARCHITECTURE links to it. ARCHITECTURE, ROADMAP and VISION were checked against the
code (Coding writes and runs commands; Ollama on another computer, model search and the update
check reach beyond this PC; phases 3–4 are built; decisions already made are recorded). Five
in-app strings that still called Coding read-only or promised "everything stays on this PC" were
corrected. Four superseded design records carry a "Historical" line. CI's Windows job runs the
bench unit tests (`python -I -m unittest discover -s bench -t bench -p "test_*.py"`, 35 tests,
no models); `scripts/check.ps1` now runs them too. Released notes in `docs/releases/` were left
as they were: each describes its own version.

**Test evidence (2026-12-17, branch `t3/prevent-false-verification`, since merged).** H3 points
1–5 and fix-list row 4 of `docs/review/ASTRA_REREVIEW_2026-12-17.md`. `chat/service/evidence.rs`:
exit 0 needs a recognised count (`tests_ran`; otherwise `Unconfirmed`, NotVerified with its own
line); failures are open across all folders (named "… in <folder>" outside the changed
projects; saved evidence carries `allFolders: true`); clearing needs a complete, unskipped,
uncut pass whose coverage includes the failure (named files must be rerun); `node run-tests.mjs`
is its own suite (`Suite::NodeScript`); `verdict` takes every requested command
(`agent::requested_tests`) and needs a complete pass of each in a changed project (any folder
with none). Package scripts are read-only only when their package.json body is a single
read-only command. The host still schedules only the first requested command; `turn.rs`
change is two lines. JS: `verifyfmt.js` `finalStatus` gives the one label `view.js` shows, and
older evidence (no `allFolders`) matches by runner and folder.
Follow-up after review (same branch): `Coverage::names_more_files` needs the failed run to name
files itself (`names_files`); `Run` keeps `cut`, `filtered` and `ignored` (summary count, None
when unknown) apart, and `skips_allowed` decides when a pass with ignored tests clears a failure
(count no higher than the failure's or an earlier same-check run's, a cargo build error, or test
names from `Summary::name`). `satisfied` accepts the requested check or a wider one in any
folder after the last change (in the request's `cwd` when it has one); a pass with skips meets
it only partly. npm `pre`/`post` hooks are read with the script. `count_line` reads only whole
summary lines, after `strip_ansi`. JS: `folderKey` and `wholeWorkspace` in `verifyfmt.js` (no
Cargo.toml check there, unlike Rust).
Ignored by design (same branch): `Evidence::complete` accepts a full, uncut, unfiltered pass
whose skips the summary counted (`ignored: Some(n)`: cargo `#[ignore]`, pytest skipped and
xfailed, node skip/todo, jest/vitest skipped/todo, mocha pending, Go `--- SKIP`); it verifies
unless `more_skipped` finds an earlier passing full run of the same check (any revision, failed
runs are no baseline) with fewer, which gives Partial "N more tests were skipped than before".
`Verdict::ignored` is saved as `testEvidence.ignored` (Verified only); `finalStatus` shows
"Verified (N ignored)". A requested check is met the same way. Clearing a failure is unchanged
apart from one rule: `Run::binaries` (cargo `running N tests` … `test result` per binary, with its
`Running` line when printed; unknown when cut or a binary printed no result) lets a pass clear a
cargo failure when every binary the failure ran ran again in the same order (same `Running` line
when both print one) with the same test count and no more ignored (`same_binaries_ignoring_no_more`),
so a quiet `cargo test -q` fix-and-rerun cleared the failure (Partial since F1–F2 below). Cargo test names carry their `Running` line,
so a same-named test in another crate no longer counts as the failing one.
False-Verified fixes (same branch): `same_check` compares `Coverage::same_tests`, which ignores
cosmetic/environment options (`check_words`: cargo `-q`/`-v`/`--offline`/`--locked`/`--frozen`/
`--color`/`--no-fail-fast`/`--nocapture`, pytest `-q`/`-v`/`-s`/`-r…`/`--tb`, node and package
reporters, Go `-v`; `--all` reads as `--workspace`). `root_verdict` verifies only when no full
pass since the last change skipped more than its baseline; `satisfied` judges the latest pass of
each check. `skips_allowed` takes as baseline only passing, uncut, unfiltered runs of the same
check in the failure's revision before it. Cargo `no_results` needs no `running N tests` line
(`Summary::started`); Go `no_results` means only `[build failed]`/`[setup failed]` packages.
unittest `expected failures` and `unexpected successes` count as ignored. Go: `go test -v ./...`
is full (`agent::test_form`); `Summary::go` reads `=== RUN` and `--- PASS/FAIL/SKIP`, naming each
test with its package from the `ok`/`FAIL` line after it. Plain output sets `Run::skips_hidden`;
a failure cleared only by such passes (`cleared_unseen`) caps Verified at Partial with the
`go test -v` note. A requested check with no `cwd` must pass in a changed project; turn.rs gives
it the chat's single workspace folder when nothing changed, else any folder counts.

**Final review F1–F2 (2026-12-17, branch `t3/fix-test-evidence-f1-f2`, not merged yet).**
Fix-list row 4 of `docs/review/ASTRA_FINAL_REVIEW_2026-12-17.md`; this supersedes the notes just
above where they differ. `Summary::of(command, suite)` reads each runner's own format only
(cargo `test result` lines needing `passed`, `failed` and `ignored`; node `pass` and `fail`, not
`tests`; unittest `Ran N` plus its closing `OK`/`FAILED (…)`; Go package lines, `--- PASS` counts
under `-v`; `count_line` for pytest and package/bun/node scripts). `record` passes a run only on a
positive pass count with no failure count; a failure count with exit 0 is Failed; cut output
passes only on passes it shows, else Unconfirmed ("cut short" note); all-skipped is NoTests
("skipped every test"). `Run::clears` returns `Clearance` (No, Yes, Unsure(`Doubt`)): a failing
name the rerun lists as ignored always blocks; a filtered rerun clears only a failure filtered the
same way, a build error, or one whose failing tests it names as passed; count bounds need the
ignored names to match when both runs list them all; cargo clearance by counts without names, or
binaries matched only by position, is `Doubt::CargoNames` (Partial). `same_binaries` matches by
`Running` line when every binary has one. `output_lines` puts cargo's stderr `Running`/`Doc-tests`
lines back before their stdout binaries when the counts match, else drops them. Plain `go test`
never verifies on its own (`Doubt::GoSkips`). `covers_member` reads `[workspace] members/exclude`
(`workspace_table`, comments and multi-line arrays; dotted keys, inline tables and other glob
syntax are unproven). `Evidence::new` claims step ids only for recorded runs, keeps a removed
folder's raw path, and bumps the revision for npm `pretest`/`posttest` hooks that may change files
(`test_hooks_may_change`). `satisfied` takes the latest run of each check in order before keeping
passes. JS: `settledTests` leaves unlaunched steps visible even when an older host listed them,
and a judged later run of the same check replaces an earlier refused one.

**Usage truth and data inventory (2026-12-17, branch `t3/usage-truth-data-inventory`, since merged).**
Steps 7–8 of `docs/review/ASTRA_FULL_REVIEW_2026-12-17.md` (M1–M3):
- M1: each saved reply gets `usage` (`chat/service/round_usage.rs`): requests, prompt/output
  tokens and times summed over every round. `stats` keep the last successful request (LOCAL's
  shape, the reply's speed line). `data/usage.rs` counts `usage` when present, else `stats`
  (marked `legacy`), includes hidden versions under `branches`, and classifies stopped/failed
  before counting tokens. turn.rs change is three lines.
- M2: Usage reads chats with `observatory_chats::read_chat_file` (the store's 32 MiB cap and
  decoding). Skipped files are counted (`too_large_files`, `unreadable_files`); a folder that
  can't be listed returns `complete: false` with `problem`; the page shows an "Incomplete" note.
- M3: `data/recovery.rs` lists checkpoints (by first step's folder) and vector files (matched
  by hashing known folders: the workspace list plus checkpoint folders) and deletes per folder
  after a native confirmation (`Confirmer`, the permission engine's dialog). Tasks with a write
  in progress are kept. Commands `recovery_get`, `recovery_clean_checkpoints`,
  `recovery_clean_vectors`; UI `settings/recovery.js`. Usage's disk card lists both folders.
- Review follow-ups: Undo cleanup is refused while a running turn's `setup.folders` include
  the folder (`ChatService::running_turns`, `RunningTurns::in_folder`; `""` = any turn with
  folders), checked before and after the dialog, and deletes only the task ids the dialog
  counted. `RoundUsage::add_round` counts a round only when `sent_attempts` is non-empty.
  Damaged chat files now make Usage incomplete. Kept compaction summaries (`summaries[].compaction`
  promptTokens/outputTokens) count as one request each under their model (`ModelUsage.summaries`);
  failed, removed or hand-written summaries aren't counted.
- Not done: a vector file of a folder that is in neither list shows as "a folder no longer in
  your workspace list" (the file doesn't store its folder). No visible run of the app.

**Cleanup safety and delivery truth (2026-12-17, branch `t3/cleanup-usage-delivery-state`, since merged).**
Fix-list rows 5–6 of `docs/review/ASTRA_REREVIEW_2026-12-17.md` (H10, M6, §3 Usage/delivery, §4):
- H10: `dev/checkpoints.rs::check_store_dir` requires each store to be an ordinary folder
  (no link, junction or reparse point) whose canonical path is directly in the canonical data
  folder. Listing, pruning and removal refuse otherwise; startup warns (`check_folders`).
  Entries that are links are skipped and reported; task records are read with a 4 MiB cap
  (`MAX_RECORD_BYTES`); a task folder is removed file by file (only `task.json`, `task.json.tmp`,
  `<n>.before`, `<n>.after`, never through a link), then `remove_dir` (never `remove_dir_all`).
  Vectors use the same check (`Cache::scan_vector_files`, `remove_vector_file` → `Option`).
- M6: `TaskSummary.roots` lists every root a task touched; inventory shows it under each root
  (`shared`), totals count it once. `Recovery::clean_checkpoints` names every other root in the
  dialog, checks running turns in all of them, and `CheckpointStore::remove_tasks` deletes a
  task only if its roots and writing state still match what the dialog showed (`changed`).
- §4: running turns record only writable folders (`ChatService::writable_folders`, one line in
  turn.rs). A record still marked writing whose chat isn't running (`RunningTurns::chat_running`)
  is "interrupted": shown as such and removable after a dialog that says what that means.
- Unreadable stores come back as `unreadable: true` with null sizes and a `problem`; the page
  says "Couldn't read" instead of "nothing saved". A removed empty vector file says deleted.
- Delivery: `observatory_ollama::Delivery` (`notSent`/`unconfirmed`/`answered`) from
  `TurnOutcome.answered_attempts` (a status line was read) is the one record. RequestRecord
  saves `delivery` (plus `requestAttempted` for old readers) and each round's `delivery` and
  `answeredAttempts`; `chat/sentfmt.js` never says "Sent" for a refused or unanswered request.
  `RoundUsage` counts answered attempts as requests and measures input/output/time separately
  (`streamed`, `inputMeasured`, `outputMeasured`, `timeMeasured`, `elapsedMs`); Usage reports
  `*_unmeasured`, `unmeasured_replies` and `elapsed_ms`, and the page marks totals incomplete.
  The chat count is counted directly (no underflow); error text no longer names Windows.
- Small compile-only touch in `side_chat/service.rs` (two new `TurnOutcome` fields).
- Not done: identity of a same-name task folder replaced during the dialog is not compared
  (roots/writing are); no Linux run of the link tests (junction helper makes a symlink there).
- Follow-up fixes (same branch, reviewer findings):
  - Delivery: a connection refused / nothing listening (`ErrorKind::NotRunning`) or a policy
    refusal (`RequestRefused`) no longer sets `TurnOutcome.attempted`, so it is `notSent`
    (`open_stream` in `crates/observatory-ollama/src/chat.rs`). Usage treats `delivery:
    "notSent"` and older `requestAttempted: false` as not sent; `unconfirmed` replies with no
    counts go to the new `unanswered_replies` (plain "got no answer" note, not "Incomplete");
    only records with neither field stay `unmeasured_replies`.
  - Linked Undo store (owner decision): `inspect_store_dir` returns `Missing` / `Ordinary(real)`
    / `Linked(real, why)`. Saving and pruning (`read_summaries(true)`) work through a linked
    store; Settings listing and cleanup (`summaries()`, `remove_tasks`) still refuse it with a
    message that says Undo keeps working. Startup warning unchanged. Vectors still refuse a
    linked folder everywhere (`check_store_dir`).
  - Deletes re-check right before each removal: `CheckpointStore::still_anchored` (the store at
    the same real path and still ordinary or still the same link; the task folder an ordinary
    folder whose canonical parent is that store) before every file and the final `remove_dir`;
    `remove_vector_file` re-inspects the folder and the file's canonical parent before deleting.
    Not done: handle-anchored deletion (open the folder once, delete relative to that handle).
    Std has no portable API for it, so a swap in the tiny gap between a check and its delete
    is still possible. The exposure is limited to files with the store's own names
    (`task.json`, `task.json.tmp`, `<n>.before`, `<n>.after`, or a vector file name) in a single
    folder, never recursive and never through a link inside.
  - The cleanup dialog's other-folders list (and `otherFolders`) counts only records it will
    delete, not ones kept because they are still writing.
  - New tests: unconfirmed vs not-sent in the Ollama crate; old `requestAttempted` and
    `unconfirmed` shapes in usage_tests; `unansweredText` in data.test.js; edit through a linked
    store + narrow pruning + refused cleanup; swapped store/task folder after listing;
    `writable_folders` for Chat Only, read-only and Coding; kept-writing record in two folders.

**Remote workspace grants (2026-12-17, branch `t3/bind-workspace-grants-origin`, since merged).**
Fixes H2/H4/M4 of `docs/review/ASTRA_FULL_REVIEW_2026-12-17.md`: an Ollama address on another
computer starts with no workspace access, and Read, Change files and Run commands are granted
per address in Settings › Model (`remote_ollama.rs`, approval file `remote-ollama-approval.json`).
Review follow-ups done on the same branch:
- A plain-HTTP host name is pinned to the machine recorded at approval. Before each request the
  name is looked up again; if it no longer includes that machine, nothing is sent
  (`Pin::check`), and the connection itself always goes to the recorded IP. A plain-HTTP name
  saved before machines were recorded is confirmed again by saving the same address
  (`localhost` is never pinned: every client resolves it to loopback).
- A change or command from another computer ends local trust for the projects around it
  (`mode::forget_trust_after_remote_change`, note kept in `projectsChangedRemotely`); the next
  local Auto run asks again and says why.
- The self-review of the diff runs for a remote only while it may read every folder it can change.
- Removing (or re-adding) a workspace folder drops that folder's remote grants
  (`prune_workspace`, also at startup). Startup cleanup ignores old set-aside damaged copies.
- Reset all in Saved permissions asks once (native) when ask or deny rules exist.
- Side Chat keeps a refused question, rechecks its destination at most every 30 s unless
  settings change or you press Retry (Rust still checks on send), and names the other
  computer by host with the full address in the tooltip, like the model picker.
**Remote history and trust follow-ups (2026-12-17, branch `t3/remote-history-grant-safety`,
since merged).** Closes the open parts above (review steps 1, 3 and 4):
- History on switch (`chat/service/switch.rs`): a reply's `request.destination` says which
  machine it belongs to; a question belongs to the reply that answered it. When an existing
  chat's next request goes to another computer and earlier messages belong to a different
  machine, send, edit and regenerate are refused before saving until `chat_history_choice`
  saves `include` or `fresh` on the chat (`historyChoices[origin]`, bound to the last such
  message). `start_turn` refuses the same way, and `prepare` leaves out withheld messages
  (role `withheld`, plus any summary reaching into them). The record's `historyChoice` lets
  "What was sent" rebuild the body exactly. The page asks with `historyDialog` and retries
  once. Remote to this PC needs no choice. Replies saved before destinations were recorded
  count as another machine, so such a chat asks once. Tests: `chat/service/switch_tests.rs`.
- Remote changes also remove `commandRules` entries for the projects around the changed
  folders, or whose program is inside them (`mode::forget_command_rules`).
- `remote_ollama::save` writes the approval before the address; either failure leaves no
  grants without their approval (tested with injected write failures). The pinning test now
  counts raw bytes at the changed peer (zero).
- The trust-again card (`changedSince` on the ask scope) states host access and the
  Undo limit. End-to-end fixture: `permissions::tests::a_trusted_check_asks_again_after_another_computer_changed_the_project`
  (Windows; Linux unverified).
- Review follow-ups (same branch):
  - Side Chat's "Can see main chat" copy and "Summarise older messages…" obey the same choice
    (`switch::left_out`). Side Chat leaves earlier messages for another machine out when no
    choice is saved and the panel offers the main chat's choice dialog (`sawMainChat.leftOut`,
    `.choose`); a summary range before the switch asks first, or is refused after "Start
    fresh". The shared page flow is `chat/historychoice.js` (one message if saving fails; a
    reply asks once).
  - A saved choice names the connection's `address_id` (kept in the approval record, kept
    across grant changes). Turning the connection off or replacing the address ends it, so a
    reassigned home-network address asks again.
  - A project that only lost a saved command approval is noted in
    `commandApprovalsChangedRemotely`, apart from trust. Every command ask (Manual's plain
    ask too) carries `changedSince: "trusted" | "allowed"`; the card says "since you trusted
    it" or "since you allowed this command", with the Undo limit. Allow once, or saving a new
    approval in Settings, clears the "allowed" note.
  - A failed address save only says an earlier approval was removed when one existed.
- Known limits: A2 (ending trust and command approvals after a remote change) covers projects
  inside or around the changed folders only; sibling or linked projects outside them (another
  folder that imports these files, a path dependency, a workspace member elsewhere) keep their
  trust. (Superseded by "Remote approval state" below: every workspace folder now loses it.)
**Still open:** not checked in the real app window or against a real second computer.

**History recipient safety (2026-12-17, branch `t3/history-recipient-safety`, since merged).**
Fixes H5–H8, H11, M7, the localhost defect and the older-approval items of
`docs/review/ASTRA_REREVIEW_2026-12-17.md` (fix-list rows 1–2):
- A machine is origin + connection `address_id` (`switch::Machine`). Questions save
  `recipient: {origin, address}`; replies save `request.destinationAddress`. A question with
  neither a recipient nor a reply is unknown (another machine's for a remote). Choices need an
  `address_id`. `Approval::current` gives older records their ids once.
- Edit/Regenerate: `switch::resend_files` refuses with `(resendFiles <id> <address> <names>)`
  until the page passes `resendFiles` + `keepFiles` + `resendNames` for that message
  (`filesDialog`). `<names>` is a JSON list and the only place the names appear (never joined
  into the words), and the answer counts only when `resendNames` equals the question's files
  now. Regenerate checks the trailing question too and refuses after "Start fresh"
  (`fresh_covers_question`).
- Summaries: `chat_summarise` takes `destination` (`'local'` or the origin the dialog named,
  `compactfmt.summaryDestination`); `summarise_to` refuses a mismatch.
- Every attempt (`stream_chat_attempts`) rechecks: Side Chat `still_allowed` (connection via
  `Destination::still_current`, copied main-chat ids still allowed), summaries likewise, main
  turns `history_unchanged` inside `remote_request_allowed`.
- Approve plan: `chat_send` takes `approvesPlan` and `checkOnly`; the page checks, then sets
  the mode, then sends; a refusal restores the earlier mode (`devBar.state`).
- Side Chat's destination carries `connection`; `sidefmt.sideMachineKey` keys sharing and
  side messages by it.
- Tests: `chat/service/switch_tests.rs` (fake servers, outgoing bodies, zero bodies on
  refusal), `remote_ollama` tests (localhost save-to-request, id migration, pin refresh,
  `still_current`), UI `plan-approval`, `chat`, `side` tests.
- Review follow-ups (same branch): `ModelInfo.remote` reaches the page (shared fixture
  `ui/tests/fixtures/chat-models-remote.json`, Rust + Node tests), so remote summaries work.
  The `historyChoice` / `resendFiles` marks end with the connection's `address_id`; the page
  sends it back (`address`, `resendAddress`, Side Chat `sawMainChat.chooseAddress`) and
  `switch::same_connection` refuses a changed one. `switch::usable` refuses a remote with no
  `address_id` before anything is saved. `checkOnly` without a chat returns before creating
  one. Approve plan's undo uses `devBar.snapshot`/`restore` (profile and mode); a half-saved
  `setMode` throws `partial`. Regenerate with an explicit "send the files" records
  `filesSentTo: [{origin, address}]` on the question.
- Not checked in the real window or with a real second computer.

**Test evidence (2026-12-17, branch `t3/h3-test-verification-evidence`, since merged).** Fixes H3
(step 5) of `docs/review/ASTRA_FULL_REVIEW_2026-12-17.md`. `chat/service/evidence.rs` records
each recognised test launch by folder, runner, coverage (filters, `--workspace`,
`--all-features`, `--include-ignored`; `--release` must match) and revision. Applied edits and
launched commands that may change files (anything not a test, a check or a short read-only list
such as `git status`, `cargo fmt --check`, `tsc --noEmit`, `npm run lint`) start a new
revision. Failures stay open until a later passing run of the same runner in the same folder
covers them; a parent folder counts only for `cargo test --workspace` at a workspace root with
no `exclude` and no nested workspace. `bun test` is its own runner. Zero-test output is not a
pass unless the output was cut (then exit code only, partial); repeated identical passes each
count towards `checks`. The user's own test command sets the coverage needed. The reply saves `testEvidence` (`ids` of test steps it judged, `open`
failures); `verifyfmt.js` leaves those steps to it. Older replies without it keep a runner-aware
fallback. `agent.rs` keeps thin wrappers for the turn loop.

**Remote approval state (2026-12-17, branch `t3/fix-remote-approval-state`, since merged).** H9 and
the decision-text items of `docs/review/ASTRA_REREVIEW_2026-12-17.md` (fix-list row 3):
- `permissions/mode.rs`: a remote change or non-read-only remote command ends trust and
  `commandRules` for every usable workspace folder, notes them in `foldersChangedRemotely`
  (next ask: `changedSince: "changed"` for projects never trusted or allowed; cleared per
  project in `projectsCheckedSinceRemoteChange` when trusted or allowed once) and bumps
  `remoteChangeGeneration`. `begin_remote_change`/`end_remote_change` wrap each remote write
  and command (trust ends before and after); `remoteChangesInProgress` left by a crash is
  handled at launch (`recheck_store_at_launch`, `lifecycle/startup.rs`).
- `chat/service/commands.rs`: a command card remembers the generation it was shown under; the
  once-a-second recheck, the answer and the trust save (under the settings lock) all refuse
  when it moved. Tests: `permissions::tests::a_waiting_trust_card_cannot_trust_code_another_computer_changed_meanwhile`
  (two chats, one folder, sibling project loses trust) and `..._refused_in_either_order_...`.
- UI: remote lookups offer Allow once only (`canChat`); the approval bar shows working folder,
  recipient and the changed warning (`askfmt.askNotes`); wording says "may have changed"; the
  permission chip shows the effective mode (`permfmt.effectiveMode`, Bypass → Manual remotely).
- Review fixes (same branch, second commit): every trust entry and `commandRules` entry is
  tagged in `approvalGenerations` with the generation it was given at (`grant_trust`,
  `tag_rules`); one older than `remoteChangeGeneration` counts as not given (asks with the
  note), wherever the project is, and launch drops it (`forget_stale_grants`). A remote change
  now ends all trust and approvals, not only workspace ones. No count means 0, so local-only
  users see no change. Allow once marks the folder the note was looked up for
  (`mode::command_note`: the checked project, or the command's folder), not the workspace
  root. Settings' command-approval save refuses if the generation moved during the dialog, and
  the dialog shows the note. Trust and approvals are refused while `remoteChangesInProgress`
  is non-empty (`REMOTE_STEP_RUNNING`). A restore keeps the generation, steps in progress and
  notes from before it (`mode::carry_remote_state`, `data/restore.rs`). Waiting file-change
  cards are tied to the generation like command cards. Tests:
  `a_grant_older_than_a_remote_change_asks_wherever_its_project_is`,
  `allow_once_clears_the_changed_note_only_for_the_project_it_checked`,
  `permissions::tests::{a_command_approval_saved_in_settings_checks_the_remote_change_count,
  trust_is_not_saved_while_another_computers_step_is_running,
  a_waiting_change_card_is_refused_after_a_remote_change,
  allow_once_in_a_subfolder_project_clears_only_its_own_note}`,
  `data::restore::tests::a_restore_keeps_the_record_of_changes_from_another_computer`.
- Not done: if the save after a remote run fails, trust given during the run lasts until the
  next launch, which ends it. The crash check still runs after a pending restore (the restore
  now carries the record, so it is not lost). Not checked in the real window or against a real
  second computer.

**In flight on 2026-12-13 (done):** the two branches waiting then, `t3/lookup-path-correction`
and `t3/everyday-bench-suite`, are merged.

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

**Polish D: a Coding chat in 0.5.1 (2026-12-12, branch `polish-d`, since merged).**

- **A reply reads in the order it happened.** Each stored lookup and skill record carries
  `textAt`, how many UTF-16 characters of the reply had been written when the step happened
  (`place_in_text` in `chat/service/turn.rs`; `stream.js` does the same while the reply runs).
  `js/chat/timelinefmt.js` cuts the reply into text and step blocks; steps with only blank text
  between them stay one group, and each group keeps its "N tool steps" count. Replies saved
  before this have no `textAt` and are drawn as before (steps, then text).
- **Step chips keep their height.** `.tool-chips` no longer stretches its children, and the
  approval card sits under the chip row instead of inside it. The latter also stops the Focus
  transcript setting from hiding the card.
- **Approval wording by kind** (change, command, lookup) in the paused status, the screen
  reader announcement and the "no longer waiting" line (`askKind`, `askTitle`, `pausedText` in
  `js/chat/askfmt.js`).
- **Approval bar** above the message box (`js/chat/askbar.js`): what is waiting, the countdown,
  Show details, Deny and Allow (the card's first choice). The card stays as the record and
  keeps the wider choices. Both answer through `js/chat/askstate.js`, so one answer acts once.
  Nothing is focused or key-bound on its own, a new bar ignores clicks for 400 ms, and a held
  key does not repeat. Permission rules, Bypass and the never-allowed list are unchanged.
- **Chats continued from a summary** are titled "<original title> (continued)". `chat_send`
  takes `continuedFrom` for such a chat, and no title is ever taken from the summary block
  (`chat/service/checks.rs`). Existing titles are not renamed.
- **Unverified checks are said plainly** (`js/chat/verifyfmt.js`): "Not verified yet: cargo
  check hasn't run" while it waits, and under a finished reply "Not verified: cargo check
  didn't run / failed / didn't finish", with "Run ended" in place of "Run complete".
- **For stage 5e (the completion gate)**, found here and not changed:
  1. The model's own text is not sent back with its tool calls in later rounds (`turn.rs` sends
     `"content": ""`).
  2. At Medium effort the scheduled check runs after the model tries to finish, so in Manual
     mode its approval appears after the "done" text.
  3. A run that changed files and attempted no check is not flagged.
  4. A command refused because the command budget is used up leaves no step record, so the
     reply cannot show it.
  5. Nothing compares the code with its dependencies (a generated change used egui code and added ratatui).
- **NOT TESTED:** the real app window, a real Ollama and model, a real screen reader, Focus
  transcript by eye, and the Linux build. Screens, clicks and keys were checked headlessly in
  the preview bundle with mock data.

**Polish C: second round of 0.5.0 feedback (2026-12-11, branch `polish-c`, since merged).**

- **"Import from LOCAL" is removed. Do not restore it.** LOCAL was my earlier app.
  The import was redundant and unused. Gone: the Settings > Data card, the
  `import_pick_folder`, `import_preview`, `import_run` and `import_cancel` commands and their
  permissions, the core's import code (`data/import.rs`, `data/smart_import.rs`, the chat and
  upload stores' import paths) and the lookup of LOCAL's default folder. Observatory never
  reads a LOCAL folder. Kept: chats imported earlier (ordinary chats, titles unchanged), the
  `localDataFolder` settings key (so old settings and backups still load), settings migration,
  backups (including restoring an older "pre-import" one) and Delete all chats.
  `security_tests::the_removed_import_commands_stay_gone` checks it.
- **Unsaved custom instructions.** The box says "Unsaved changes" and is outlined. Leaving
  Settings, closing the window or restarting for an update asks first: Save, Discard or Keep
  editing (`js/leaveguard.js`). For a window close the core holds it (`close_guard.rs`,
  `close_guard_set` / `close_guard_close`, event `close-asked`). If the page never answers, the
  next close goes through, so a broken page cannot trap the window.
- **One fit verdict** (`modelVerdict` in `js/chat/fit.js`), the same words and colours in the
  model picker and in Models > Fit to this PC:
  1. When Fit to this PC can estimate a model (card, system memory and model shape read), the
     picker uses that verdict: the model file plus the suggested context. It counts for the
     applied fit, for any smaller context, and when no context is set (the tooltip then says
     replies use the default until the suggestion is applied). "Won't fit" stays whatever
     context is set.
  2. With no estimate, or with a larger context I chose (saved, or set in the
     model), the shared `fitCheck` judges the file plus that context. The model's card in Fit
     to this PC says so.
- **Server preset rows** in Fit to this PC are no longer drawn as switches: each says Active
  (the running server started with it), Not active (saved, not in effect) or Suggested.
- **Embedding-only models** are also left out of Settings > Model and Generation and of the
  default reply model the side chat uses (`model_for_settings`); the Models page keeps them.
  The setup's "Model for new chats" list still shows every installed model.
- **Unload wording** now says an answering model unloads after its current step, and a reply
  with more steps loads it again.
- **NOT TESTED:** the real app window (screens were checked in the preview bundle), the close
  button, Alt+F4 and taskbar close against the running app, a real update restart, a real
  Ollama (embedding models and the side chat), and the Linux build of these changes.

**Polish A: fixes from using 0.5.0 (2026-12-11, branch `polish-a`, since merged).**

- **Game mode flicker, and models unloading after replies (one cause).** The graphics rule in
  `game_mode_windows.rs` skipped only process names starting with `ollama`, but Ollama runs a
  model in `llama-server.exe`. One one-second sample over 75% started Game mode during a reply;
  `game_mode.rs` then unloaded every model when the reply's inference claim was released, and
  two clear samples ended it. So each turn reloaded the model and the Local AI chip showed it
  loaded only briefly. The Ollama server log showed an unload `/api/generate` after almost
  every chat reply. Now the rule is in `game_mode.rs` (pure, tested with fake readings): it
  never counts Observatory, Ollama and its runners, the desktop, taskbar or Windows' shell
  programs; a maximised resizable window is not full screen; and `Steady` needs about 10 s of
  continuous readings to start and 20 s clear to end. The `game-mode` event and
  `telemetry_snapshot` carry the program that started it, shown in the notice and on the
  Monitor (not logged). Chat requests never send `keep_alive`; only the embedding request
  (`keep_alive: 0`, for the embedding model alone), Unload, Local AI Off, Game mode and the
  quick test (for a model it loaded) unload anything.
- **Loaded-model indicator and Unload.** The Local AI panel lists each loaded model with
  "Unloads in …", Unload, and Unload all for two or more, through `models_unload` as on the
  Models page and the Monitor. There is no reply check there either: `keep_alive: 0` marks the
  model to unload and Ollama waits for the request it is answering. In a Coding reply with
  several requests, an unload between two of them makes the next one load the model again. A
  failed `/api/ps` check no longer reads as "No model is loaded".
- **Custom instructions.** They were saved and sent in every request after saving, in Chat and
  Coding, new and existing chats (checked in stored request records: part names and sizes
  only). Replies from before the Save button was pressed had none. The weak part was framing:
  in Coding with skills off they followed Observatory's own rules with no heading, and with
  skills on the heading only claimed priority over skills. Whenever something else shares the
  system message they now follow a lead line and their own heading (`OWN_LEAD`,
  `OWN_HEADING` in `chat/service/request.rs`; about 60 more tokens, the same on every turn, so
  the H5 prefix stays stable). What was sent has a "Your custom instructions" token row.
- **Closed in Polish C:** the instructions box in Settings > General only saves with its Save
  button (or Ctrl+Enter), and text left unsaved got no reminder.
- **NOT TESTED:** the real app window (the panel was checked in the preview bundle), the
  Windows detector against a real game, full-screen video or desktop, Ollama's wait for a
  reply when unloading, whether a real model now follows the instructions better, and the
  Linux build of these changes.

**Where things stand (2026-12-11).**
- **0.3.0 is published** (`docs/releases/v0.3.0.md`, tag `v0.3.0` on `08dd64b`). It includes S10, S11, S12a, S12b and H1–H3.
- **Next:** go public. First remove the last personal values from the code (the LOCAL data
  folder default in `paths.rs`, the default model in `observatory-chats/src/settings.rs` and
  `KNOWN_MODELS`, the bench model tags in `bench.py`, sample user paths in tests), keeping
  existing users' stored values. Then scan for secrets, rename the private repo to
  `Observatory-archive`, create a fresh public `Observatory` from one clean commit, repoint
  `origin`. The public repository is now in use. S14 follows the Models page (see the roadmap).
- **H4 is merged** (review fixes included; open items in the ledger and `docs/BACKLOG.md`). Coding replies have an agent loop, five permission
  modes with Manual as the default, and Low, Medium and High effort. The reply shows the
  work and checks attempted. See the [H4 benchmark](bench/2026-12-11-h4.md) and the
  [chat contract](architecture/2026-12-09-phase2c-chat-contract.md#stage-h4--agent-loop-permissions-and-effort).
- **Sub-agents run on Codex** `gpt-6.2-sol`, medium reasoning (my choice).
- **Bench output goes to** `observatory-bench-results` next to the main checkout (the bench's
  default; see `docs/bench/README.md`), never inside a worktree.
- The stage sections below are history, newest first.

**Polish B: my interface feedback on 0.5.0 (branch `polish-b`, since merged).**
- **One popover** (`ui/js/popover.js`) serves the permission, effort and model pickers: opens
  below its chip or above when there is no room, closes on a pick, Esc, outside click, focus
  leaving or a page change. Without a search box focus moves along the options and number keys
  choose; with one, focus stays in the box (`aria-activedescendant`). The Rust confirmation for
  Bypass and the red banner are unchanged.
- **Chat and Coding.** `.chat-main[data-mode]` drives it. Chat Only is a neutral badge; Coding
  uses `--coding` (the existing code-keyword violet, which passes contrast in every theme) for
  the badge, header line, message-box border and a "Coding tools" strip joined to the box,
  which holds the permission chip, folders, compaction and meter.
- **Fit levels** (`ui/js/chat/fit.js`): `fits` (graphics card, with room), `tight`, `spill`
  (runs partly in system memory, slower), `no` (more than the card plus system memory less
  2 GiB), `unknown` (over the card and system memory not read). Setup, Discover, Settings'
  context note and the picker use the same check. Remote models get no verdict.
- **Model picker** (`ui/js/chat/modelpick.js`, pure): pinned, then this computer, then other
  computers; by fit then name. Pins are `perModel[name].pinned` through
  `settings_save_model`; "Reset" for a model keeps the pin and "Unpin all" clears them.
- **Fit to this PC** was redrawn only; the estimate and the backend are unchanged apart from
  the "does not fit" result now carrying that level for the card's mark.
- **Left as is:** the side chat's fallback model and the Settings model lists can still offer an
  embedding model.
- **Not tested:** the real window, a screen reader, and a real Ollama. Screens were checked in
  the preview bundle with headless Chrome.

**S14 shell and runtime.** Library now holds Skills, with placeholders for Knowledge and
Characters. Labs can be hidden and is hidden by Beginner. The top bar provides File, Edit,
View, Go and Help. Monitor shows board temperature and power where available. Reply details
estimate active GPU energy and an optional cost, excluding Game mode pauses. On Windows,
Game mode pauses chat work between steps and can unload local models with a short timeout per
call while detection continues. Settings › Model can add another Ollama machine or use it
for all chat model choices. Chat keeps an unavailable selection and waits for an explicit
choice before switching machines. Coding chats send full workspace folder paths to the
selected machine. What was sent records the intended server, whether the request was attempted
and the remote peer IP when available. Public and link-local approvals now live in a
machine-local file. Existing approvals from settings.json must be confirmed once in
Settings › Model. See the chat contract's “Stage S14” for settings and network behavior.

**S13 Models.** A sidebar page for installed models, Discover and Downloads. Installed shows
Ollama's capabilities and context, live memory, speed, a link to the model's generation
preferences, and confirmed deletion. The cancellable local test stores versioned measurements
in the app data folder. Discover sends a search to Ollama and Hugging Face only when I
submit it. It explains quantisation, estimates memory fit, and shows card labels
and split-file restrictions where available. Downloads share the setup's Ollama pull and
check free space before starting a catalog download. The setup keeps its suggested first
models and links to Discover. See the chat contract's “Stage S13” for details.
Downloads have no separate pause: pausing is Cancel followed by Try download again, and Ollama
keeps the parts already downloaded, so the retry can carry on from them. The local
test refuses to start while a chat reply is running, sends no keep_alive, uses the model's saved
context (else none), unloads a model it loaded, and records the context it measured at. A
damaged `model-tests.json` is moved aside to `model-tests.json.bad` at the next save. Delete
refuses while that model downloads (shared download/delete claims) and unloads a loaded model
first.

**S12b personalisation (2026-12-10, branch `s12b-appearance`, since merged).** Themes, colours,
text, layout, custom CSS, safe mode, an "Edit appearance" mode and app profiles. No new crates,
no new JS libraries, no new page permission. Contract: "Stage S12b" in
`docs/architecture/2026-12-09-phase2c-chat-contract.md`. Screenshots (browser preview):
`docs/review/2026-12-09/s12b-shots/`.
- **Settings › Appearance** (`js/settings/appearancetab.js`): theme presets System, Dark,
  Light, Midnight, High contrast and Warm with a live miniature of the window; per-colour
  editing of accent, background, panels, text, muted text and borders (colour picker plus hex
  box) with readability warnings that never block; saved themes (use, export, rename, delete,
  save as, import); text and spacing (font, text size, line spacing, density, motion); layout
  (sidebar side, sidebar at start-up, chat width, status chip side, Monitor strip
  top/bottom/off, which message-box chips show); custom CSS (off by default); Reset everything.
  Theme, text size, density and chat width moved here from Interface.
- **Rules live in Rust** (`app/src-tauri/src/settings/appearance.rs`): known token names only,
  colours only as `#rgb`/`#rrggbb`/`rgb()`, sizes in bounds, no `url(`/`var(`/expressions,
  custom CSS at most 64 KB with `@import`, `url(` and other loaders refused (after escapes and
  comments are undone), theme files at most 32 KB and profile files 64 KB, unknown keys
  refused. Contrast maths and the AA check of every preset are tested in Rust and in
  `contrast.test.js`.
- **Custom CSS is CSP-safe** (`js/settings/appearanceapply.js`): a constructed stylesheet
  (`new CSSStyleSheet()` + `replaceSync` + `document.adoptedStyleSheets`), which `style-src
  'self'` allows; a `<style>` element would need `'unsafe-inline'` and is blocked (checked in
  headless Edge with the app's CSP). Tokens go through `style.setProperty` on `<html>`.
- **Safe mode**: Shift held while Observatory starts (Windows, `GetAsyncKeyState`) or
  `--safe-mode` (any platform, the only way on Linux; Settings says so). Custom CSS and custom
  colours stay off and a banner offers "Turn custom CSS off" or "Keep for this session".
- **Edit appearance** (`js/editmode.js`, from Settings › Appearance or Ctrl+K): the app stays
  usable; a bar lists the areas; hover outlines an area and a click (or Enter on its button)
  opens a small panel beside it with only that area's colours and sizes. Undo/Redo
  (Ctrl+Z/Ctrl+Y), Cancel, Save as theme, Done. Arrow keys move between areas; Esc closes the
  panel, then leaves keeping the changes (Cancel throws them away). No dragging.
- **Profiles** (Settings › Profiles, `js/settings/profilestab.js`): built-in Standard,
  Beginner, Coder, Writer, Low power (motion reduced, Monitor strip off, no maths or code
  colouring, and a tip to pick a small model; a profile never chooses the model). Preview shows
  every change before applying; Apply is undoable in one step. Save current, import, export,
  rename, delete. Ctrl+K: "Profile: <name>" for the built-ins. **Profiles never include
  permission keys** (`mode`, `allowedFolders`, `maxLookups`, `askBeforeLookup`), `localAi`,
  `updates`, the model or custom instructions; Rust refuses them in saves and files.
- **Decisions:** permission keys left out of profiles entirely (not "included
  but confirmed"); Esc in edit mode keeps the changes; the preset names extend the stored
  `theme` key (LOCAL only knew system/dark/light); the permission chip can't be hidden; the
  Monitor strip switch shows on both Interface and Appearance; the pop-out Monitor follows the
  preset theme but not custom colours or custom CSS; saved profiles are not in Ctrl+K (built-ins
  are).
- **NOT TESTED:** a real app window (only the browser preview, headless Edge and the self-tests);
  holding Shift at a real start-up; the native file and folder dialogs for import/export
  (Rust tests use a fixed picker); `adoptedStyleSheets` on Linux WebKitGTK (the page says so if
  it is missing); a screen reader in edit mode; Windows contrast themes with a custom theme.

**S12a UI shell redesign (2026-12-10, branch `s12a-ui`, since merged).** One top bar, one
sidebar, the chat controls in the message box, one Local AI status chip, a reading width and a
centred start screen. No new crates and no new JS libraries. Screenshots (browser preview, dark
and light, 1280 and 2560 wide): `docs/review/2026-12-09/s12a-shots/`.
- **Top bar** (`index.html` `header.titlebar`, `css/shell.css`, `js/titlebar.js`): app mark,
  sidebar toggle, page name, the status chip, Search (Ctrl+K) and, on Windows, the app's own
  Minimise, Maximise/Restore and Close buttons (real `<button>`s with labels and tooltips, in the
  tab order, Windows' close red on hover, outlined in contrast themes). The whole bar is a
  `data-tauri-drag-region` (drag moves the window, Aero Snap included; double-click maximises).
  Windows only: `decorations: false` in `worker_csp::create_main_window` under `cfg(windows)`;
  Linux keeps its native title bar and the page shows no buttons (`drawsOwnButtons`).
- **Window permissions:** `capabilities/main-window-frame.json`, window `main`, platform
  `windows` only: `core:window:allow-minimize`, `allow-toggle-maximize`,
  `allow-internal-toggle-maximize` (drag.js's double-click), `allow-close`,
  `allow-start-dragging`, `allow-is-maximized`. Nothing for the pop-out Monitor.
  `security_tests::only_the_main_window_may_work_its_own_window_buttons_and_only_on_windows`
  pins the list and that `default.json` / `monitor-window.json` grant no `core:window` or
  `core:webview` permission.
- **Snap Layouts** (`app/src-tauri/src/window_frame.rs`, `windows-sys` 0.61.2, already in
  Cargo.lock; the app crate now names it for Windows only): WebView2's windows belong to the
  `msedgewebview2.exe` process, so the page can never answer Windows' `WM_NCHITTEST`. We create
  one invisible child window of our own exactly over the page's maximise button, above the
  WebView (the same trick Tauri uses for the resize edges, and that the `tauri-plugin-frame` and
  `tauri-plugin-snap-layout` crates use for this). It answers `HTMAXBUTTON`, so Windows 11 offers
  the snap flyout on hover; a click on it maximises or restores with `ShowWindow`; hover and press
  go to the page as the `window-max-hover` event so the drawn button lights up. It follows every
  resize and DPI change. Keyboard and screen readers use the page's own button.
  Sources: Microsoft, "Support snap layouts for desktop apps on Windows 11"; the DEV post "Windows
  11 Snap Layouts in a frameless Tauri app"; tauri-plugin-frame 1.1.8 `snap.rs`;
  tauri-plugin-snap-layout 1.0.7 `snap.rs`.
- **Sidebar** (`js/sidebar.js`, `js/shell.js`, `js/chat/list.js`): New chat, Search chats, the
  pages (Chat, Monitor), the chats (the S6a virtual list, unchanged: grouped Today / Pinned /
  Yesterday / …), then Roadmap and Settings at the bottom. Ctrl+B or the top-bar toggle folds it
  to icons; the choice is remembered (`localStorage` `observatory.sidebar.folded`). Under 960 px
  it is always icons and opens over the page (Esc, a click outside or picking an item closes
  it). It replaced the icon rail and the chat list column.
- **Message box** (`index.html` `.composer-box`, `css/shell.css`): the text box with a chip row
  under it: attach, permission profile (S7a picker, Developer mode), thinking, context meter, the
  model picker, the side-chat toggle and Send. Developer mode's folder bar stays above the box.
  Same ids, behaviour, labels and shortcuts as before.
- **Status chip** (`js/statuschip.js`, `js/statuschipfmt.js`): one chip for Local AI: Running /
  Starting / Stopping / Off / Not installed (Off with "couldn't start" after a failure), plus the
  loaded model ("qwen3:8b", "2 models loaded"). It replaced the "Ollama not running" top-bar
  status, the "Local AI: on" button and the picker's "Ollama is not running" (now "No model
  available"). Click: a small panel with the On/Off switch (the existing `localai.js` control),
  the reason, what is loaded and installed, and links to Local AI settings, setup and the
  Monitor. Esc or a click outside closes it. Announcements are unchanged (`announce.js`). The
  Monitor's freshness ("Live", "Stale") moved next to its "Now" heading.
- **Reading width and text size:** Settings › Interface › Chat › "Chat width": Comfortable
  (780 px, default), Wide (1100 px), Full; reset row. With Text size on "Default", text grows on
  wide windows: 1.0 up to 1600 px, then evenly to 1.2 at 3200 px (1.12 at 2560;
  `autoTextScale`). A text size the user picked is never changed.
- **Side chat:** closed when Chat opens (setting "Side chat when Chat opens": Closed (default) /
  Open; the old "remember" value reads as Closed). Opening or closing it is remembered for the
  window session only (`sessionStorage`).
- **Start screen:** a new chat shows the heading, the message box in the middle and three local
  starter suggestions under it (`#chat-starters`); clicking one fills the box (nothing is sent).
  After the first message the normal layout returns.
- **Quieter look:** fewer borders, more space, softer chips; Chat no longer shows "Experimental"
  (Settings still does, as the roadmap says); message actions and stats show on hover or focus
  (always on touch screens) and stay in the tab order and the accessibility tree.
- **Tokens for S12b:** every colour and size in `css/shell.css` is a custom property from
  `css/tokens.css` (only 1px/2px hairlines are literal; a test checks). Each area has a
  `data-area` (`topbar`, `sidebar`, `chat-head`, `messages`, `composer`, `status-chip`,
  `monitor-strip`, `side-chat`) and `js/appearance.js` (`AREA_TOKENS`) lists the tokens each one
  draws with; a test checks every area has an entry and every token exists.
- **Tests:** new `app/ui/tests/shell.test.js` (11); updated `setup`, `shortcuts`,
  `monitorwhilechat`, `features` and `contrast` tests (new shell surfaces and the close button
  are checked at 4.5:1). `contrast.test.js` had a bug: `block(':root {')` skipped the dark
  block's `{` and read the light block, so the "dark" run tested light colours; fixed, and the
  dark theme passes. Rust: `window_frame` geometry and token-agreement tests, the capability
  test, the `chatWidth` / `sideChat` settings tests. The self-tests' selectors follow the new
  layout (`#sidebar-toggle`, `#status-chip`).
- **Decisions:** the chip says "Local AI · Running" (not "Ollama"); the model
  picker is borderless in the chip row; the "remember" side-chat choice was dropped (session
  memory instead); Developer mode's folder bar stays above the message box (not a chip); the
  automatic text growth curve above; the snap overlay also maximises while a dialog is open
  (Windows' own button would too); Settings keeps its "Experimental" badge.
- **NOT TESTED:** Snap Layouts, the window buttons, dragging, double-click, edge resizing and
  the shadow in a real window (no window may be opened by the agents; the Rust compiles, its
  geometry is unit-tested, and the self-tests run the app hidden). Per-monitor DPI changes,
  dragging between screens of different scale, and the overlay with a docked taskbar. Contrast
  themes and a screen reader on the new top bar, chip panel and sidebar. Linux by eye (only CI).
  The 20,000-chat list in the new sidebar was not timed again (the list code is unchanged; only
  its container moved). A person looking at it in the real app.

**S11 maths and coloured code (2026-12-10, branch `s11-math`, since merged).** Replies draw
LaTeX maths with **KaTeX 0.19.1** and colour fenced code with **Prism 1.30.0**, both MIT and
vendored like pdf.js under `app/ui/vendor/katex/` and `app/ui/vendor/prism/`. Each folder's
`SOURCE.txt` records the npm tarball, its registry sha512 `dist.integrity` (both matched), the
advisories checked, and the SHA-256 of every shipped file (a node test re-checks them).
- **Advisories (checked 2026-12-10):** KaTeX has 6 published GitHub advisories, all fixed by
  0.18.2 at the latest (GHSA-238p-pmpm-9mq7, a low prototype-pollution `trust` bypass, fixed in
  0.18.2; the rest by 0.16.21); 0.19.1 is the latest release. Prism: CVE-2024-53382
  (GHSA-x7hr-w5r2-h6wg, DOM clobbering in a plugin) is fixed in 1.30.0, the latest release;
  nothing newer is open. Neither library uses `eval` or `new Function`.
- **Shipped:** KaTeX's `katex.min.js`, `katex.min.css` (its `@font-face` cut to woff2 only) and
  the 20 woff2 fonts: about 548 KB raw, about 322 KB LZMA-compressed (the fonts are already
  compressed). Prism's core plus 25 languages (markup/html, css, clike, javascript, typescript,
  json, bash, powershell, python, rust, c, cpp, csharp, java, go, sql, yaml, toml, markdown, diff,
  ini, lua, php with markup-templating, ruby) and `js/chat/prismworker.js`: about 74 KB raw,
  about 25 KB compressed. No Prism plugins (no autoloader) and no Prism theme. The sizes are
  estimates from LZMA on the files; the installer was not rebuilt to measure the delta.
- **Finding maths** (`js/chat/markdown.js`, pure, still linear; the growth tests include a
  maths-heavy case): `$…$` and `\(…\)` inline, `$$…$$` and `\[…\]` display (a display block's
  closer must end its line). Never inside code. Strict about prices: no space after the opening
  `$` or before the closing one, no digit right after the closer, no newline inside; `\$` stays a
  dollar. Over 4,000 characters per expression or 400 expressions per message, the raw text is
  shown (muted, with a tooltip).
- **Drawing maths** (`js/chat/richtext.js`): KaTeX loads on first use; expressions draw when
  they come near the screen (IntersectionObserver), in 8 ms slices, into a fresh element (never
  innerHTML), with `trust: false`, `strict: 'ignore'`, `maxSize: 10`, `maxExpand: 500`,
  `output: 'htmlAndMathml'`. `throwOnError` is **true and caught**: KaTeX's own error span sets
  an inline `style` attribute that the CSP blocks, so a bad expression shows as its muted source
  with the error as a tooltip instead. A cache of 300 drawn expressions keeps streaming replies
  from flickering; while streaming only complete pairs become maths. Copy, Preview, exports and
  find use the source; copying a selection swaps drawn maths for its source.
- **Colouring code:** the language comes only from the fence label (aliases normalised in
  `js/chat/codefmt.js`; unknown labels stay plain, no guessing). Prism runs in a classic Web
  Worker (`prismworker.js`, `Prism.manual`), one block at a time with a 1.5 s limit counted
  from when the ready worker gets the block (a cold start has its own 10 s allowance; the worker
  says `{ ready: true }` once Prism is loaded; it is replaced on timeout), because Prism is super-linear on some inputs (100 KB of Markdown took
  41 s). Only `Prism.tokenize` is used; the page builds spans with `textContent` and classes
  from a fixed allowlist. Blocks over 100 KB or 5,000 lines, and blocks still streaming, stay
  plain. Colours are design tokens (`--code-*`) for the dark, light and contrast themes, checked
  at 4.5:1 in `contrast.test.js`.
- **Find (Ctrl+F):** a coloured block's token texts are searched as one piece
  (`findfmt.joinPieces` / `pointIn`, ranges that span the spans), so a block counts the same
  coloured or not; colouring or drawing that lands while find is open sends `richtext-changed`
  and find searches again in place.
- **Settings:** Interface › Chat › "Render maths" and "Colour code", both on by default with a
  reset (`INTERFACE_SWITCHES` in `observatory-chats`). Off shows the source / plain code.
- **Tests:** `app/ui/tests/richtext.test.js` (25: KaTeX and Prism in a sandbox; `\href`, `\url`,
  `\includegraphics`, `\htmlClass`, `\htmlStyle` inactive; a hostile `<img onerror>` stays text;
  aliases, caps, the worker's start-up and block limits, find across token spans, growth ratios, the vendor manifests), new cases in
  `markdown.test.js` and `contrast.test.js`. The chat self-test gained step 9
  (`js/selftest-richtext.js`, checked by `verify_richtext` in `diag/selftest.rs`): in the real
  WebView, maths draws with its font loaded, untrusted commands make no links, the worker colours
  a Rust block, an HTML block stays text, and no CSP violation happens.
- **Screenshots** (browser preview, dark, light, and both switches off):
  `docs/review/2026-12-09/s11-shots/`.
- **Known limits:** maths is not found by Ctrl+F; jsx/tsx/vue and other unlisted labels stay plain; the browser preview fails to
  load one KaTeX font (data-URI only, not the app). One heavy KaTeX expression (near the
  4,000-character cap, worst case about 45 ms) is drawn on the page thread in one go: within the
  caps it is a short delay, not a hang (left as is after the S11 review).
- **NOT TESTED:** a person looking at it in the real app (only the self-test and the browser
  preview saw it); WebKitGTK by eye (only CI's Linux self-test); copying a selection with drawn
  maths in a real window; forced colours / Windows high contrast; a screen reader on the MathML;
  the toggles' effect on a detached chat view (refreshed through `renderStage`, untested); find
  highlights across coloured spans and their refresh after colouring in a real window (pure
  helpers and the event are tested, the CSS Highlight drawing is not); the delay from one heavy
  KaTeX expression on a slow machine; the installer size delta (estimated, not measured).

**0.2.0 published (2026-12-10)** on <https://github.com/Zeadows/Observatory-releases/releases/tag/v0.2.0>: Windows installer (sha256 `488af4da...`), `.deb` (sha256 `3b734196...`), both `.sig`, `latest.json` (windows-x86_64 and linux-x86_64) and `SHA256SUMS.txt`; the AppImage is not published (GPL question deferred). Source tag `v0.2.0` on `5c8b53c`. Notes `docs/releases/v0.2.0.md`. The key reached the CLI only through the two environment variables, from `request_secret` files; no agent opened the key file. Next: my friend tests the `.deb` on Ubuntu (`docs/LINUX-TESTING.md`); my checks (Sandbox checklist, live Ollama, a real update to a later version) are still open. **0.2.0 ships the `.deb` only.** The question of the AppImage's bundled GPL libraries libjbig0 and Dazzle-1.0 is deferred.
`publish-release.ps1 -LinuxDir <folder> -NoAppImage` attaches and signs only the `.deb`, ignores
any AppImage, doesn't need `system-libraries-linux.txt`, and points `latest.json`'s
`linux-x86_64` at the `.deb` (Linux only announces; RELEASING.md section 14, ".deb only").

**H5 workspace context and fast code checks (2026-12-11, branch `h5-context`).** Local Coding
replies use a checked workspace map and budgeted excerpts found with keywords and local Ollama
embeddings. What was sent shows what matched and whether requests kept the same initial prompt
and tools. Settings › Developer has resettable controls for the embedding model and fast check
command. Low runs no fast checks, Medium checks when the model tries to finish with unchecked
edits, and High checks after each edit batch. Every check is an ordinary command call: same
safety floor, budgets and approvals (Manual asks; Auto's project trust now also covers
`cargo check`, the project's own `tsc`, `node --check` and `python -P -s -S -m py_compile`,
each trusted under its own runner name). Details in the
[chat contract](architecture/2026-12-09-phase2c-chat-contract.md#stage-h5--workspace-context-and-fast-code-checks).

- **Prompt prefix:** the map and excerpts go in a data-marked message right after the newest
  user message, never in the system message. The system message, tools and history up to the
  previous user message are byte-identical from one user turn to the next (tested across two
  turns), so Ollama can reuse its cache. Earlier turns' context messages are not re-sent.
  "What was sent" shows Ollama's `prompt_eval_count` and timings; native `/api/chat` gives no
  cached-token count, so none is claimed.
- **Review fixes (2026-12-11):** `node --check` trusts as runner `javascript`, separate from
  `node --test`; old `node` grants do not cover it. py_compile writes bytecode under
  `%TEMP%\Observatory\pycache` (`PYTHONPYCACHEPREFIX`; `-I` was replaced by `-P -s -S` because
  `-I` ignores that variable; needs Python 3.11+). Cut-short walks are recorded as partial and
  merged into the cache; binary files are not re-read. Embedding failures pause embedding
  search for the chat for five minutes, with one plain line in the chat; the model list is
  cached per chat; cloud embedding names are refused. Vector eviction is least recently used.
  `.tfvars`, service-account JSON and `wp-config.php` count as secret names.
- **VRAM trade-off kept:** embedding requests use `keep_alive: 0`, so the embedding model is
  unloaded right after each turn's batch and the chat model keeps the VRAM. The cost is a
  reload on every turn that embeds (not measured yet).
- **Built differently from the plan:** keyword search is an in-memory index per workspace, not
  SQLite FTS5 (FTS5 stays an option for a persistent index). No reranker model yet.
- **Follow-ups:** H5 part 2a adds the context controls below. The optional KV cache setting,
  a language-server check, and reuse by knowledge collections (S16) were outside part 1.
- **NOT TESTED:** the real-Ollama bench for H5 was not run (a Medium run was started and
  stopped before it finished), so there is no H5 bench write-up and no measured speed gain from
  the stable prefix yet. Retrieval and checks are covered by unit tests with the fake Ollama only.

**H5 part 2a: context controls and token audit (2026-12-11, branch `h5b-context`).**
The chat meter uses the latest reply's Ollama prompt and output counts when they match the
selected model and active summaries. It shows a labelled estimate when those counts are
unavailable and a dash in an existing chat with no usable reading. The details retain the
estimate and reply allowance for the next request. The context limit comes from the request,
model settings, Ollama's loaded model (`/api/ps`), or an explicitly labelled assumed default.

- **Compact now and Undo.** A separate request to the same local model summarises a bounded
  range of whole older turns. The newest two complete turns and the pending message stay
  verbatim. The labelled summary replaces the range in model requests. The stored messages
  remain intact. Undo restores the range and protects those messages from later automatic
  compaction. Compact now can include those messages again. The earlier review-and-save
  summary flow remains available. Empty, failed and stopped replies do not displace
  complete exchanges. Stop can cancel the model lookup before a summary request goes out.
- **Automatic compaction.** Settings > General > Chat context defaults to On and has
  Reset. The first request's estimated input plus reply allowance triggers one attempt
  above 80% of a known context limit, or above 100% of an assumed limit, when a range of
  older complete turns fits the summary request. If no range fits, an over-limit draft keeps
  the Send anyway option. The chat shows one line when it compacts or an attempt fails.
  Failed ranges stay paused for automatic compaction until the eligible range changes.
  Compact now can retry them. Automatic compaction is local-only, cancellable and tool-free.
  An empty, incomplete or non-shrinking summary leaves the original context in use.
  Compaction changes the prefix in that request. The fake Ollama test verifies that the
  system, tools and retained history through the newest user message are stable on the
  following request with the same setup, with workspace context still placed after that
  user message. The first request chooses the skill-loading tool before adding workspace
  context, including on a turn that compacts.
- **What was sent.** Each chat request round records estimated tokens for system
  instructions, tool definitions, history, workspace context, attachments, skills and
  message formatting. Compaction records show the covered message range, summary text and
  the summary request's estimates and reported counts. Stored request reconstruction
  still works after Undo. Read permission is checked again for every transport attempt.
  The record drops workspace excerpts that were never sent and records which attempts
  of a round carried them if Read is revoked during a retry.
- **CPU embeddings.** Ollama embedding requests default to `options.num_gpu: 0` and retain
  `keep_alive: 0`. Settings > General > Chat context can omit the CPU override and can
  reset it to On. The fake Ollama verifies both request bodies.

The audit built the first Coding request with the default effort bundle, one placeholder
folder, the ten read/edit/command tools, and no custom instructions or skills. Sizes are
UTF-16 characters divided by four, rounded up per category. The same tool schemas and
permission checks remain in force.

| Effort | Instructions before > after | Tool definitions before > after |
| --- | ---: | ---: |
| Low | 350 > 255 (1,399 > 1,017 characters) | 1,035 > 938 (4,139 > 3,752 characters) |
| Medium | 350 > 255 (1,400 > 1,018 characters) | 1,035 > 938 (4,139 > 3,752 characters) |
| High | 351 > 255 (1,401 > 1,019 characters) | 1,035 > 938 (4,139 > 3,752 characters) |

- **Deviations and limits:** each attempt saves at most one contiguous range. Very large
  single turns, protected restored ranges or a tight context window can leave a request
  above the limit. The existing Ollama overflow handling applies. Remote chats keep the
  earlier explicit summary flow. Compaction's automatic setting applies to local chats.
  The summariser receives attributed user messages, attachment data and assistant replies.
  It can still misattribute quoted or malicious content despite those labels. Automatic
  summaries replay as untrusted data and confer no permission to act.
- **NOT TESTED:** visible light/dark layouts, real Ollama summarisation quality and actual
  CPU placement, cache reuse, speed and graphics-memory residency. The real-Ollama bench
  was not run.

**H5 part 2b: Fit to this PC (branch `h5c-fit`).** Models > Installed keeps the hardware
readings, estimates and the existing quick test beside the installed inventory. Monitor
supplies GPU and physical-memory totals, sysinfo identifies the processor, and Ollama supplies
the running version. A fingerprint holds one hashed field for each reading that was taken
(processor, memory, graphics card, Ollama version, local inventory) and the cache assumption
(preset accepted on this PC, and whether the running server asked for Q8_0). It is compared
with accepted fits once at start-up and on Models refresh, field by field, so a reading that is
temporarily unavailable is not a change. A graphics card is "absent" only when `nvidia-smi` is
not installed. There is no background polling.

- **Server fit.** Apply saves a preset for the next start by Observatory's existing Ollama
  supervisor. The four fixed variables select Flash Attention, Q8_0 KV cache, one loaded model,
  and two minutes of keep-alive. Apply also writes `pc-fit-approval.json` beside the settings,
  the same machine-local pattern as the remote Ollama approval: backups don't hold it and a
  restore can't bring it in, so a restored or hand-edited `settings.json` leaves the preset
  off until Apply is chosen on this PC. Reset removes the approval. The panel shows the
  settings to use in an external server's own launch environment. Applying leaves the running
  server alone.
- **Model fit.** The estimate subtracts the installed file size from GPU memory with 15% or
  512 MiB reserved, whichever is larger. It divides the remaining bytes by KV-cache bytes
  per token and caps the result at the model's `/api/show` context and the app's generation
  limit. KV bytes per token are layers times KV heads times the sum of key and value head
  widths times two for f16. The size that Apply writes always uses f16, because nothing
  confirms that a model and backend took Q8_0. A Q8_0 size (34 bytes per block of 32 values
  for each of the keys and values) is shown separately as a conditional estimate. Missing
  head widths default to embedding length divided by head count. If only one width is
  reported and it differs from that default, no estimate is shown. If the model needs system
  RAM, the estimate permits a smaller context against combined budgets and explains the speed
  cost. The estimate counts one request. See the [Ollama FAQ](https://docs.ollama.com/faq)
  and [GGML block definitions](https://github.com/ggml-org/llama.cpp/blob/master/ggml/src/ggml-common.h).
  Apply writes `num_ctx` to the existing generation options. Reset restores the prior context
  and leaves other options intact. A manual context edit takes over from the accepted fit.
- **Gaming and testing.** The gaming estimate reserves at least half the measured GPU for
  other work and halves the normal context cap. A reply resolves its context when it is sent,
  so one queued during Game mode goes out with the regular context saved at that moment, and
  its context limit, workspace budget and compaction threshold follow. **Open for me:**
  Game mode holds every chat request while a game is active, so the "while gaming" size is
  only used if a game is detected at the instant of sending, which the pause normally
  prevents. Using it for real would mean letting replies run during play. The quick test can
  run at the suggested context without saving that context. It refuses when the model is
  already loaded at another size (or Ollama does not report the size), so it never resizes a
  loaded model. It uses Ollama's generation speed and `/api/ps` placement, with older or
  unmatched results labelled. Effort guidance is advisory.
- **Panel states.** Loading, inventory error, local Ollama not listing models, graphics card
  absent or unreadable, no models, and remote-only each have their own message. Readings and
  estimates are labelled Measured or Estimated.
- **Bench.** The report and summary JSON divide graded passes by total input plus output
  tokens in thousands, and by total wall seconds. Failed attempts count toward the cost.
  Each reply's counts come from one usage schema, the same one that is checked. Missing
  capture usage, a damaged or truncated capture line, or a zero denominator yields a dash in
  the report. `bench/test_efficiency.py` covers this; CI runs it (not `scripts/check.ps1`).
- **Preview.** The standalone preview bundles the panel with a mock reading and save handler.
- **Follow-ups (out of scope here).** Measuring a remote Ollama host's hardware, so its
  models can be fitted to it. Model-placement suggestions for search (where the embedding
  model runs).
- **Deviations and limits.** The Monitor currently measures the first NVIDIA GPU. When the
  necessary reading or attention metadata is unavailable, the panel cannot size that row.
  The remote Ollama connection supplies model details and lacks a hardware reader, so its
  rows explicitly show that a fit is unavailable. Copying the whole data folder to another PC
  by hand carries the approval with it, as it does the remote Ollama approval. A quick test
  measures speed and placement for a fixed prompt. It does not grade answer quality or
  measure the effective cache quantization.
- **NOT TESTED:** visible layouts, real Ollama startup and cache compatibility, actual GPU
  placement or speed, real Game mode during play, and a live remote machine. The real-Ollama
  bench was not run.

**H4 agent loop, permission modes and effort (2026-12-11, branch `h4-agent`).**
The Coding composer has one permission picker and a Low, Medium or High effort control.
Manual is the default when no edit approval was previously saved. A saved “Allow in the
workspace folders” preference becomes Accept edits, and “Ask once per task” stays available
under Manual. Chat Only continues to gate workspace tools.

- **Plan** offers structured reads and restricted Git. Standalone repositories that pass the
  Git checks qualify. Status, diff and show use checked, single-link files.
  Approve plan claims the continuation before changing mode. Read-only chats and replies
  cut off by the token limit cannot be approved.
- **Auto** uses the Rust permission rules. Recognised tests and builds ask once per project
  directory and runner. Settings › Developer lists trusted projects and lets me revoke
  them. Auto asks before broad folder moves. All modes check move descendants for protected
  paths and links.
  **Bypass** uses a native confirmation for the chat, shows a red indicator and banner, and
  resumes as Manual after a restart. Saved denies and the command floor still apply.
- **Effort** sets the thinking schedule, lookup, change and command budgets, step cap, and
  completion checks. Medium attempts a supported project test after edits unless the full
  scheduled suite already passed. High can test again and review the checkpointed diff.
  Settings › Generation shows the bundle and any explicit model Thinking choice that overrides
  it. Chats can use the Settings defaults again. The built-in defaults are Manual and Medium.
- Replies group steps and show counts, elapsed time and a stop reason. What was sent keeps
  the model rounds, tool calls, decisions and verification. Settings › Interface offers
  Focus, Normal, Thinking and Verbose. Tool results and attachments are marked as data in
  the prompt. Literal matches to instructions from earlier results are labelled on steps.
- Command safety checks visible arguments and resolved paths. Arbitrary project code still
  runs with the account's access. The floor blocks implicit Git configuration and hook
  operations. Observatory checkpoints structured file changes and checks Stop before applying them.
  See [the H4 bench write-up](bench/2026-12-11-h4.md) for measurements and remaining checks.

**H3 run commands (2026-12-10, branch `h3-commands`).** Results are in
`docs/bench/2026-12-10-h3.md` and the contract is under “Stage H3” in
`docs/architecture/2026-12-09-phase2c-chat-contract.md`.
- Coding offers `run_command { program, args, cwd }`. It starts an executable directly from an
  absolute PATH entry and checks the starting directory through the file tools’ path policy.
  The executable retains its invocation name, which Rustup needs to dispatch `cargo`.
  Programs run with the account’s filesystem permissions.
- Commands ask for Allow once or Deny. Settings › Developer allows a rule for the project,
  executable entry and an argument prefix. Creating or editing a rule needs native confirmation.
  Saved asks and denies take precedence. Chat approvals and file permissions are separate.
- Windows starts the process suspended and assigns it to a kill-on-close Job Object. Linux uses
  a process group. Observatory cleans up on exit, timeout and Stop. The child gets a short list
  of environment variables, offline Cargo and loopback proxy defaults. Windows programs can
  use the network. Linux tries a separate network namespace and, on x86-64 and ARM64, a
  direct-socket filter. Connections through local services or unavailable restrictions can still work.
- The reply groups command steps and shows the captured output under the configured byte cap.
  The model gets the exit code and a shorter excerpt with diagnostics. What was sent shows the
  command, permission decision and result preview.
- The test-only bench answers Once for supported test commands in the task copy's root. The
  interrupted coding pass exposed the Rustup launch issue and the short output excerpt.

**H3 review fixes.** Saved prefixes require fresh approval for outside-project path arguments,
Cargo configuration, nightly and toolchain overrides, and package-manager directory overrides or
forwarded commands. Shells, recognized inline interpreter switches, and the package launchers
`uv run`, `poetry run`, `pipx run`, `npx`, `pnpm dlx`, `yarn dlx` and `bunx` always ask because they
can choose what runs after launch. Arguments containing invisible Unicode formatting are refused.
Windows compares executable paths case-insensitively and sets `NoDefaultCurrentDirectoryInExePath`.
The proxy settings exempt loopback with `NO_PROXY`. The model gets several failure excerpts and
an explicit notice when a tool budget closes. The reply shows command exit codes, timeout limits
and signal deaths, and labels cancellation “Stop reply”.

**H2 write, edit and undo (2026-12-10, branch `h2-edits`, since merged; builds on H1).** Results:
`docs/bench/2026-12-10-h2.md` (project 9B 9/20 to 17/20, Qwen4 10/20 to 20/20; coding 9B 0/20 to 1/20,
Qwen4 8/20; fixed prompt 1,625 to 2,219 tokens). Contract: "Stage H2" in
`docs/architecture/2026-12-09-phase2c-chat-contract.md`.
- Five write tools in Developer mode (`dev/edits.rs`): `write_file` (new file, or replace a
  whole file, always confirmed), `edit_file` (exact `old_text` first, then a fallback that
  ignores spaces at line ends and indentation; clear errors when not found or found more than
  once), `create_folder`, `move` and `delete` (files and empty folders only; both always
  confirmed). Each call is planned first (paths checked like the read tools, file read through a
  checked handle, diff worked out, nothing written), then decided by the permission engine, then
  applied: paths checked again, the file must still match the plan's SHA-256, the checkpoint is
  written, and only then the change is made through checked handles (`dev/fsops.rs`).
- Approval setting `editApproval` (Settings > Permissions, "Approving changes";
  `settings/editcard.js`): `askEach` (default), `oncePerTask` (the ask card offers "Allow changes
  for this reply"), `allowInFolder` (no card inside the workspace folders). Checked in Rust,
  reset to the default; making it looser needs the same confirm as other raises. Move, delete
  and replacing a whole file always ask. Chat approvals, saved allow rules and "Always for this
  folder" never cover a change; a saved deny does. The Coding profile now grants Write (asked
  each time by default); Chat Only has no write tools at all (`allowed_tools` and the request
  check refuse them).
- Checkpoints (`dev/checkpoints.rs`) in `<data>/checkpoints/<reply id>/`: the content before
  each change or deletion and every step with the SHA-256 it left. Capped at 256 MB and 300
  replies (200 steps each); the oldest are pruned. Undo (`chat_undo`, the reply's "Changes" row
  and each change chip) goes newest first and refuses a step when the file changed since, is
  gone, a later step touched it, or it is outside the workspace folders now. I trigger Undo myself, so the engine doesn't decide it.
- Separate change budget: 20 changes per reply (`MAX_CHANGES_PER_REPLY`) next to the
  profile's lookups; when lookups run out, reads close but changes stay open with a note.
  The run-tool correction now tells the model it can't run tests and should re-read instead.
- UI: diff on the ask card and in the change dialog (`chat/difffmt.js`, `chat/diffview.js`, own
  code, text nodes only), change chips with Undo, the reply's Changes block (Undo all, one collapsed row per file with A/M/D/R, counts and the diff), and
  What was sent lists every change call, its diff and its checkpoint.
- Bench: the runner (test-only) sets `allowInFolder` in its throw-away settings and answers
  Once only when every path is inside the task copy; anything else is denied.
- Open: does the backup include `<data>/checkpoints`? (not decided). Settings card not seen in a
  real window. gemma4/llama not benched with write tools.
- **H2 review fixes:** Edits check the final byte count before expanding replacements, and
  overwrites and edits keep the file's line endings. Approval diffs show newline changes and
  invisible characters and flag cut lines. Settings returns the saved edit approval, and the
  preview bundles the tool profile card. Every checkpoint reserves space before it is written.
  Writes keep their checked handles and file identity. An in-progress checkpoint lets the
  undo command recover a partial write whose bytes match a prefix of the saved intended
  content. If a crash happens before the reply is saved, the checkpoint has the reply ID, but
  Chat has no reply to attach an Undo button to. An undo restore interrupted during its own
  write still needs manual recovery from the saved copy.
  Delete and move verify the source on the mutation handle on Windows. On Linux, inode
  identity is checked immediately before the relative unlink or rename syscall. Other
  processes can still change file contents after hashing or replace the directory entry
  between that identity check and the syscall.

**H1 reliable tool calls (2026-12-10, branch `h1-tools`, since merged).** Results:
`docs/bench/2026-12-10-h1.md` (9B tool 37/40 to 39/40, read-only project 8/10 to 9/10,
answered-without-looking 8 to 0, budget hits 6 to 0; Qwen4 unchanged at its ceiling).
- Every tool call in Developer mode is checked before it runs
  (`chat/service/toolcheck.rs`): unknown tool, bad JSON, missing or wrong-typed arguments get one
  short correction with the right call shape; a write or run tool is told this mode can only
  read. At most 3 corrections per reply (`MAX_CORRECTIONS`), then lookups stop. An identical
  repeated call is not run and the model is told; a second repeat stops lookups. Corrections to
  names the model wasn't offered go as a `user` note starting `[Observatory] ` (the request check
  forbids unoffered names in tool messages). The permission engine still decides every call
  first; a correction never turns a Deny into a run. Recorded as rule `invalidCall` / `repeat`,
  status `corrected` / `repeat`, and a `tools` block in the request record (profile, budget,
  lookups used, corrections, repeats, why lookups stopped).
- Model-family profiles in code (`dev/model_profiles.rs`): qwen35 (thinking on the first
  request only, 8 lookups), qwen4 (off, 10), gemma4 (off, 8), llama (off, 6), generic (off, 8),
  chosen from Ollama's family and name. Per-model overrides in `perModel[model].tools`
  (`profile`, `calling`, `thinking`, `budget`), edited in the "Tool use (Developer mode)" card
  in Settings > Generation (`settings/toolprofile.js`), reset with "Reset tool use"; the options
  reset keeps them. The global "Lookups per reply" is now a ceiling: the budget is the profile's,
  capped by it. If the user turns the model's Think switch on, thinking stays on for every request; with
it off, the profile decides per request. `calling: off` means chat
  mode for that model (there is no text-parsing fallback).
- Lookup budget: a warning when 2 and 1 lookups are left, a plain stop message at the limit; the
  hard caps are unchanged.
- Tool guidance rewritten in our own words (`chat/service/request.rs`, `developer_lines`);
  fixed prompt 1,469 to 1,617 tokens.
- Bench: results default to a folder outside the repository (env
  `OBSERVATORY_BENCH_RESULTS` or `--results`; warns if inside the repo); `--obs-tools` passes
  tool overrides; `compare.py` adds a tool-use table.
- Open: Qwen3.5 9B with thinking on every request puts its answer in the thinking channel and
  leaves the reply empty (4/40); a rescue (use the thinking text when the reply is empty) is a
  possible follow-up. gemma4/llama profiles not benched. UI card not seen in a window.

**H0 Observatory Bench (2026-12-10, merged, tag `milestone/rev-h0`).** **The pilot's raw results (captures, transcripts, report.md) were lost** when the lead removed the agent's worktree (they were gitignored inside it); the committed summary `docs/bench/2026-12-10-pilot.md` is intact. Rule from now on: bench runs write raw results outside any worktree (H1 sets a default outside the repository), and nothing is removed until gitignored outputs are moved. Measures Observatory's
agent harness against OpenCode 2.4.5 and Claude Code 2.1.337 on the same local models
(Qwen4-35B-A3B and Qwen3.5 9B, fixed 32k context). How to run, confinement and
licences: `docs/bench/README.md`; first results: `docs/bench/2026-12-10-pilot.md`.
- Runner: test-only module `app/src-tauri/src/bench/` (ignored test `bench::bench_task_from_env`,
  driven by `OBSERVATORY_BENCH_SPEC`), the app's real turn loop with a throw-away data folder.
  Orchestrator `bench/bench.py` (stdlib Python): suites, scoring, Job Objects, netstat watch,
  the capture tap (a loopback proxy in front of Ollama; every request and reply saved per
  task), failure reasons, transcripts, `--repeat N`. `bench/compare.py` diffs two runs. Never
  run by `scripts/check.ps1` or CI.
- Codex 0.174.0 is left out: its sandbox doesn't stop reads outside the task folder and it has
  no command allow-list. OpenCode needs each task copy to be its own git repo (else its project
  is this repo).
- Reference harnesses (OpenCode, Claude Code, Codex) are run locally with their own isolated,
  temporary configs. Captures stay local and are never committed; committed text describes
  other harnesses in our own words, and Observatory's prompts are its own writing.
- Pilot (1 h 53 min): Observatory 20/20 tool and 5/5 read-only project on Qwen4 but 0 on
  write/coding tasks (no write or run tools yet); on the 9B it calls non-existent tools (20
  `unknown_tool`) and sometimes answers without looking. Observatory sends `think: false`; the
  others let the model think. Next: H1 onwards report before/after with `bench/compare.py`.

**S10 Monitor while chatting (2026-12-10, branch `s10-monitor`, since merged).** This follows 0.2.0. Commits: `cbd1322` (core: pop-out window, its capability, the strip
switch) and the next commit on the branch (page, tests, docs). Shapes: contract doc, "Stage S10".
- **Settings › Generation** shows "About <model>" under the context limit: the Model tab's
  facts (same labels, `aboutRows`), LOCAL's plan ceiling, "Fits on the graphics card
  (estimate)" and a "How is this estimated?" disclosure. The context note warns plainly when the
  value goes past the estimate (`chat/fit.js`'s formula, worked backwards in
  `settings/genfactsfmt.js`). Edge states: Ollama off, no models, none chosen, details failed,
  still reading, no GPU reading, unknown values ("unknown", muted).
- **Monitor strip on Chat** (Settings › Interface, default Off, Reset; Ctrl+K): GPU %, VRAM,
  loaded model(s), tok/s (live estimate while writing, Ollama's figure after). Same telemetry
  event as the Monitor, and one shared `/api/ps` poll (`pages/loadedsource.js`) for the strip
  and the Loaded models card. Not a live region; nothing animates; forced-colors styles.
- **Pop-out Monitor** (Interface card, the Monitor page's "Pop out" button, the strip, Ctrl+K):
  window `monitor` on `index.html?view=monitor`, its own capability
  (`capabilities/monitor-window.json`, 8 grants, enforced by a security test), worker CSP hook,
  Keep on top, size and position remembered (restored only when still on a screen), closes with
  the main window. Telemetry now also runs while only the pop-out can be seen.
- **Not built:** the tray mode (a later stage; it would need the tray feature and a menu, and
  probably the pop-out as its window).
- Screenshots (browser preview, headless Edge with a fresh profile):
  `docs/review/2026-12-09/s10-shots/`.

**S10 NOT TESTED** (no app window may be opened here): the real pop-out window at all
(creation, Keep on top, the saved place on one or several screens and at other display
scaling, closing with the main window, the telemetry pause with only the pop-out visible,
`emitTo` reaching it, the capability refusing other commands at runtime: only the static test);
WebKitGTK on Linux beyond CI compiling it; speed figures from a real Ollama; a screen reader;
Windows contrast themes for real (forced-colors styles checked by reading only). The pop-out
can hear app-wide events (`local-ai`, updates) like any window with `core:event:allow-listen`;
it shows none of them.

**S9 Linux version (2026-12-10, merged into `phase0-tauri-spike`, tag `milestone/rev-s9`).** A `.deb` and an
`.AppImage` for x86_64 Linux, built by CI's new Linux job (Ubuntu 22.04); Windows behaves as
before. Commits: `5faacb9` (CI job, 8.3-path test fix), `d7915f1` (core: process groups),
`ffac440` (logs: `~`), `f93b426` (files, xdg-open), `c35798e` (GTK confirmation), `3176440`
(Local AI, Developer mode), `bdb25ca` (updates, page wording), `2b5e01e`, `357cbfa` (docs,
release script), `2703391` (Developer mode ported to Linux paths), `30a9aeb` (a "/" path
panic, previews on WebKitGTK, self-test window on xvfb), `95b4fff` (CI test fixes). **CI run
48343272161 (commit `95b4fff`) is green on both jobs**; its artifact
`observatory-linux-x86_64` holds `deb/Observatory_0.1.0_amd64.deb` (9,349,156 bytes; package
`observatory`, `/usr/bin/observatory-app`, depends on `libwebkit2gtk-4.1-0` and `libgtk-3-0`,
no maintainer scripts), `appimage/Observatory_0.1.0_amd64.AppImage` (89,008,632 bytes) and
`SHA256SUMS-linux.txt`. Release steps: `docs/RELEASING.md` section 14; tester's guide:
`docs/LINUX-TESTING.md`.

**S9 review fixes (same branch).** Commits `2a96878` (items 3-6), `dd5ddba` (release script),
`c8b1e49` (licences, docs), `2995470` (system-library list as CI found it; the chat self-test
now waits for the new chat instead of reading the seeded list early). **CI run 48357778063
(commit `2995470`) is green on both jobs**; the local gate passed. Checked in the artifact:
the AppImage and the .deb ship the Linux crate lists and `THIRD-PARTY-SYSTEM-LIBRARIES.md` in
`usr/lib/Observatory/`, and `system-libraries-linux.txt` lists 130 binary packages from 95
source packages with versions. (1) Licences: `update-third-party.ps1` now writes the lists
for both targets (`-Target all|windows|linux`); Windows' files are byte-for-byte unchanged, and
`THIRD-PARTY-NOTICES-linux.md` / `THIRD-PARTY-LICENSES-linux.txt` (328 crates, 45 texts) are
shipped on Linux under the usual names (`tauri.linux.conf.json` swaps the resources; a release
test applies the overlay as Tauri does). `THIRD-PARTY-SYSTEM-LIBRARIES-linux.md` (shipped as
`THIRD-PARTY-SYSTEM-LIBRARIES.md`) lists the ~94 Ubuntu 22.04 source packages whose libraries
the AppImage carries, their licences and where to get the source; it is generated and checked
by `scripts/linux-system-libraries.py` in CI's Linux job (dpkg's file lists → binary →
source package; licences from the script's table), which also writes the exact versions to
`system-libraries-linux.txt` in the artifact. Both CI jobs and the gate check the crate lists
for drift. (2) Updates: `publish-release.ps1 -LinuxDir` signs the AppImage on the release machine
(`cargo tauri signer sign --app-version`, key only through `TAURI_SIGNING_PRIVATE_KEY_PATH` /
`_PASSWORD`; `TAURI_SIGNING_PRIVATE_KEY` is cleared for that call), checks the signature is
minisign and by the installer's key, and adds `linux-x86_64` to `latest.json`; it also finds the
packages inside the artifact's `deb/` and `appimage/` folders (it looked only at the top before,
so `-LinuxDir` on a real `gh run download` folder would have stopped) and publishes
`system-libraries-linux.txt`. A Linux test proves a signed Linux entry is only announced: no
download, no install, only `latest.json` fetched, in every mode. CI never has the key (the dry
run test checks the workflow). (3) Developer mode's "up" from a folder compares names
case-sensitively on Linux. (4) A Linux listing skips an entry that vanishes or whose metadata
fails, as Windows does (test with a hook between reading the names and their metadata).
(5) Linux refuses `local_ai_allow_unsigned` with a plain error and no dialog, and through
Settings; "Stop local AI when Observatory closes" is reported as fixed (`localAi.fixed` in the
settings payload carries the reason; the page shows "Always on" and that reason).
(6) Before the `/proc/self/fd` start, a file that isn't an ELF program (a script wrapper, say)
is refused in plain words; Linux test with a `#!/bin/sh` wrapper, an empty and a short file.

Per area, what Linux does differently:
- **Started programs** (`observatory_core::child`): each leads its own process group and gets
  `PR_SET_PDEATHSIG` = SIGKILL, set from one long-lived spawner thread (the signal follows the
  *thread* that forked). Stop = SIGTERM to the group, half the wait, then SIGKILL; exits are
  checked with `waitid(WNOWAIT)` so the group id can't be reused before the reap. A tree can't
  be released (`OwnedTree::CAN_RELEASE` false), so **"Stop local AI when Observatory closes" is
  fixed on Linux**: an Ollama Observatory started always stops with it (Settings shows
  "Always on" with the reason; `local_ai::FIXED_SWITCHES`). Linux tests prove clean-up after stop, drop, a SIGTERM-ignoring child and a crash.
  `libc` 0.2.191 (already locked) is a Linux-only dependency of core and app.
- **GPU**: NVIDIA only, through `nvidia-smi` as before; with none the Monitor and the setup say
  so (no AMD or Intel readings). The fake-tool tests run on Linux too.
- **Paths and logs**: data in `~/.local/share/com.zead.observatory` (Tauri's app data dir). D19
  redaction aliases `$HOME` as `~` (and accepts Unix roots); the export header says so;
  `errorfmt.js` shortens `/home/<name>` and `/root` to `~`.
- **Files** (`win_fs.rs`): `O_NOFOLLOW|O_NONBLOCK|O_NOCTTY|O_CLOEXEC`, a link re-opened with
  `O_PATH` to be reported, `fstat`, the real path from `/proc/self/fd/N`, listing through the
  open folder; hidden = dot-names, FIFOs, sockets and devices count as system items; network
  folders from the mount table's file system type; free space from `statvfs`. Chats' store
  already fsyncs the folder after a rename on Unix. The data lock is `File::try_lock` (flock on
  Linux). The backup folder picker takes full Linux paths.
- **Links**: `/usr/bin/xdg-open` (else `/bin/xdg-open`) by absolute path, no shell, one argument;
  in the AppImage its library variables are removed first.
- **Confirmations** (`permissions/confirm.rs`): the dialog plugin's backend is rfd 0.18 with
  **gtk3** (tauri-plugin-dialog's default feature). rfd's GTK message dialog answers `Ok` or
  `Cancel` for custom buttons, so the Windows mapping would have declined everything. Linux
  builds its own modal `gtk::MessageDialog` on the main thread (`gtk` 0.19.0, already locked):
  Cancel first and focused, only the action button (response 1) confirms; closing it declines.
  No GTK on the main thread → Unavailable → declined. A Linux test runs every raise through the
  permission engine with no display and checks nothing was applied. The folder picker still uses
  the plugin (GTK file chooser); not testable headless.
- **Local AI**: `ollama` in `/usr/local/bin`, `/usr/bin`, then absolute `PATH` entries. Before a
  start the **ownership check** (`trust::check_ollama_owner`, on the open file): absolute path,
  regular file, owned by root or this user, not group- or world-writable; the program then runs
  through `/proc/self/fd/N`, so what was checked is what runs (argv[0] stays the real path).
  "Allow an unsigned Ollama" doesn't apply: hidden, and refused with a plain error (no dialog)
  if asked for anyway; Settings explains the check. A file that isn't an ELF program is refused
  before the start. An
  Ollama already answering (usually the `ollama` systemd service) is "started outside": Off
  unloads models and says `systemctl stop ollama` (may ask for a password); Observatory never
  runs it. The models folder follows the service's unit and drop-ins (`User=`,
  `Environment=OLLAMA_MODELS`; an `EnvironmentFile` is never read and makes it "unknown"):
  `/usr/share/ollama/.ollama/models`, the unit's folder, or "can't tell"; when Observatory
  started its own Ollama, `OLLAMA_MODELS` or `~/.ollama/models`. Free space via `statvfs`.
  **No one-click install**: the setup shows `curl -fsSL https://ollama.com/install.sh | sh` with
  Copy, the link `https://ollama.com/download/linux` and a password note; never runs it.
- **Developer mode** (`dev/policy.rs`): the same rules in Linux's spelling. A full path starts
  with `/`; names keep their case (`/a/Proj` is not `/a/proj`, also for stored folders, restore
  diffs, confirmation bindings and the turn's folder list); `.`/`..` are resolved by their text
  and every part is still checked for links; only `/` separates. Refused: `/`, `$HOME` and
  anything holding it (`/home` when `HOME` is unknown), the system folders (`/bin`, `/boot`,
  `/dev`, `/etc`, `/lib*`, `/opt`, `/proc`, `/root`, `/run`, `/sbin`, `/snap`, `/sys`, `/tmp`,
  `/usr`, `/var`) and `~/.config`, `~/.local`, `~/.cache`, `~/.var`, `~/snap`, drive folders
  (`/mnt`, `/mnt/<drive>`, `/media`, `/media/<you>/<drive>`), network file systems (mount
  table), any dot-named part, links, the secret names as on Windows. Dot-named files and folders
  are hidden items (never listed or read). Stream, device and trailing-dot rules are
  Windows-only; the `~digit` short-name refusal stays on both. The skills store's "inside the
  skills folder" check also uses `/` on Linux. Tests: the Developer-mode suite now runs on
  Linux, with Linux twins for the Windows-spelling tests.
- **Updates**: a check only says a newer version exists; the page opens
  `https://github.com/Zeadows/Observatory-releases/releases/latest`. The service and the
  plugin source both refuse downloads; `download` mode only checks. A `latest.json` without a
  Linux entry is "no update" (the plugin looks for the entry before comparing versions).
  A release made with `-LinuxDir` lists `linux-x86_64` (the AppImage signed with the updater
  key), so Linux copies are told about it; they still never download or install it.
- **Page**: `startup_status.platform` → `js/platform.js` (`isLinux()`), set before any page
  starts; Windows until the core says otherwise. (The LOCAL import that used this was removed
  in Polish C.) Settings search and chat find already feature-detect the CSS Highlight API.
- **HTML previews**: WebKitGTK spells the custom scheme `preview://localhost` (WebView2:
  `http://preview.localhost`). `preview::service::ORIGIN` follows the platform, and on Linux
  `main.rs` rewrites only the app policy's `frame-src` to it at start-up
  (`app_csp_for_this_webview`, tested); the preview's own policy already allowed
  `tauri://localhost` as a framer.
- **Self-tests on Linux** (`scripts/linux-selftest.sh`, CI): WebKitGTK treats the page of a
  never-shown window as hidden, so the page paused and never reported. The script runs under
  `xvfb-run` and sets `OBSERVATORY_SELFTEST_SHOW_ON_VIRTUAL_DISPLAY=1`, which (Linux only)
  shows the window on that virtual display. On a time-out the self-test prints its own
  temporary, redacted log.
- **Packages**: `tauri.linux.conf.json` (targets deb and appimage, `mkdir -p gen/ui` as the
  before-build command). No remove script touches user data; uninstalling keeps
  `~/.local/share/com.zead.observatory`. NSIS is Windows only.
  `scripts/publish-release.ps1 -LinuxDir <folder>` adds both packages to the release and to
  `SHA256SUMS.txt`, signs the AppImage for the update notice and publishes the system-library
  versions (tested by `test-publish-release.ps1`). Licences: see the review fixes above.

**Known Linux limits:** no auto-update install; no one-click Ollama install; "Stop on close"
can't be turned off; NVIDIA-only GPU readings; Windows-only tests are cfg-gated (S8b's
signature and installer tests, the Windows-spelling path tests, the release-of-a-tree tests),
each with Linux equivalents where the behaviour exists. The AppImage carries GPL-licensed
files besides the LGPL ones: `libjbig0` (jbigkit, GPL-2.0-or-later, pulled in by libtiff) and
the `Dazzle-1.0` type data (libdazzle, GPL-3.0-or-later), plus GPL-or-other dual licences; see
`THIRD-PARTY-SYSTEM-LIBRARIES-linux.md` (I still need to decide whether to keep them).

**NOT TESTED** (no Linux desktop here; CI is headless):
- the real window on a Linux desktop (layout, fonts, WebKitGTK rendering, CSP and the pdf.js
  and Markdown workers beyond what the headless self-tests exercise);
- the GTK confirmation dialog shown and answered by a person (only the no-display path and the
  answer mapping are tested), and the GTK folder picker;
- `xdg-open` opening a browser; the AppImage on another distribution; installing and removing
  the `.deb` (`apt install` / `apt remove`) and that removal keeps the data;
- a real Ollama on Linux: the systemd service, `systemctl`, the ownership check against the
  installed `/usr/local/bin/ollama`, the service's models folder, a real download;
- `statvfs` and the mount-table network check on real network mounts (NFS, SMB);
- the update check against the real GitHub release; signing a real AppImage with my
  key (the CLI call was tried with a throwaway key; the release-script test uses a stand-in);
- Wayland (CI used X11 under xvfb);
- Developer mode on a real Linux desktop (CI ran its tests and the chat self-test's lookup in
  a folder under the runner's home), and HTML previews seen by a person (the chat self-test
  checked the frame's isolation on `preview://localhost`).

**S8b one-click Ollama install, signature checks and signed updates (2026-12-09; merged as
`bb92712`, tag `milestone/rev-s8b`, pushed).** Commits: `543d554` (core
Authenticode check), `e1215c5` (Local AI install and the On gate), `0853a75` (updates through
`tauri-plugin-updater`), `c8a406a` (rustfmt), `4a7f9f8` (UI), `398b4db` (release script), then
docs. Contract: "Stage S8b" in `docs/architecture/2026-12-09-phase2c-chat-contract.md`; release
steps: `docs/RELEASING.md` section 13.
- **Signature check** (`crates/observatory-core/src/signature.rs`): WinVerifyTrust with cached
  revocation data only (no network), then the leaf signer's subject O and CN, both pinned to
  "Ollama Inc." (`OLLAMA`); the issuer is not pinned. The file is opened deny-write and the same
  handle is held until the program has started, so it can't be swapped after the check.
  Reasons in plain words: no signature, changed after signing, signed by someone else, not
  trusted. A real installed `ollama.exe` passes (ignored test
  `installed_ollama_passes_the_pin`, run by hand: O and CN "Ollama Inc.").
- **Local AI On** checks `ollama.exe` before starting it (supervisor gate). Refused → `failed`
  with the reason. New Advanced switch **Settings › General › Local AI › Allow an unsigned
  Ollama** (default Off, Reset); On is a raise through the permission engine's native
  confirmation (`RaiseAction::AllowUnsignedOllama`); `settings_save` refuses it. It lets only an
  *unsigned* exe through, never a wrong publisher or a changed file.
- **Install Ollama for me** (setup, Ollama step; `local_ai/install.rs`): `%SystemRoot%\System32\curl.exe`
  downloads `https://ollama.com/download/OllamaSetup.exe` (HTTPS only, redirects too, 4 GiB cap,
  free-space check) into `<data>\downloads\` with progress and Cancel; the file is checked as
  above, then run *visible* for this user (no elevation, no silent switches) from the locked
  handle; Observatory waits, deletes it, and checks again. The manual "Download Ollama" link
  stays. The button shows only when the core offers it.
- **Updates** (`app/src-tauri/src/updates/`, `js/updates.js`, `js/settings/updatescard.js`):
  `tauri-plugin-updater` 2.10.1, called from Rust only (no `updater:*` permission; a security
  test checks). Endpoint `https://github.com/Zeadows/Observatory-releases/releases/latest/download/latest.json`,
  public key ID `FED2AEFFE05C5DF1`. Setting `updates.mode`: **Check and ask** (default),
  **Check, download and ask to restart**, **Off**; `updates.disclosed`. A check runs 5 s after
  start-up only when not Off *and* I have been told what a check sends (setup's
  Preferences step, or a one-time notice at the top, or choosing in Settings). "Check for updates
  now" works in every mode. The release notes dialog (version, date, notes as text) comes before
  Download and before Restart and update. A check sends one GET with `User-Agent:
  tauri-plugin-updater/2.10.1`; no version, platform, ID or chats (read from the plugin's code;
  the endpoint has no placeholders; a test checks the request head).
- **Installing an update** uses NSIS update mode (`/P /R /UPDATE`): no uninstaller, no "Delete
  app data" box, data folder untouched, Observatory restarts. Our orderly shutdown runs first
  (`orderly_shutdown`, once). Details: RELEASING.md section 13.
- **Release tooling:** `scripts/publish-release.ps1` (dry run by default; `-Build` signs with
  my `TAURI_SIGNING_PRIVATE_KEY_PATH`/`_PASSWORD` through the release-only overlay
  `app/src-tauri/tauri.updater.conf.json`; `-Publish` alone runs `gh release create`).
  `scripts/test-publish-release.ps1` joins the gate. The normal config has no
  `createUpdaterArtifacts`, so keyless builds and the gate work unchanged.
- **New packages:** 36 in `Cargo.lock` (459 → 495; no existing version changed), all
  permissive: tauri-plugin-updater 2.10.1 (Apache-2.0 OR MIT), minisign-verify 0.2.5 (MIT),
  base64 0.22.1, native-tls 0.2.18, rustls-pki-types 1.16.0, dirs 6.0.0, tar 0.4.46, xattr
  1.7.0, osakit 0.3.1, security-framework 3.7.0, security-framework-sys 2.17.0, openssl-probe
  0.2.2, windows-sys 0.60.2, windows-targets 0.53.5 and the eight windows_* 0.53.1 (MIT OR
  Apache-2.0); zeroize 1.9.2 (Apache-2.0 OR MIT); filetime 0.2.30, foreign-types 0.3.2,
  foreign-types-shared 0.1.1, hyper-tls 0.6.0, openssl-macros 0.1.1, vcpkg 0.2.15
  (MIT/Apache-2.0); objc2-osa-kit 0.3.2 (Zlib OR Apache-2.0 OR MIT); cfb 0.7.3, infer 0.19.0,
  schannel 0.1.31, tokio-native-tls 0.3.1, openssl-sys 0.9.118 (MIT); openssl 0.10.82
  (Apache-2.0). The openssl, security-framework, osakit, tar, xattr, dirs and filetime crates
  are for other platforms and not in the Windows build. Shipped crates 247 → 286 (reqwest,
  hyper and friends were locked before but are now compiled in). Third-party files regenerated.
  **RustSec:** the agent had no advisory database offline; the lead checked `Cargo.lock` against
  the RustSec database (cloned 2026-12-09): no vulnerabilities; four "unmaintained" notices (chrono, zbus_names, zvariant, zvariant_derive), none compiled for Windows. windows-sys 0.61.2 (ours) gained the features
  `Win32_Security_Cryptography`, `Win32_Security_Cryptography_Catalog`,
  `Win32_Security_Cryptography_Sip`, `Win32_Security_WinTrust` (no new packages).
- **Review fixes (2026-12-09, verdict "merge after fixes"):**
  1. *Restore no longer turns on "Allow an unsigned Ollama" silently:* a backup with it on is a
     permission raise like the others (listed, native confirmation; without a yes the value in
     use is kept, the backup's other Local AI switches still come back). (The LOCAL import, removed in
     Polish C, couldn't carry it either); `settings_save` already refused it. Tests:
     `restore_treats_allow_unsigned_ollama_as_a_permission`, and the restore end-to-end test
     now includes it.
  2. *No downgrades:* `bundle.windows.allowDowngrades: false`; confirmed in tauri-bundler
     2.11.0's `installer.nsi` that it stops only silent, passive and update installs (manual
     installs can still downgrade after uninstalling). The plugin offers only higher versions.
     Config test plus a `check-installer.ps1` check.
  3. *curl:* path from `GetSystemDirectoryW` (`observatory_core::sysdirs`; new windows-sys
     feature `Win32_System_SystemInformation`, no new package); an empty environment but
     `SystemRoot` (so `CURL_CA_BUNDLE`, `SSL_CERT_*`, the proxy variables, `CURL_HOME`,
     `HOME`/`APPDATA` for `.curlrc` and the rest can't apply); `-q` first. A proxy set only by
     variables is therefore not used: the manual download still works then.
  4. *Size and leftovers:* the growing file is watched and curl stopped past 4 GiB when no
     Content-Length came; leftovers (`OllamaSetup.exe`, `.part`, `.headers`) are deleted at
     start-up (`startup_cleanup`); `downloads` is never in a backup (test) and goes with the data
     folder under "Delete app data".
  5. *Flaky test* `an_ollama_that_answers_after_our_start_ended_is_not_claimed_as_ours`:
     a timing assumption in the test, not S8b. Looped 30 times beside a full parallel test run
     it failed 20 of 30 (our stand-in, the test binary itself, was often still starting one
     50 ms poll after the fake began answering, so it was claimed as ours). With S8b's locked
     open replaced by a plain open it failed 21 of 30: the lock step is not the cause. (Not
     looped on `phase0-tauri-spike` itself: a second checkout is outside this worktree; the
     code path from spawn to the claim is unchanged by S8b.) Fix: the fake starts answering
     only when the stand-in says "ending now" (it waits for the reply, then exits), so the
     answer can't come while ours is still starting and always comes before ours is gone; the
     one step left to timing (reply to exit) gets the production 250 ms poll. After: 0 of 40
     under the same load plus a concurrent release build. No retry added.
- **Choices made by the agent:** the setup shows the update choice as the same three-way list
  as Settings (not a two-way toggle), with what a check sends under it; showing that step counts
  as showing me what is sent. Choosing a mode in Settings also counts. Reset of the mode leaves
  `disclosed` as it is. A download or install that failed keeps the release so it can be tried
  again.
- **Known limits:** the publish script can't check the `.sig` against the public key (no
  minisign verifier in PowerShell; the plugin checks it on every download, and the build makes
  it); the Ollama installer's own window may ask for things Observatory can't see; an installer
  that needs elevation fails with a plain message (Ollama's doesn't today); revocation is not
  checked online; `latest.json` covers Windows x86_64 only; the setup's "OK" on the disclosure
  notice takes effect from the next start (no check right away).
- **NOT TESTED:** the real Ollama installer download and run (stand-ins only: a local plain-HTTP
  test server, allowed in test builds only, and signed Microsoft binaries), a real update from GitHub (stand-in server with a
  throwaway key), a real signed release build with my key, `-Publish`, the NSIS update
  install on a real PC, the real window, a screen reader. Gate (`scripts/check.ps1`, no key) after the review fixes: all passed; 655 Rust tests (7 ignored), 306 UI tests, both self-tests, data-safety 40/0/2, publish-release dry run 36 checks; `check-installer.ps1` passed on a keyless installer build.

**S8a setup wizard and Local AI On/Off (2026-12-09, branch `worktree-agent-a877d8a7137ca8c66`,
since merged; review verdict "merge" after the review fixes below).** Commits: `d5ca9cb` (process
trees in their own Job Object; Ollama pull with progress and cancel), `6a1c34f` (settings keys
`setup`, `localAi`, `sideChat`, `backupReminder`, `lastBackupAt`), `f54a517` (the `local_ai`
module: supervisor, system check, downloads, six commands), `5dfd54b` (backup-time fix, setup
self-test), `37a7a5e` (the UI), `d89bea6` (docs), then the review-fix commits.
- **Setup wizard** (`app/ui/js/setup/`): opens on first launch only (no settings file and no
  chats, `startup_status.first_run`). Existing users get a dismissible "Quick setup available"
  notice; Settings › General has "Run setup again"; `setup: "skip"` hides it for good. Steps:
  Welcome, System check, Ollama, First model, Find your own model, Preferences, Tour, Done.
  Each has Back / Skip step / Next; progress is saved in `setup.step`, so reopening resumes.
- **Local AI On/Off** (`app/src-tauri/src/local_ai/`, button `#local-ai` in the top bar, card
  in Settings › General, step 3 of the setup). On starts `ollama serve` from a verified path
  as a child in its own Job Object, no console window, output to `logs/ollama-serve.log` (never
  pipes, so an Ollama left running at exit keeps working; its warnings reach the app log), waits
  for `/api/version` (30 s timeout). It is "ours" only if our process is still running after
  the answer; if ours ended and another Ollama answers, it is shown as started outside. Off unloads every model, then ends only the tree Observatory
  started. An Ollama started elsewhere is never killed: Off only unloads and says how to quit
  it from its tray icon. States: starting, on, stopping, off, failed (reason + Retry),
  not-installed; each change is emitted as the `local-ai` event and announced once.
  Settings: start on open (default off; Recommended turns it on), stop on close (default on).
- **S8a model list** (`app/ui/js/setup/catalog.js`, `CATALOG_CHECKED = '2026-12-09'`, from
  ollama.com/library on 2026-12-09): qwen3.5:0.8b (1.2 GB), llama3.2:3b (2.0 GB), qwen3.5:2b
  (2.7 GB), qwen3.5:4b (3.3 GB), gemma4:e2b (4.6 GB), qwen3.5:9b (6.6 GB), gemma4:e4b (6.6 GB),
  gemma4:12b (7.7 GB), gpt-oss:20b (14 GB), gemma4:26b (16 GB), qwen3.6:27b (18 GB), gemma4:31b
  (19 GB). Sizes are the default tag's download ("about"). Licence stated only for gpt-oss
  (Apache 2.0, on its page); the others say "Licence: see the model page" with the link. Never a
  cloud or MLX tag (a test checks). The fit logic (`pickTiers` in `setupfmt.js`, judged on the
  whole card) offers three: a 10 GB card gets qwen3.5:4b / **qwen3.5:9b** / gemma4:12b, 16 GB
  gemma4:e2b / gemma4:12b / gpt-oss:20b, 24 GB gemma4:e4b / qwen3.6:27b / gemma4:31b ("light" is
  at most 60% of the recommended pick's size, so it is never the same size; lead, after merge); no NVIDIA
  card gets qwen3.5:0.8b / **qwen3.5:2b** / llama3.2:3b (the `cpu` roles). Balanced is in the
  middle, marked Recommended and pre-selected.
  **Refresh each release:** open each tag's ollama.com/library page; copy the default size and
  context; add or drop tags (keep three per size class; no cloud or MLX tags); state a licence
  only where the page states one; update `CATALOG_CHECKED`; update the tier expectations in
  `app/ui/tests/setup.test.js`; check the First model step in the preview at 800×500
  (`live+setupat=model`). The app never checks sizes online.
- **Outside URLs** are all in `app/ui/js/setup/links.js` and open in the browser. Observatory
  itself made no internet connections until S8b (update checks and the Ollama installer download, above); Ollama downloads, after a labelled click
  ("Download: Ollama will download about 6.6 GB from ollama.com"), with a free-disk check
  (size + 1 GiB) and Cancel.
- **Fixes:** the empty context meter is hidden (`meterShown`); the "no models" banner now
  offers "Get a model…" and "Turn on local AI" instead of a terminal command; the backup time
  is written before the backup copy so the copy matches.
- **Review fixes (2026-12-09):** model list refreshed (above); the First model step shows the
  three cards at once with one Download button (fits 800×500); a pasted name is disk-checked as
  soon as Ollama reports its size and stopped with the reason if it won't fit; the disk check
  uses the folder Ollama really uses (`OLLAMA_MODELS`, else its default; Settings › Usage's
  folder isn't passed to Ollama so it's not used) and names the drive; the running download is
  shared (`js/setup/pulls.js`): the top bar shows it with Cancel, and reopening the setup shows
  it again; the profile list always includes the current profile; running the setup by hand
  keeps `setup: "skip"` unless it is finished; ownership is claimed only while our process
  lives; Ollama's output goes to a file so it survives Observatory closing (stand-in test:
  `an_ollama_left_running_at_exit_outlives_observatory_and_keeps_writing_its_log`, which fails
  with pipes). (S8b replaced the location-only trust with a signature check.)
- **Env-var exception:** detection reads `PATH` and `OLLAMA_MODELS` (to find `ollama.exe` and
  the models drive). Self-tests use `local_ai::selftest_env` with neither.
- **S8b hook:** done in S8b (above).
- **Known limits:** no moving the data folder; "Developer mode" in Preferences means the
  Coding permission profile; other local AI apps are found by install path only;
  `logs/ollama-serve.log` is emptied at each start but not capped while one run lasts; an
  outside Ollama that answers while our own process is still alive (not yet failed) can't be
  told apart without asking Windows who owns the port (not done); the download state lives in
  the page, so after a page reload a running download has no Cancel button until it ends (the
  core still refuses a second one).
- **NOT TESTED:** the real Ollama (start, stop, a real pull), the real window, a screen
  reader, the installer. Tests used a fake Ollama and a stand-in program only.

**2026-12-09: S8a first-run setup merged (tag `milestone/rev-s8a`); S8b then waited for my inputs (since built, above).** S8b (one-click Ollama install via `curl.exe` plus an Authenticode check pinned to
"Ollama Inc." for both the downloaded installer and the `ollama.exe` that On starts; updates via
`tauri-plugin-updater` from a public releases-only repo, check then ask) needs two things from
me first: the update signing key (`cargo tauri signer generate -w
"%USERPROFILE%\.tauri\observatory-updater.key"`, I keep the private key; agents read only
the `.pub`) and the public repo's name (suggested `Zeadows/Observatory-releases`). A Linux build
(.deb/.AppImage) is a later stage: never built or tested on Linux yet. The 0.1.0 installer
predates S8a; a new installer is built with S8b.

**Earlier: 0.1.0 built; waiting for my checks.** Every stage of the
comprehensive review (S1a to S7b) is merged, gated and tagged; see the ledger
`docs/review/2026-12-09/ledger.md` and the final report `docs/review/2026-12-09/12-final-report.md`.
Version 0.1.0 (`9f455ee`): installer `target/release/bundle/nsis/Observatory_0.1.0_x64-setup.exe`
(7,138,655 bytes, SHA-256 `6ce27412c0a59d2cae8bd17412663f019b2ef22e8ff4afa494b1bcbe3e990093`, in
`SHA256SUMS.txt` next to it), notes `docs/releases/v0.1.0.md`. Full gate, installer checks and
GitHub Actions all pass. **Status: ready for my verification, not release-ready.** Next, in
order (final report section 10): `tools/sandbox/prepare-kit.ps1` and the Sandbox checklist, the
real-window checks, screen reader and contrast, the S5 live Ollama check (needs my
approval), `cargo audit` once online, and the real LOCAL import last. The `v0.1.0` tag is not made
or pushed: only I tag and publish releases (RELEASING §7). My open questions: the
D18 and D20 lists in the design notes, and whether to add a way to delete old message versions.

**Earlier: comprehensive review under way.** The programme covers a full review,
repair and enhancement programme (lifecycle/installer, data integrity, providers/agents/security,
performance/observability, UX/competitors, dependencies/architecture). Stage 1 is discovery
only: six read-only reviewers write `docs/review/2026-12-09/01..06-*.md`; the lead then writes
`docs/review/2026-12-09/00-plan.md` and presents it to me BEFORE any substantial change.
My rules for this programme: per-user install kept; no real LOCAL import until
backup/restore/migration tests pass; new crates (e.g. tauri-plugin-single-instance) need
review and my approval; report every requirement as PASS/FAIL/BLOCKED/NOT TESTED
with evidence.

**S1a storage integrity (2026-12-09, merged, tag `milestone/rev-s1a`).**
Request records are now compact (`request.history: {count, fingerprint, listed}` instead of a
copy of every earlier message; "What was sent" rebuilds the list from the chat file, and old
records still show). A synthetic 3,000-message chat is 8.3 MiB and opens in under 0.5 s
(debug). Saves `sync_all` before the rename; start-up removes stale temp files and moves
orphaned upload data aside. Newer-version chats, settings and uploads open read-only and are
never rewritten. Settings accept a BOM, and a damaged or wrong-shape settings file is copied
to `settings.damaged-<time>.json` first. New commands `chats_damaged` and `chat_move_aside`
feed Settings › Data › "Files that need attention"; a failed save sends `save_failed` to the
page. LOCAL v1 encoding is in `crates/observatory-chats/src/local_v1.rs` (D12). Contract:
the "S1a" section of `docs/architecture/2026-12-09-phase2c-chat-contract.md`. Follow-ups: the
system prompt and tool definitions are still stored in every record (linear, not quadratic);
the folder is not fsynced on Windows; the new Settings card has not been looked at in a
real window.

**2026-12-09: Stage S1b (lifecycle and paths) merged (tag `milestone/rev-s1b`).**
Decisions D1, D8 and D13; contract doc section "Stage S1b".
- **One instance (D1).** `tauri-plugin-single-instance = "=2.5.5"` (Apache-2.0 OR MIT, the
  only new crate; Cargo.lock +17 lines, plugin only). Registered first in the builder; a second
  launch unminimises, shows and focuses the running window, then exits
  (`lifecycle/instance.rs`). Never registered in self-test mode. THIRD-PARTY-NOTICES.md
  regenerated (245 crates) from `cargo metadata --filter-platform x86_64-pc-windows-msvc`,
  normal deps of observatory-app.
- **Data lock.** `observatory.lock` in the data folder, held with `File::try_lock` for the
  whole run (`lifecycle/lock.rs`, tested across two processes). If it is taken the app touches
  nothing and shows "Observatory is already using this data folder".
- **Start-up faults** (`lifecycle/startup.rs`, 13 temp-folder tests). Data folder a file /
  unreadable / not creatable, chats a file, settings garbage, logs a file, uploads/skills/exports
  a file: the window shows an error page (fatal) or notices (warnings) through the new
  `startup_status` command and `js/startup.js`. Nothing is ever deleted. Preview flags:
  `?startfatal`, `?startinuse`, `?startwarn`.
- **Paths (D13).** `src/paths.rs` (`AppPaths`) is the one place that names folders; a test fails
  if another module builds them. The models folder and the LOCAL folder moved from
  localStorage into settings.json (`modelsFolder`, `localDataFolder`, "" = default); old
  localStorage values move once (`js/settings/migrate.js`) and are then removed.
- **Shutdown** (`lifecycle/shutdown.rs`). On exit: stop every reply (partial text saved as
  stopped, waits up to 3 s), stop the side chat, stop telemetry and nvidia-smi, log one summary
  line. A panic hook writes to the log (or `%TEMP%\Observatory\logs` before the log opens).
- **Telemetry while hidden.** Hidden or minimised main window pauses the sampler and ends
  nvidia-smi; showing it resumes both (`Sampler::pause/resume`, `GpuMonitor::pause/resume`).
- **Self-tests.** The plain self-test now also runs in a fresh temp folder with the fake
  Ollama (it never touches real data). New env flag `OBSERVATORY_SELFTEST_HIDDEN_IDLE=1`
  pauses telemetry before the idle measurement, as for a hidden window.
- **Idle CPU** (30 s idle, share of one core, process tree): before S1b chat self-test 0.89 %
  (a second run 2.13 %); after, chat self-test 0.73 % shown / 0.47 % paused; plain self-test
  9.98 % shown (Monitor drawing) / 2.28 % paused. Single runs, WebView noise is large.
- **My real-session checks:** double-launch focus in a real session,
  pausing on a real minimise/restore, and the fatal error page in a real window.

**2026-12-09: Stage S7a (documentation, design notes, egui retirement) built in a worktree,
since merged.** Plan section 7, Wave 5; D18, D20, D7. No new crates or npm packages.
- **New docs:** `docs/ARCHITECTURE.md` (crates, process, webview and bridge, data folder,
  chat format, permissions, provider, event log and logs, self-tests, gate, installer),
  `docs/ADDING-A-COMMAND.md` (the eleven steps, checked against `chat_version_switch`),
  `docs/architecture/2026-12-09-d18-search-design.md` (web search: provider-neutral
  `SearchBackend`, SearXNG first, off by default, resolve-check-pin against SSRF and DNS
  rebinding, untrusted content, no tool escalation, "What was sent", settings, tests, 8 open
  questions) and `docs/architecture/2026-12-09-d20-mcp-design.md` (local MCP: per-server and
  per-tool approval, hashed executables, cleared environment, job objects, time limits and
  cancel, capability mapping, D19 logging, tests, 7 open questions). Design only: nothing
  built.
- **egui retired** (`docs/architecture/2026-12-09-egui-retirement.md`, "Outcome"). Stage 2
  moved the core's 30 tests to `crates/observatory-core/tests/` (core 13 → 43 tests); stage 3
  made the root `Cargo.toml` a virtual workspace and deleted `src/` and `tests/` (23 egui-only
  tests dropped). Tag `rollback/pre-egui-removal` is the last commit with the egui crate.
  Rust tests 602 → 579 listed (574 passed, 5 ignored). `Cargo.lock` 655 → 459 packages (lock
  refreshed with `cargo update --workspace --offline`, no version changed). Shipped list 248 →
  247 crates (`libm` left; it came in only through a feature the egui crate unified).
  `release_tests.rs` now checks every workspace member read from the manifest. CI and
  `check.ps1` needed no change. **Note:** the retirement plan gated stage 3 on my
  acceptance of the Tauri Monitor in the real window; it was done on the lead's
  decision for the release stage and is one revertible commit.
- **RELEASING.md** corrected: the version test now covers every workspace member; the virtual
  root needs `-p observatory-app`; the offline-installer checksum step (`checksums.ps1`
  replaces `SHA256SUMS.txt`, so the second line is added by hand).
- **Open for me:** D18 questions (SearXNG only, plain HTTP to a home SearXNG, a paid
  search API with a key, "always allow" for hosts, a web default profile, proxies, `web_fetch`
  at all, the strict web-then-read rule) and D20 questions (Read and Network tools only at
  first, per-tool allow, scripts and package runners, secrets in the environment, `rmcp` or
  hand-written, real isolation later, remote servers).

**2026-12-09: Stage S6a (performance and history) built in a worktree, since merged.**
Report 04 F2/R2 and the branching item; contract doc section "Stage S6a". No new crates or npm
packages. Branch `worktree-agent-afa1351f5d0464c6e`; phase0-tauri-spike (with S6b) merged into it
in `4a6ef9c` with no conflicts.
- **Chat index** (`crates/observatory-chats/src/index.rs`). `<data>/chat-index.json` keeps each
  chat's list row with its file's size and modified time; a list reads only the folder's
  metadata and re-reads changed, new or "racy" (changed within 2 s of indexing) files. It is a
  cache: atomic write, FNV-1a checksum, rebuilt when missing, damaged, stale or newer; a newer
  version's index is never overwritten; read-only and damaged chats behave as before; the
  start-up sweep cleans its temp file; saved at most every 30 s and at exit (`flush_index` in
  `lifecycle/shutdown.rs`). Searches can be overtaken (an overtaken one returns nothing).
- **Versions (branching)** (`branches.rs`). `messages` stays the conversation shown; versions
  not shown live under the new top-level key `branches: [{ parent, message }]`. Editing any of
  your messages or regenerating moves the old tail into `branches`; `chat_version_switch` swaps
  it back (refused while busy and for read-only chats; `updatedAt` does not move). Why this is
  compatible: no versions = no key, so every existing chat reads and saves byte for byte as
  before (tested); LOCAL v1 keeps unknown keys and only ever sees `messages`, a normal linear
  chat; exports, "What was sent", request records and summaries all keep working on
  `messages`, so nothing that reads a chat had to learn about versions. No migration.
  Summaries apply only while their messages are shown. Trash, restore and backups move whole
  files. Smart import (D11) compares LOCAL with every version, so switching versions here never
  makes LOCAL's copy look new, and an old version is never imported twice; files of hidden
  versions come along in a copy. Why: duplicates are worse than a missed import, and my
  history is all kept either way.
- **UI.** Virtualised chat list (`chat/list.js`, `virtualfmt.js`): only rows near the view are
  drawn; list roles with set size and position, one tab stop, Arrow/Home/End/Page keys, F2,
  Delete; scroll and focus kept across updates. Windowed messages (`chat/view.js`,
  `msgwindow.js`) in chats over 60 messages: same-height placeholders, drawn in full within
  1600 px of the view; scroll-to-bottom, follow, find, copy/edit/regenerate, summaries,
  excluded markers and the read-files link rule keep working. Find counts matches in
  placeholders from the stored text (`findfmt.messagePieces`) and draws the one you go to. A
  `‹ 2 / 3 ›` control on messages with versions (`versionfmt.js`). New styles only in
  `css/virtual.css`.
- **With S6b (after the merge).** Spoken through S6b's `announce` (polite, keyed so a quick run
  keeps only the newest): "Showing version 2 of 3." after a switch; the chat-list search count
  once per new search ("3 results in your chats." / "No chats match …"); the find counter when
  you type or step (its own `aria-live` is gone, and the quiet re-counts while a reply streams
  are not spoken). Chat error cards now use `plainError` and S6b's "Show details" disclosure
  for a cut error (`errorview.syncErrorDetails`).
- **Review fixes (verdict "merge after fixes"; no way to lose data was found).**
  - *Growth cap.* Every chat save goes through `chat_text_to_save` (store.rs): a save that
    would pass the 32 MiB read limit is refused with `ChatError::TooLarge` and nothing is
    written ("This chat is too large to keep more versions: it would be N MB, over the 32 MB
    limit for one chat. Start a new chat to carry on. Nothing in this chat was changed.";
    "…to save more…" when the chat has no versions). `insert_new` (imports) refuses too.
    **Deleting versions is not built:** it would be the first way to delete part of a chat, so
    I need to confirm deletion and decide whether files go to the trash. Until then the
    answer is a new chat.
  - *Hidden old reply.* A regenerate that never produced a reply (the app closed mid-way) left
    the old reply as a child of the last message with nothing shown in its place.
    `Chat::hidden_after_end` lists it; `versions.end = { after, ids }` carries it to the page,
    which shows "Show the earlier reply" beside "Get a reply"; the switch brings it back.
    Chosen over restoring it on its own because it writes nothing until you ask.
  - *Damaged `branches`.* A value that is not a list no longer locks the chat: the next edit,
    regenerate or switch moves it untouched to `branchesDamaged` (`branchesDamaged2`, … if
    taken) and carries on. `chat_get` adds `versionsNotice` (one line, shown at the top of the
    chat) while the value is unread and after it was set aside.
  - *Placeholders and screen readers.* No longer `aria-hidden`: each has a label ("Message 12,
    from you, not loaded yet. Move here to load it.") and `tabindex=-1`; focusing one draws it
    and moves the focus onto the message.
  - *Observer leak.* `ChatView.dispose()` disconnects the windowing observer; the page's view
    cache (`ViewCache` in pages/chat.js) calls it whenever a view is dropped, replaced or cleared.
  - Selectors and the TODO(S6b) announcement were already done after the merge (above).
- **Also fixed (shared file, separate commit):** `shell.js` hid every `[data-page]`, which
  includes `.content`, so after the first page change the whole content area got `hidden`
  (present since Phase 2c). It now hides only `.page[data-page]`, and so do `monitor.js` (fixed
  after the merge) and `settings.js` (fixed by S6b); a test keeps loose lookups out. The preview
  mock padded ids with `a`, a hex digit, so ids collided above ~160 items; now zero-padded.
- **Measurements.** Rust (release, 2,001 chats, 107 MB in all; the one 3,000-message chat is
  10.1 MiB, under the 32 MiB read limit, and every list counted all 2,001 rows. List =
  `chats_list` with no query): before ~613 ms and 342 MiB peak on every list; after, first list
  without an index 619–825 ms / 47–48 MiB, then 2.7–3.0 ms warm and 12–19 ms / 8 MiB in a new
  process with the saved index (639 KB). Re-run after the review on the merged branch: 619 ms
  cold, 3.0 / 2.7 ms warm, 18.8 ms in a new process, rows=2001 each time. Search still reads every file: 513–677 ms, but 48 MiB peak
  instead of 342. UI (headless Edge, preview bundle with the mock; measured before the mock's
  id fix, so 2,000 requested = 1,885 listed; after the fix 2,008 list with 822 list nodes and a
  68 ms re-render):

  | Case | Before | After |
  |---|---|---|
  | 1,885 chats: list nodes / re-render | 45,246 / 372 ms | 800 / 63 ms |
  | 1,885 chats: page nodes, JS heap | 102,918, 4.7 MiB | 5,574, 3.6 MiB |
  | 19,885 chats: list nodes / re-render | did not finish in 10 min (renderer at 1.8 GB, stalled); report 04 measured a 2,988 ms re-render and 477k nodes at 20,000 | 800 / 1,336 ms (mostly the mock sorting 20,000 chats) |
  | 3,000-message chat: open | 1,424 ms, 109,507 nodes in the chat | 75 ms, 3,282 nodes (8 drawn in full) |
  | 3,000-message chat: page nodes, JS heap | 179,646, 11.9 MiB | 8,198, 9.5 MiB |
- **Tests.** Crate: index, branches and size-cap tests (93 pass in observatory-chats, including
  the damaged-`branches` set-aside, the version after the end, and a save over the cap refused
  with the file unchanged). App: `chat/service/s6a_tests.rs` (11: edit earlier question,
  switching keeps "What was sent" right, repeated regenerate, editing within a version,
  summaries, trash/restore byte for byte, LOCAL v1 export of the shown path, refusals,
  no-versions chats unchanged, the unfinished regenerate's reply offered and restored, damaged
  versions set aside with a notice while editing still works), two smart import tests, the
  self-test seed test. JS: `tests/history.test.js` (24). Chat self-test
  (`js/selftest-history.js`, `diag/selftest_history.rs`): 124 chats and an 80-turn chat; list
  roles, one tab stop, End/ArrowUp/Home; the long chat windowed and at the end; find far up
  counts and draws the match; regenerate "2 / 2", switch "1 / 2", edit an earlier question
  "2 / 2"; the file keeps the versions and decodes as LOCAL v1.
- **Known limits.** Search still reads every chat file (the index holds no text). Placeholder
  heights are estimates until drawn, so the scrollbar can shift a little while scrolling a long
  chat (browser scroll anchoring keeps the view still). "Jump to message" exists only through
  find and the version switch. Versions can't be deleted yet (see the growth cap above).
- **NOT TESTED.** Anything that needs a visible window: real scrolling feel, the self-test's
  scroll checks run in a hidden WebView; a real screen reader; very slow disks or FAT/network
  drives for the index's racy rule (unit-tested only); the real LOCAL app opening a chat with
  `branches` (the LOCAL v1 encoder keeps the key and tests decode it; LOCAL itself not run).
- **Shared files touched** (S6b is merged in): `main.rs`, `build.rs`, `capabilities/default.json`,
  `lifecycle/shutdown.rs`, `data/smart_import.rs`, `ui/index.html` (one stylesheet link),
  `preview/mock.js`, `preview/bundle.py`, `js/shell.js`, `js/selftest.js`, `js/pages/monitor.js`
  (one selector), `telemetry/bridge.rs`, `diag/selftest.rs`, `diag/mod.rs`.

**2026-12-09: Stage S5 (context and inference reliability) built in a worktree, since merged.**
Decisions D15, D16, D21; evidence 09-d14; contract doc section "Stage S5". No new crates.
- **S2b merged in** (phase0-tauri-spike at milestone/rev-s2b). Both sides kept: `Round` has
  `retries` and `permissions`; send, edit, regenerate and the estimate resolve the model then
  apply the chat's profile (`with_profile`); the fake Ollama in the chat self-test answers the
  S5 cases first (overflow, one 503, summary), then S2b's load_skill → read_file → answer.
  Permission decisions also go to the event log (`permission_decision`: decision, tool,
  profile, rule; no paths or content). The side chat now goes through `InferenceProvider` too.
- **Chat self-test time**: the page reports after ~10.5 s (Monitor data ~2 s, side chat and
  preview isolation ~5.5 s incl. a deliberate 1.5 s late-escape wait, S5 steps ~2 s incl. the
  real 1 s retry wait). check.ps1's ~22 s for the step adds start-up and the 10 s idle CPU
  measurement, which the 30 s timeout does not count. Timeout kept; check.ps1 now prints the
  page time and its parts (`timings_ms` in the report).
- **Never truncate silently.** Every `/api/chat` sends `truncate: false`; Ollama's 400 "exceeds
  the available context size" becomes a typed `ContextOverflow { needed, available }` with a
  plain message and three actions in the chat (summarise older messages, new chat with a
  summary, increase context in Settings › Generation). Backstop: `possibleTruncation` when
  `prompt_eval_count` is >30 % below the estimate (`ContextPolicy`, code-only setting).
- **Effective context** = num_ctx option → model num_ctx → /api/ps → 4096; never the trained
  length (shown only as "model supports up to").
- **Pre-send estimate** (`chat_estimate`) drives the meter, a warning from 85 % and a hold above
  100 % with "Send anyway". **Manual compaction**: `chat_summarise` (review/edit) →
  `chat_summary_save` (additive `summaries` key; originals untouched) → requests send the summary
  in place of the covered messages → `chat_summary_remove` (Undo; the key goes when empty;
  messages identical, `updatedAt` changes, so the file is not byte-identical).
- **Retries (D16)**: at most 3 attempts (1 s, 2 s, 4 s cap), only before the first byte, for
  not running (connection refused) / 503 / 429; a first-byte timeout is retried **once** per
  turn (`MAX_TIMEOUT_RETRIES`), since each costs a full 120 s: worst case ~241 s, not ~363 s.
  A connection reset is an I/O error and is not retried. Visible "Ollama is busy, retrying
  (2 of 3)…" with Cancel; "Retry" on a failed reply (regenerate, no duplicate question);
  attempts in What was sent.
- **Known behaviour, kept on purpose:** manual "Retry" after a reply that failed during a tool
  round regenerates the whole reply: the model is asked again from the question, so it may
  call tools again (each call goes through the permission engine again). Earlier rounds'
  results are not replayed.
- **Provider (D21)**: `InferenceProvider` trait (local only, cloud refused at construction),
  `OllamaProvider` is the only implementation. The main chat (request body, reply stream,
  summaries, details, context) and the side chat go through it; Settings and the Skills page
  keep the loopback client for model management (commented in their services).
- **Side chat context**: sized by the same effective context as the main chat (was LOCAL's
  8192 guess); a refused side question gets side-chat wording (no summarise/new chat actions).
- **Event log**: `src/events.rs` ring (500, no content) → `diag_events` → Monitor "Recent events"
  card with a kind filter. What was sent gains a measured/estimated timeline.
- **Overlap with S2b** (merge with care): `chat/service/turn.rs` (request building, the post-round
  bookkeeping after `run_turn`'s stream, failure handling; the tool loop itself untouched),
  `chat/service/mod.rs` (`resolve_model` now returns `(Setup, ContextLimits)`, `TurnPlan.limits`),
  `settings/bridge.rs` (`models_unload` records an event), `pages/settings.js` (a listener for
  `observatory:open-setting`).
- **Needs a live check (agents must not contact the real Ollama):** see "S5 live check" under
  Not done yet.

**2026-12-09: Stage S6b (accessibility and interface polish) built in a worktree, since merged.**
Review 05 findings A1–A5, S4, M1–M6, T1, T3, C4; plan section 7 (Wave 4). No new crates or
packages. S6a (chat list, transcript, branching) ran in parallel in another worktree.
- **Focus and contrast.** `:focus-visible` is a solid 2 px outline in `--focus-ring`, 2 px out
  (was a translucent shadow at 1.4:1 light / 2.2:1 dark). `--focus` (the same ring as a
  box-shadow) remains for wrappers such as the message box. New tokens `--focus-ring`,
  `--border-field` (text boxes, selects, the message box: 3:1+) and `--on-bad` (danger button
  text). Light theme darkened: muted `#6f7884`→`#5a6270`, accent/series-1 `#0f8f7f`→`#0a7466`,
  ok `#1f9d55`→`#157a45`, warn `#b7791f`→`#8f5c12`, bad `#c93a3a`→`#b83232`; dark muted
  `#838b97`→`#8f97a3`. `app/ui/tests/contrast.test.js` reads `tokens.css` and checks every
  text pair at 4.5:1 and the ring, field borders and chart lines at 3:1 in both themes, and that
  the two light blocks are identical. Windows contrast themes (`forced-colors`): Highlight
  outlines everywhere, selected tabs/pressed buttons/switches/meters keep system colours (end
  of `app.css`). Reduced motion: every animation and smooth scroll stops (`tokens.css`; jump to
  latest in `pages/chat.js` too). Fit toggle 24 px tall.
- **Announcer** `js/announce.js`: one polite and one assertive `aria-live` region, rate-limited
  (1.5 s / 0.4 s between messages per region, same text dropped for 4 s, keyed messages replace
  their queued older version, at most 3 waiting). Pure texts in `js/announcefmt.js`. Wired:
  reply started / retrying (S5 `retry`) / failed / too long for the context / finished /
  stopped / not saved (`chat/turns.js`, one line), ask cards (`chat/askcard.js`, once per ask),
  every toast (`chat/dialog.js`; toasts and `#status` are no longer live regions), error notes in
  Settings (`settings/ui.js showNote`), import progress by quarters, backup start, restore check,
  the page error banner, and topbar status *changes* (fresh ↔ stale, Ollama up/down) instead of
  every tick. **For S6a and later:** `import { announce } from '../announce.js'`;
  `announce(text, { priority: 'assertive' | 'polite', key })` at milestones only.
- **Monitor layout.** Loaded models sits right under "Now". The page is a size container:
  from 1400 px of page width Loaded models and Recent events form a column beside the cards and
  charts (the cards stretch to Loaded models' height rather than leave a hole); from 2300 px the
  four charts sit in one row; the page stops at 2400 px. Recent events kept; polling unchanged
  (only while shown and visible). Empty chart notes on a chip (no gridline through the words),
  Fit disabled with no readings, the VRAM card says why it is empty, the history error banner
  says what to do and clears itself when history works again.
- **Errors and wording.** `js/errorfmt.js` `plainError` cleans every error the page shows
  (`chat/chatfmt.js errorText` delegates to it): no `(os error N)`, Rust `Os { … }` debug text,
  stack/panic lines or `unwrap` noise; profile folders aliased like the log (D19); a fault in the
  page's own code becomes one plain sentence with a next step. `failedTo(what, err)` builds
  "Couldn't …. <reason>". The bridge's join-failure text is now a plain sentence. Page-start
  failures get a "Reload the window" button. Context is called context, not memory (C4). A test
  fails if page code interpolates a raw error into text. Review fixes: stack lines are matched
  case-sensitively and only in a frame's shape, so "At least one folder…" is kept; Windows'
  `\\?\` long-path prefix is stripped before aliasing. The main message stops at 400
  characters; when it had to cut, the whole cleaned text stays reachable through a "Show
  details" disclosure (`js/errorview.js`, `errorDetails` in `errorfmt.js`) under the window's
  error banner and under Settings error/warning notes. Toasts and chat error cards (S6a's) do
  not have it yet. `cancelAnnouncements()` in `announce.js` also stops a pending region write.
- **Settings search** (`settings/search.js`, filtering in `settings/searchfmt.js`): box over
  the page; matching cards and rows from every tab at once under section headings, words
  highlighted (CSS Custom Highlight API), match counts on tabs, a no-matches card with Clear.
  Ctrl+F or `/` on Settings (Ctrl+F stays Find on Chat), Enter = first match, Esc = clear;
  in the shortcut list and the palette ("Settings: search"). Choosing a tab ends the search
  (a click, or Arrow/Home/End/Enter/Space in the tab strip; Tab, Shift, Ctrl+F do not). Hidden
  cards and rows (hidden themselves or by an ancestor inside the panel) are not matches.
  Fix found on the way: `pages/settings.js` looked its page up with `[data-page="settings"]`,
  which matched `.content` (the shell writes `data-page` there too) when the app started on
  the Settings route; it now uses `.page[data-page="settings"]`. (`pages/chat.js` has the same
  pattern for `data-ready`; left for S6a, harmless today.)
- **Narrow window.** Minimum size kept at 800×500 logical pixels (`tauri.conf.json`): it is
  the smallest size where the chat header, a reply and the composer still fit with the chat
  list folded (Ctrl+B, folded by default below 960 px), and it fits every common screen at
  its usual scaling (1366×768 at 100 %, 1920×1080 at 200 % = 960×540, 2560×1440 at 250 % =
  1024×576). Because it is logical, 200 % scale shows the same 800×500 layout at double
  density (checked headlessly). Settings tabs, as a scrolling row below 900 px, fade at the end.
- **Wording rules** (for every new message):
  1. Say what happened in plain words, then why if known, then what the user can do; put a
     button there when an action exists (Try again, Reload the window, Clear the search, Open
     settings, choose a folder). Say when it retries by itself.
  2. Never show raw error objects, Rust or JS error text, codes, stack lines or internal
     names: pass errors through `plainError` / `errorText` / `failedTo`.
  3. No paths the log would alias: profile folders show as `%USERPROFILE%`, `%APPDATA%`,
     `%LOCALAPPDATA%`, `%TEMP%`. The visible paths I selected (log folder, backup
     folder, What was sent) stay as they are.
  4. "Couldn't …" for failures, "context" for the model's window (never "memory", which means
     RAM or VRAM here), sentence case, no exclamation marks, keys written `Ctrl+F`.
  5. Empty states say why it is empty and what fills it ("No models are loaded. Ollama loads
     one when it is sent a message.").
  6. Screen-reader announcements are milestones, never streamed text.
- **States checked** against inventory 08 (preview bundle, headless Edge screenshots in
  `docs/review/2026-12-09/s6b-shots/`): Monitor starting / collecting / no GPU / stale /
  history error / Loaded models none and error / Recent events empty, filtered-empty and error;
  Chat offline, no models, empty chat, error card, overflow actions, ask card, delete dialog at
  800×500; Settings load failure (banner with Try again), search no-matches, every tab at
  800×500 with Large text; Roadmap. Details in the S6b report.
- **My checks still pending:** the look and feel in the real window; a real screen reader (NVDA or
  Narrator) hearing the announcements once each; a real Windows contrast theme; real 200 %
  display scaling; the real Windows reduced-motion setting. Screenshots come from headless Edge
  over the preview bundle (`app/preview/bundle.py` + `mock.js`), not WebView2.
- **Known limits:** the out-of-memory reply card still has no "See VRAM / Unload" buttons (the
  transcript is S6a's); the chat list's hover actions are still under 24 px (S6a's list);
  radio groups without arrow keys (review 05 A4) are unchanged; the announcer cannot know
  whether a screen reader is running, so it always writes (cheap, rate-limited).

**2026-12-09: Stage S4 (installer, release plumbing, CI, Sandbox kit) built in a worktree.**
Decisions D4–D7, D22, D23. Full write-up: `docs/RELEASING.md` (section 8 is the installer design).
- **Upgrades never delete data.** `app/src-tauri/nsis/hooks.nsh` (bundle.windows.nsis.installerHooks,
  no custom template). When an installer replaces this version it runs the installed
  `uninstall.exe` with `_?=` (in place); the uninstaller detects that and acts like `/UPDATE`: no
  confirmation page, no delete box, data and shortcuts kept. Protects upgrades *from* this build on.
  Detection rule since the review fixes: only a run from NSIS's own `%TEMP%\~nsuN.tmp` copy is a
  normal uninstall; anything else (paths normalised, junctions followed, or unrecognised) is in place.
- **D5 delete box kept**, unticked, new text "Also delete my chats and settings (cannot be undone)"
  (`nsis/English.nsh`, customLanguageFiles). The hook clears the template's flag so its `RmDir /r`
  never runs and deletes through `ObsRemoveDataFolder` (`nsis/data-safety.nsh`): refuses links,
  reparse points, unreadable entries, odd paths, and names the folder to delete by hand.
  `scripts/test-installer-safety.ps1`: 40 headless cases (temp folders, real junctions, a temp HKCU
  key; symbolic links skipped, this user may not create them) including the real hooks in a harness.
- **D4: kept `%LOCALAPPDATA%\Observatory`.** `/S` installs have no hook point early enough;
  reasons in RELEASING §8.
- **D6: `embedBootstrapper`** (lead decision in the S4 review; the stock download mode uses NSISdl,
  plain HTTP only, and runs the file unverified). The bundler fetched Microsoft's bootstrapper once
  over HTTPS into `%LOCALAPPDATA%\tauri`; source, SHA-256 and signer are in RELEASING §9, and
  `check-installer.ps1` fails unless it carries a valid Microsoft signature. A hook section repairs
  a runtime registered as `0.0.0.0` (stock counts it as installed) before the stock WebView2 section;
  the decision is tested, running the bootstrapper is not (needs a PC without a working runtime).
- **D7:** version only in `[workspace.package]`; `tauri.conf.json` has none
  (`src/release_tests.rs` checks). `THIRD-PARTY-LICENSES.txt` (39 distinct texts, copyright lines,
  pdf.js) ships with the installer; `scripts/update-third-party.ps1` regenerates it and the notices
  (`-Check` in the gate and CI). `scripts/checksums.ps1` writes `SHA256SUMS.txt`;
  `scripts/check-installer.ps1` checks the generated `installer.nsi` and recompiles it with warnings
  as errors.
- **Tests not embedded:** `frontendDist` is `app/src-tauri/gen/ui`, a copy of `app/ui` minus `tests/`
  made by `build.rs` on every build (plain `cargo build` too); `app/ui/tests` stays where it is.
- **D22 CI:** `.github/workflows/ci.yml` (windows-latest, rustc 1.100.1 via `RUSTUP_TOOLCHAIN`,
  actions pinned by SHA, `contents: read`). Not pushed, never run. No `rust-toolchain.toml`: it would
  make every local offline build fail until I install a toolchain named `1.100.1` (§1).
  Local equivalent: `scripts/check.ps1`.
- **D23:** `tools/sandbox/` (`observatory-test.wsb`, `CHECKLIST.md`, synthetic `fixtures/`,
  `prepare-kit.ps1`, `commands/`). I run it; nothing was started. Every command step of the
  checklist is a double-click `.cmd` in the kit's `commands\` folder (the Sandbox has no clipboard).

**2026-12-09: S4 review fixes** (coordinator's verdict: merge after these).
- In-place detection normalises both paths (full, long, no trailing backslash, case-insensitive)
  and also compares final paths through junctions. The asked-for "`_?=` on the command line"
  fallback cannot work: NSIS cuts `_?=` off `$CMDLINE` before any code runs (the harness records
  `$CMDLINE` to show it). Instead only NSIS's temp copy counts as a normal uninstall and anything
  unrecognised fails safe (keeps data). Tested: trailing backslash, letter case, 8.3 names both ways,
  launch through a junction, a copy elsewhere.
- Folder listing uses FindFirstFileW/FindNextFileW and refuses on any error except
  ERROR_NO_MORE_FILES (tested with a forced error build and a folder the user may not list).
- The registry keys are removed even when a data folder is refused: documented (RELEASING §8,
  CHECKLIST 10.8), no code change.
- `build.rs` no longer copies the source's modification time into `gen/ui`; a rewritten file gets
  the current time, so restored older content is always re-embedded (verified: restore with git,
  rebuild, staged copy updated; builds settle after one extra script run). Residual, as before S4:
  Cargo only reruns the script when an `app/ui` file's time is newer, so a file put back with an
  older time needs a touch.
- D6 switched to `embedBootstrapper` plus the `0.0.0.0` repair hook (see D6 above).

**2026-12-09: Stage S2b (permission engine) built in worktree branch
`worktree-agent-afbb85c95f0dc1cb4`, S3 and S4 merged in; since merged.**
Decisions D3, D3a, D17; contract doc section "Stage S2b" (commands, shapes, the old-settings
mapping). Rust in `app/src-tauri/src/permissions/`; tests in `permissions/tests.rs` (33 tests).
- **Engine.** Capabilities read/write/execute/network with folder or host scopes; deny > ask >
  allow, default deny; profiles Chat Only (default for new chats), Chat + Web, Coding (= old
  Developer mode), Coding + Web. Only read is available; web profiles are greyed out with the
  reason. Every tool call (file lookups and `load_skill`) is decided in `chat/service/turn.rs`
  at execution time against fresh settings and the chat's current profile; revoking (profile,
  folder, rule) refuses the next call, even mid-reply or while an ask card waits.
- **Profiles are session state** (per chat id, plus the next new chat), never stored in chat
  files; the default comes from `mode` (read-time mapping, no file change, so not an S3
  migration; reasons in the contract doc). Restart = every chat back to the default.
- **Raises** (broader profile or default, adding a folder, "Always for this folder", "Ask before
  each lookup" off, broader permissions from a restored backup) need the native dialog shown by
  Rust (`permissions/confirm.rs` `NativeConfirmer`: rfd called directly, D3a, task dialog with
  Cancel first and default; only the action's own button is a yes, Escape/close/Alt+F4/failure
  are no) and a one-time token bound to that exact action. One dialog at a time (others refused,
  never queued); user-controlled text is cleaned and on labelled lines. `settings_save` refuses
  those raises. The self-tests use `NoDialog` (refuses every raise). Lowering needs no dialog.
- **Review fixes (S2b review, verdict "do not merge yet").** (1) CRITICAL: the first native
  confirmer used the plugin's `OkCancelCustom`, which maps Escape/close to the second button's
  label, so dismissing it confirmed; now rfd's raw result is mapped exhaustively (every variant
  tested, plus a pinned copy of the plugin 2.9.0 mapping showing the hazard: recheck it whenever
  tauri-plugin-dialog changes). `rfd = "=0.18.0"` is now a direct dependency at the locked
  version (no new crate). (2) Restore lists permission differences and keeps the current ones
  unless the raise is confirmed (`permissions/restore.rs`, `data/restore.rs`, `data/safety.rs`).
  (3) The LOCAL import no longer adds folders; it lists them. (4) Dialog text sanitised.
  (5) Dialogs serialised. F12: `dev_browse`/`dev_attach` stay manual (documented in the
  contract doc and `dev/bridge.rs`).
- **Ask card** answers: Deny / Allow once / Allow for this chat / Always for this folder.
  Saved rules: settings key `permissionRules`, listed in Settings › Developer › Saved
  permissions (Remove, Reset all). Developer-mode visibility (the folders bar) follows the
  chat's profile and grants nothing.
- **Limits and audit.** 20 s per-tool timeout (cooperative cancel), per-reply caps unchanged;
  each decision (decision, rule, reason, profile, scope folders, answer, limits) goes in the
  round's `permissions` record, shown in "What was sent", and in a `permissions decision:` log
  line without paths or contents. The chat self-test now seeds an existing Developer-mode user
  (`mode` developer + one workspace folder beside the exe, deleted at exit) and checks a
  `read_file` lookup end to end through the engine.
- **Grant** type for future subagents (narrow-only, property-tested); not used yet.
- **Not tested:** the native confirmation dialog in a real window (wording, button order and
  the answer mapping are unit-tested; the self-tests never open a dialog); the new UI in a real
  window (preview bundle and Node tests only).
- **Residual risks:** the native dialog has never been seen in a real window (button order,
  default button and Escape behaviour come from reading rfd 0.18.0's Windows code). The
  per-tool timeout is cooperative (reads are size-bounded, searches already stop at 8 s).
  "Allow for this chat" needs no dialog (session scope, answering an ask Rust raised). A
  restore's kept permissions are the ones in use at the next start, not at staging.

**2026-12-09: Stage S3 (data safety) built on branch `s3-data`, since merged.**
Decisions D2, D3, D9–D13; contract doc section "Stage S3". Rust in `app/src-tauri/src/data/`
(`layout`, `manifest`, `backup`, `restore`, `trash`, `smart_import`, `picker`, `safety`), store
primitives in `crates/observatory-chats` (`store.rs`, `uploads.rs`, `uploads_import.rs`).
- **Crates.** `sha2 = "=0.11.3"` (D2) and `tauri-plugin-dialog = "=2.9.0"` (D3; I approved
  its rfd, tauri-plugin-fs, tauri-plugin and objc2-uniform-type-identifiers dependencies). The
  dialog is used from Rust only; tauri-plugin-fs is not registered; capabilities grant no
  `dialog:` or `fs:` permission (a test checks this and that build.rs, main.rs and the
  capabilities list the same commands). THIRD-PARTY-NOTICES.md regenerated: 248 crates (+rfd,
  tauri-plugin-dialog, tauri-plugin-fs on Windows).
- **Data manifest** `observatory-data.json` (a version per store, all 1) and a migration
  framework: snapshot first, pure per-file migrations, byte-for-byte rollback on failure or an
  interrupted run. No migration exists yet.
- **Backup / restore (D9).** Settings › Data › "Back up and restore". Dated folder with a
  SHA-256 manifest, written as `.partial`, verified by re-hashing, allow-listed contents (logs,
  exports, lock, temp files and anything unknown, such as a future credential store, left out).
  Restore: full check and dry-run report, staged, applied at the next start after a
  `pre-restore` backup, journal-based rollback (tests simulate a crash at every step).
- **Trash (D10).** Delete and Delete all move chats and their sent files to `<data>/trash` for
  30 days (purged at start-up); Settings › Data › "Trash" with Restore, Delete permanently,
  Restore all, Empty trash (type EMPTY TRASH). Never overwrites a chat or file that is here.
- **Smart import (D11).** new / identical / append / separate copy "(from LOCAL)" / damaged,
  `importedFrom` provenance, nothing duplicated on repeat, a `pre-import` backup first, progress
  and Cancel between whole chats, free-space check. Tests use synthetic LOCAL folders only.
- **Export (D13).** "Export chat…" can save to a folder chosen in the system dialog.
- **Not tested:** the real native folder dialog and every S3 screen in a real window (preview
  bundle and hidden self-tests only); the dialog plugin's own `alert`/`confirm` replacement
  script (the app does not use them; capabilities deny the commands).
- **Follow-ups.** LOCAL's original files of a diverged chat are also imported under their own
  ids (owned by the chat with that id here, as before S3) besides the copy's own copies; a
  restore of one trash entry that loses a race with a new same-id chat leaves its files put
  back as orphans. The folder dialog blocks one worker thread while open.
- **S3 review fixes (verdict: merge after fixes).** Restore now has a commit point: the journal
  is rewritten `committed` before the rollback copy goes and is removed last, so start-up tells
  "roll back" (`applying`) from "finish tidying" (`committed`); a rollback folder with no journal
  is moved to `restore/rollback-leftover-<time>` (never deleted or reused) before a new journal
  is written. Files in replaced folders that are not data are listed by the check and kept in
  `restore/kept-<time>`. Staging needs the check's `manifestSha256` and refuses if the backup
  (or the staged copy) no longer has that manifest. A missing or damaged data manifest over
  existing data counts as the oldest version (`manifest::OLDEST`), so it is migrated;
  migrations must therefore be safe to re-run. Chat delete refuses if the reply is still
  running after 3 s. Merged S4; THIRD-PARTY-LICENSES.txt regenerated with
  `scripts/update-third-party.ps1`.

**2026-12-09: unified app under way.** I approved the unified architecture (Tauri 2,
vanilla JS with no build step, Rust backend, localhost-only Ollama, read-only GPU telemetry)
and autonomous implementation, provided the originals are preserved, every milestone gets
a rollback tag and every milestone is verified. Decision record and Phase 0 measurements:
`docs/architecture/2026-12-09-phase0-and-reference-review.md`. Clean-room specs for
phases 2–5: `docs/architecture/research/2026-12-09-harness-patterns-spec.md`. Phase table:
`docs/ROADMAP.md`.

Phase 0 is **done**: `crates/observatory-core` (telemetry, readings, history, gpu, child) is
shared by the egui app (root crate) and the new Tauri app (`app/`). **Phase 1 is built**
and waits only for my visual acceptance:
- read-only GPU/VRAM telemetry (one supervised `nvidia-smi -lms 1000` loop)
- the shell: rail built from `js/areas.js`, hash routes, a Roadmap page listing planned areas
  (they are never navigation), a Ctrl+K command palette
- Monitor with a 1/5/15-minute history window (parity with the egui History page)
- drawing paused while a page or the window is hidden
- **Charts redesigned** (2026-12-09). The old charts lacked exact values and hover details,
  and the 15-minute view was hard to read. `js/chart.js` is now a `TimeChart`
  drawn at real pixel size; dense history is bucketed to ~2 px (`js/chartmath.js`, tested):
  mean line plus a faint min–max band, so spikes survive. Hover, touch or arrow keys scrub a
  crosshair shared by all four charts; the chart under the pointer shows a tooltip (value,
  clock time, "x ago", bucket range), the others show their own value at that moment. Scale
  labels fade in only while hovering or focused. Per-chart **Fit** toggle zooms the scale to
  the readings (labels then stay visible; saved in `localStorage` `monitor.fitCharts`). A
  dashed "Observatory started" marker explains the empty left part when the session is
  younger than the window. Research behind it: section 1 of
  `docs/architecture/research/2026-12-10-ai-console-ux-research.md`. Waiting for my
  feel check. Deferred from that research: hovered value in the card header, a "View as
  table" toggle, a visible stale-edge marker.

**Phase 2 (chat parity with LOCAL)** is split into sub-milestones:
- **2a done** (tag `milestone/phase2a-ollama`): `crates/observatory-ollama`, a loopback-only
  Ollama client (discovery, unload, streaming `/api/chat` as normalised `ChatEvent`s, cancel,
  first-byte/stall timeouts, busy-retry). Not yet wired into the app.
- **2b done** (tag `milestone/phase2b-chats`): `crates/observatory-chats`, `ChatStore` over
  `<data>/chats/<id>.json`. Writes are byte-identical to LOCAL (its own small JSON writer,
  because `serde_json` sorts keys and prints numbers differently without new crates).
  Unknown fields survive. Import copies bytes and never touches the source. Choices where
  chats.js was ambiguous are in the crate docs and commit `e156c76`. Original brief: from LOCAL's `app\server\storage\chats.js`:
  one `<id>.json` per chat in `<data>/chats`, ids `^[a-f0-9]{24}$` (message ids 16 hex),
  `{version:1, id, title, titleSetByUser, model, createdAt, updatedAt, messages:[]}`,
  pretty-printed, written atomically (temp file + rename, retry on Windows EPERM/EBUSY), one
  lock per chat, damaged files skipped in lists, search = title or first message match with a
  40-char snippet, newest first. Messages: user `{id, role, content, createdAt, attachments?}`;
  assistant adds `thinking`, `stats` (+`contextLimit`), `lookups`, `skills`, `skillCost`,
  stopped/error state (see `routes/chat-stream.js` ~line 250). Keep unknown fields when
  rewriting a file (lossless import). Never write to LOCAL's own data folder; import by copy.
- **2c built** (tag `milestone/phase2c-chat`), contract in
  `docs/architecture/2026-12-09-phase2c-chat-contract.md`. Rust: `app/src-tauri/src/chat_service.rs`
  (logic, tested against a fake Ollama) + `chat_bridge.rs` (thin commands). Chats live in
  `%APPDATA%\com.zead.observatory\chats`. UI: `app/ui/js/chat/*` + `pages/chat.js`, ported
  from LOCAL's `app\public`. **Not yet tried against the real Ollama** (tests never chat
  with it): I run the first live chat. Known follow-ups: stored stats only
  have LOCAL's keys, so time to first token and tokens/s show only live (add them as extra
  stored keys); `chat_get` has no `busy` flag, so a reply still running in a chat you left is
  only shown by the list's dot; thinking is sent as off (LOCAL's default) until settings
  exist; links copy instead of opening.
- **2d-1 built** (settings): LOCAL's `settings.json` in Rust
  (`crates/observatory-chats/src/settings.rs`, stored at `%APPDATA%\com.zead.observatory\settings.json`),
  validation and model commands in `app/src-tauri/src/settings_service.rs` + `settings_bridge.rs`,
  link opening in `external.rs`. Chat now sends the system prompt, per-model thinking and
  options; stored stats gain `timeToFirstTokenMs`, `decodeTokensPerSec`, `loadMs`,
  `promptEvalMs`; `chat_get` returns `{chat, busy}`. UI: `pages/settings.js`,
  `settings/{prefs,store}.js`, `chat/context.js` (meter + 75 % banner), thinking chip, link
  menu. Contract: the 2d-1 section of `docs/architecture/2026-12-09-phase2c-chat-contract.md`.
  **Not yet tried against the real Ollama or in the real window** (tests use a fake Ollama;
  renders are preview-mock only). Not ported: the Usage tab (Skills and Developer: see 2d-3/4), "Delete all
  chats".
- **2d-2 built** (attachments): LOCAL's uploads in Rust (`crates/observatory-chats/src/uploads.rs`
  + `base64.rs`, stored at `%APPDATA%\com.zead.observatory\uploads` in LOCAL's layout),
  `app/src-tauri/src/upload_service.rs` + `upload_bridge.rs` (`upload_add/text/image/delete`,
  `chat_send` gains `attachments`), model input as LOCAL's `expandHistory`. UI:
  `chat/attachfmt.js` (pure, tested), `chat/pdftext.js` (pdf.js in its own worker, vendored in
  `app/ui/vendor/pdfjs`), `chat/attachments.js` (tray, chips, preview). CSP gains
  `worker-src 'self'` only; the window has `dragDropEnabled: false` for HTML5 drops. Contract: the
  2d-2 section of the chat contract. **Not yet tried in the real window**: real pdf.js
  extraction, CJK character-map fetching from the worker, drag and drop and paste were checked
  only in the preview with a pdf.js stand-in. Preview flags: `+files` (with `+open`, `+preview`),
  `+attach`, `+pdfhalt`, `+drop`.
- **2d-5 built** (side chat, HTML preview, usage, import from LOCAL). Contract: the 2d-5 section
  of the chat contract.
  - **Side chat:** `side_chat.rs` + `side_chat_bridge.rs` (`side_chat_send/stop`), not saved,
    streamed over a Channel, seeded from the main chat by a switch. UI is `chat/side.js` and
    `chat/sidefmt.js`; toggle with Ctrl+Shift+S.
  - **HTML preview:** `preview_check.rs` is LOCAL's check.js in Rust. `preview_service.rs` and
    `preview_bridge.rs` serve `http://preview.localhost/<32hex>` from a custom scheme, with its
    own strict CSP. The frame is `sandbox=""`. UI is `chat/preview*.js`. The only app CSP
    change is `frame-src http://preview.localhost`.
  - **WebView2 finding:** Tauri's init scripts are injected into every frame, so a
    script-enabled frame sees `__TAURI__`/`ipc`. The chat self-test proves those objects are
    unusable from the sandboxed origin (invoke gets no answer, raw posts never reach the log,
    the canary sees 0 connections). Real previews run no script.
  - **Usage:** `usage_service.rs` covers disk use plus per-model totals from stored stats. It
    runs off the UI thread and is cached with a "fresh" option. UI: `settings/usage.js`.
  - **Import:** `import_service.rs` + `data_bridge.rs` handle dry run, run and the per-file
    report. LOCAL's folder is only read, never written, and only after a button press. The
    import is idempotent. UI: `settings/data.js` and `settings/datafmt.js`.
  - **Testing limits:** not yet tried in the real window by me. Import was tested on
    fixtures only, never on LOCAL's real data. Preview flags: `+side`, `+sideask`, `+sidemid`,
    `+htmlprev`, `+susage`, `+sdata`, `+dryrun`, `+imported`, `+nochats`.
- **2d-3 skills and 2d-4 Developer mode built** (branch `worktree-agent-a28e6e74559bb0d9e`,
  not yet merged). Rust: `skills_store.rs` (LOCAL's store; starter skills from
  `app/src-tauri/starter-skills/` seeded once into `<data>/skills`), `skills_session.rs`
  (budget, `/name`, `load_skill`, audit log `<data>/skills-audit.jsonl`), `skills_service.rs`,
  `dev_policy.rs` + `win_fs.rs` (path policy: stricter than LOCAL, see below), `dev_tools.rs`
  (the four read-only tools), `dev_service.rs` (folders, browse, attach from folders),
  `tool_permissions.rs`, `request_record.rs` ("What was sent", stored as `request` on each
  reply), all wired through `skills_bridge.rs` (11 commands). The tool loop is
  `ChatService::run_turn`. UI: `chat/{toolfmt,sentfmt}.js` (pure, tested in
  `tests/tools.test.js`), `chat/{toolchips,sentview,devbar}.js`,
  `settings/{ui,skillstab,devtab}.js`, `css/tools.css`. Contract: the 2d-3/4 section of the chat
  contract. Divergences from LOCAL: the path policy accepts drive-absolute paths only and also
  refuses device paths, alternate data streams, trailing dots or spaces inside a component,
  hidden/system/offline files and hard links (browse hides hidden items); `read_file` refuses PDFs
  (PDFs are attached through the page, which reads them with pdf.js); `skills_switch` takes
  `{reset: true}`; `skills_list` adds `defaults.core` and `folder`; "Attach from folders" shows
  whenever folders exist; the log has one "chat turn" line per request. **Not yet tried in the
  real window or against the real Ollama with a tools model**; renders are preview-mock only.
  The symbolic-link test skips without the privilege to create links (junction and hard-link
  cases run). Preview flags: `+sskills`, `+sdev`, `+dev`, `+tools` (with `+open`), `+sent`,
  `+browse`, `+skilloff`, `+skilledit`.
- **Final-review items 16, 17, 19, 20, 22, 23, 26 built** (branch
  `worktree-agent-ad5552e3854929545`, not yet merged; items 1–15, 18 and 21 were another
  agent's). Contract: the "Final-review items" section of the chat contract.
  - 16 "What was sent": per-request "Copy request (JSON)" (`chat_request_body`: the exact
    `/api/chat` body, rebuilt from the chat plus the record; images as `<image: name, N KiB>`
    placeholders), "What came back" rows, plain option names ("context 8,192").
  - 17 Settings › Interface (`settings/uitab.js`): theme, text size, density, send key, mode,
    show reasoning (moved from General), key hint, shortcuts. Each row has "Default: X · Reset"
    (`settings/resetrow.js`, a stand-in until item 18's component lands). Saved under
    Observatory's own `interface` key.
  - 19 Ctrl+F find in chat (`chat/find.js`, CSS Custom Highlight API), Ctrl+Shift+F search all
    chats, Up in an empty box edits the last message, "Keyboard shortcuts" in the palette.
  - 20 Monitor "Loaded models" card (`pages/loadedcard.js`, every 5 s while shown) with a link
    from Settings › Model.
  - 22 pin (`pinned: true` in the chat file), "Export chat…" (Markdown or JSON into
    `<app data>/exports/`; "Copy path", and "Open folder" since the 2026-12-09 clean-up),
    Settings › Data › "Delete all chats" (typed DELETE ALL).
  - 23 model picker fit labels (`chat/fit.js`, `chat/fitpicker.js`): Fits / Tight / Won't fit
    with the sums in the tooltip, from `models_details.shape`.
  - 26 Developer › "Ask before each lookup" (`askBeforeLookup`, off by default): Allow / Deny
    card in the chat, deny or 5 minutes or Stop → LOCAL-style refusal as the tool output;
    survives reload through `chat_get.asking`.
  Preview flags: `+pinned`, `+export`/`+exported`, `+findbar`, `+ask`/`+allow`, `+askwait`,
  `+sentcopy`, `+askon`, `+large`/`+compact`/`+ctrlenter`/`+nohint`, `+deleteall`,
  `+shortcuts`, `+unload`. The chat self-test now also checks `chat_request_body`.
  **Not tried in the real window**; renders are preview-mock only.
- **Clean-up 2026-12-09** (branch `worktree-agent-aac50a9c5e93c0afd`, not yet merged). No behaviour
  change except the three small UI fixes at the end.
  - **Rust layout:** `app/src-tauri/src` now has one folder per area, each with `mod.rs`, a thin
    `bridge.rs` (the Tauri commands) and the logic plus its tests: `chat/` (`service/` split into
    `mod`, `turn` (the tool loop), `request` (system prompt, skills), `checks`, `ask`, `extras`,
    `tests`; plus `request_body`, `request_record`, `tool_permissions`), `side_chat/`, `settings/`,
    `skills/` (`store`, `session`, `service`), `dev/` (`policy`, `tools`, `service`, and its own
    `bridge.rs` for the five dev commands that used to sit in the skills bridge), `preview/`
    (`check`, `service`), `uploads/`, `data/` (`usage`, `import`, `folders`), `diag/` (`selftest`,
    `selftest_preview`, `fake_ollama`), `telemetry/`. Old names map directly: `chat_service.rs` ->
    `chat/service/`, `X_bridge.rs` -> `X/bridge.rs`, `X_service.rs` -> `X/service.rs`,
    `dev_policy.rs` -> `dev/policy.rs`, `folders.rs` -> `data/folders.rs`, and so on. Command
    names are unchanged, so `build.rs` and `capabilities/default.json` did not change.
    `bridge_util.rs` has the one `off_main`/`blocking` helper that every bridge uses. It runs the
    work off the main thread and logs through `applog::logged`, with the same failure messages
    as before.
  - **JS:** `js/dom.js` holds the one `$`, `el`, `setText` and `setHidden`. The local copies are
    gone. `settings/ui.js` keeps the Settings widgets (button, card, row, toggle and so on) and
    `pages/settings.js` imports them. `pages/chat.js` is now a coordinator over
    `chat/{list,models,meter,emptystate,turns,composer,replyactions,commands}.js`. They share
    one `ctx` object, and calls between them are late-bound (`ctx.send()`), so start order and
    listener order are the same as before. The bundler `ORDER` lists every module.
  - **CSS:** `css/tools.css` is grouped by component. The `.chat-page.side-open` head rules that
    overlapped the `.chat-main.is-compact`/`is-narrow` width classes are gone, so the width
    classes alone decide. In `app.css` the first, fully overridden segmented-control block was
    merged into the second.
  - **UI fixes:**
    - The model picker shows "No models installed" (and the other status lines) in full at
      800 px.
    - Palette matching is stricter and ranked (`matchScore` in `js/areas.js`): a prefix first,
      then query words that start words in order, then word-anchored letters. Letters picked
      from the middle of unrelated words no longer match.
    - The export result dialog has Open folder. A Rust test checks that `open_folder` accepts
      the exports folder.
  - **Docs:** README rewritten for the Tauri app. The egui retirement plan is in
    `docs/architecture/2026-12-09-egui-retirement.md` (freeze now; move the core's tests out
    of the root crate before removing it).
  - **Later:** typed errors. Commands return plain-English `String` errors that the page shows
    as they are, and many tests compare the exact text. A typed error enum with `Display` would
    touch every service and the bridges. That isn't a contained change, so it was left for a
    separate step. Start it from `bridge_util.rs`, which is now the single place where errors
    cross to the page.
  - **Residual:** some window-width `@media` rules (`app.css` at 1000 px, the mode switch in
    `tools.css`) still duplicate what the conversation-width classes do. Removing them changes
    the head layout when the chat list is folded, so they were kept. `settings/usage.js` and
    `settings/data.js` now import their widgets and no longer take the `h` helper argument.
  - **Lesson:** the preview bundle shares one name space and turns a missing export into
    `undefined` instead of an error. The real WebView refuses the whole module graph, so the
    self-tests time out with "the page never reported". This happened once during the clean-up
    (`formatInt` removed from `chat/toolfmt.js` while `settings/skillstab.js` still imported it).
    After moving or removing exports, run both self-tests, not just the preview and Node tests.
- 2d: settings, attachments, skills,
  developer tools, side chat, HTML preview. Split into 2d-1 settings (+ 2c follow-ups),
  2d-2 attachments, 2d-3 skills, 2d-4 developer mode, 2d-5 side chat / HTML preview / usage /
  import from LOCAL.
- **PDF decision (2026-12-09, verified):** bundle pdf.js (`pdfjs-dist` 6.5.438,
  Apache-2.0, the copy LOCAL already uses; copy it from LOCAL's `app\node_modules\pdfjs-dist`,
  only the files needed for text extraction, plus its LICENSE). Why: battle-tested, same results
  as LOCAL, no Rust crate. Rust options were weaker: lopdf has no text extraction, pdf-extract
  misses complex layouts, pdf_oxide is pre-1.0 and its quality figures are its own.
  Security conditions, all required:
  - 6.5.438 is past both known "malicious PDF runs JavaScript" fixes: CVE-2024-4367, fixed in
    4.2.67, and CVE-2026-16633, fixed in 6.2.108.
  - Text extraction only, never rendering.
  - `isEvalSupported: false` and `disableFontFace: true`, as LOCAL does.
  - Parsing runs in pdf.js's Web Worker, which has no access to Tauri commands.
  - Keep the CSP change to `worker-src 'self'` only; no `unsafe-eval`.
  - Check pdf.js advisories before any version change.
  - Known limit (2d-2): Tauri adds the CSP header only to `.html`, so pdf.js's worker runs
    without a CSP. Accepted: the worker sees only the PDF bytes and cannot reach Tauri commands
    (the IPC is window-only). Revisit if Tauri adds worker CSP support.

### Security review 2026-12-09

An adversarial review found eight weaknesses; all are fixed, each with a regression test in
`app/src-tauri/src/security_tests.rs` (Rust) or `app/ui/tests/security.test.js` (page). The
`held_*` tests there are attacks that never worked.

| # | Finding | Fix |
|---|---|---|
| 1 | HIGH: import from LOCAL could switch Developer mode on with a whole drive or a network share allowed | `mode` is never imported; each folder goes through `check_folder_to_allow` (refused ones are left out, with the reason, in the report); the dry run names every folder and shows the first 200 characters of LOCAL's custom instructions; `maxLookups` only within 1–50. Stored `allowedFolders` are checked again at every turn (`resolve_setup`), in browse/attach and on every settings read; refused ones are ignored and listed in Settings › Developer (`refusedFolders`, only present when non-empty) |
| 2 | HIGH: 8.3 short names (`ENV~1`, `SSH~1\ID_ED2~1`) read secret files | `resolve_allowed` checks every component of the canonical (long-name) path for links, secrets and hidden items, and refuses typed `~digit` names outright |
| 3 | MEDIUM: one wide JSON object made the chat list quadratic | `JsonObject` keeps index keys in a `BTreeMap` and other keys with a hash index (order and byte-exact output unchanged); chat files over 32 MiB count as damaged |
| 4 | MEDIUM: unknown tool names were not counted against the lookup limit; no reply size cap | at most 10 calls per response and lookups + skill loads + 10 per reply, capped before anything is recorded; names cut to 64 characters, arguments over 8 KiB replaced by a note; unknown names count against the limit; 4 MiB cap on text + reasoning (per stream and per reply); searches stop when the turn is cancelled |
| 5 | MEDIUM: a fake Ollama could hold calls open | one-shot calls have a real overall deadline; a stream stops reading at `done: true` |
| 6 | MEDIUM: link words could show one address and open another | the real host is shown beside a link whose words don't name it; words that read as another address ask before opening (`linkCheck` in `chat/markdown.js`) |
| 7 | LOW: search limits ignored folders | every entry counts, and the clock and the cancel flag are checked on each |
| 8 | LOW: import followed links | chats, uploads and `settings.json` refuse reparse points (symlinks and junctions) |

Also: pictures claiming over 40 megapixels are refused at upload, and skill or group names that
are Windows device names (`con`, `nul`, `com1`…) are refused (core and page).

**Stage S2a (content and boundary hardening, 2026-12-09).** Findings from
`docs/review/2026-12-09/03-providers-agents-security.md` (F…) and `07-gap-review.md` (G…):

| Finding | Fix | Evidence |
|---|---|---|
| G1 Markdown quadratic | `chat/markdown.js` inline parser is one scan per call (bracket/paren/backtick tables, closer lists with binary search, nesting ≤ 8); tables capped at 64 columns and 20,000 cells; `LiveMarkdown` (`chat/render.js`) re-parses a streaming reply at most every 1 s once a parse takes over 4 ms | `markdown.test.js`: 36 adversarial inputs, 100 KB each under 50 ms (worst measured ~33 ms; the old parser took 443 ms on 20 KB of `[`), 1 MB each under 1 s (worst ~242 ms); 1,000 live updates of a 200 KB reply under 2 s |
| G1 review round | the heading regex (cubic) and the hard-break trim `/ +$/` (quadratic) are hand-written scans; a sweep fixed the same end-anchored pattern in the PDF text tidy, chat export, side chat, preview picture address and `url(#id)` check, refused-folder reason and `parentFolder` | `markdown.test.js`: 9 more corpus entries (the old code took over 10 s on three, 6 s on the hard break); `matchHeading` equals the old regex on every string of up to 6 characters and 20,000 random ones; the helpers stay under 50 ms at 100 KB |
| G5 plain links | bare and `<…>` links go through the same check; look-alike (IDN/punycode) hosts are shown and asked about | `markdown.test.js` look-alike and nested-link tests |
| F15 link exfiltration | once the conversation has read files (attachments or lookups), every outbound link asks first and names the host (`outboundLinkDialog`, `chatfmt.js`); `external.rs` stays the final check | `security.test.js` (2 tests) |
| G4 network folders | Usage and import folders refuse `\\server\share`, `\\?\UNC\…` and mapped network drives (`GetDriveTypeW`) before any access | `data::usage::tests::network_folders_are_refused_before_any_access`, `data::import::tests::a_network_folder_is_refused_for_import` |
| G2 pictures | the 40 MP limit fails closed: an unreadable or zero-size header is refused in the core (upload, thumbnails, history) and the page reads the header before `createImageBitmap` | `security_tests::picture_headers_follow_the_shared_fixture_and_fail_closed` and `attach.test.js`, both over `app/ui/tests/fixtures/image-headers.json` (23 cases) |
| F5 worker CSP | the main window is built in code with a resource hook (`worker_csp.rs`) that gives every non-HTML response `default-src 'none'; script-src 'self'; connect-src 'self'; worker-src 'none'; base-uri 'none'; form-action 'none'` | `worker_csp` unit tests; chat self-test `page.preview.worker`: eval, `Function`, fetch to the canary and to IPC blocked, own files reachable, PDF and CJK text extracted, canary saw 0 connections. With the hook off the self-test fails (exit 4) |
| F7, G10 Developer mode | the core is the only source: every settings reply carries `developer` (`requested`, `active`, `reason`, `usableFolders`, `refusedCount`); chips, the empty-chat screen and the devbar read it; refused folders are no longer chips (Settings › Developer marks them "ignored") | `security_tests::settings_replies_carry_the_cores_developer_state`, `tools.test.js` |
| F6 TOCTOU | dev tools open each file or folder once without following links, check the open handle, and read only through it | `a_folder_swapped_for_a_junction_between_check_and_read_is_refused`, `dev_reads_only_through_checked_handles`. With `OBSERVATORY_REQUIRE_SYMLINK_TESTS=1`, link tests fail instead of skipping |
| D19 logs | structured, aliased and redacted logs, opt-in verbose, retention, `diag_export` (see Log file below); panics keep file, line and kind (`string_slice`, `unwrap_none`…) and the message length, the message only when verbose | `applog::tests` (15 tests, incl. `panics_keep_location_and_kind_but_not_their_text`) |
| G8 self-test code | stays in release on purpose: the gate runs both self-tests on the binary that ships. It starts only behind `OBSERVATORY_SELFTEST_OUT` (and `_CHAT`) in `main.rs` | `security_tests::self_test_listeners_and_probes_start_only_from_the_self_test_gate` (source-level: every listener, fake server, canary and probe has one entry point) |

**Stage S2b (permission engine, 2026-12-09).** Review 03 F4 (the page could raise permissions
with one call), R4, R5, R6; 05 rec. 8; D3, D3a, D17.

| Finding | Fix | Evidence |
|---|---|---|
| F4 one-call raise | `settings_save` refuses `mode` → developer and `askBeforeLookup` → off; every raise goes through `permissions::service` → native dialog in Rust → one-time token bound to the action | `settings_values_are_checked` (stricter), `permissions::tests` token tests (not reusable, not transferable, declined/unavailable change nothing) |
| Self-elevation | profiles live in Rust session state, never in chat files; tool output, prompts and models can't reach the commands (a model calling `permission_set_profile` or `settings_save` is an unknown tool → deny) | `nothing_inside_a_chat_file_tool_output_or_a_skill_can_raise_a_profile`, `new_chats_default_to_chat_only_and_never_get_tools` |
| Execution-time checks | every call re-reads settings and the chat's profile; revoking mid-reply or during an ask refuses the next call | `revoking_mid_reply_refuses_the_next_call`, `removing_a_folder_mid_reply_stops_reads_in_it`, `a_revocation_while_a_lookup_waits_ends_the_wait_as_refused`; chat self-test lookup through the engine |
| Dismissing the dialog confirmed (review) | rfd's raw answer is mapped exhaustively; only the action's own button is a yes | `every_raise_prompt_names_its_exact_scope` (every rfd variant), `the_plugins_mapping_would_turn_escape_into_a_yes_so_it_is_not_used` |
| Restore and import raised permissions (review) | restore lists differences and keeps current permissions unless confirmed; import never adds folders | `a_restore_keeps_the_current_permissions_unless_their_raise_is_confirmed`, `a_restore_that_only_narrows_permissions_needs_no_confirmation`, `import_report_names_every_folder_and_shows_the_start_of_the_prompt` (stricter) |
| Dialog text spoofing, stacked dialogs (review) | `dialog_text` cleaning and labelled lines; one dialog at a time | `dialog_text_removes_controls_line_breaks_and_bidi_and_is_capped`, `a_second_raise_while_a_dialog_is_open_is_refused_not_queued` |
| Webview dialog access | none: capabilities grant no `dialog:`/`fs:` permission | `the_page_cannot_reach_a_dialog_or_file_plugin` plus S3's security test |
| Audit | per-round `permissions` record and log line, no contents | `every_decision_records_its_limits`, `an_existing_developer_mode_owner_keeps_read_in_their_folders_and_every_call_is_recorded`, chat self-test log check (no note text, no workspace path) |

Residual risks left open:
- S2b: the native dialog is untested in a real window (see the S2b entry).
- The search limit now counts folders too, so a very large project stops earlier (4,000 entries).
- No cap on keys per JSON object beyond the 32 MiB file cap (linear time now, so not needed).
- Tool calls inside one streamed line are still collected in full before the cap (bounded by the
  16 MiB line limit).
- Without symlink permissions the two file-symlink tests fail under
  `OBSERVATORY_REQUIRE_SYMLINK_TESTS=1`; without the flag they skip. Junction tests always run.
  Run with the flag on a machine with Developer Mode or admin rights to close this.
- Inside a worker, `new WebSocket` and `new Worker` don't throw (CSP blocks them asynchronously);
  the self-test proves no connection reaches the canary, not that construction fails.
- The page now refuses pictures whose header it can't read (BMP, AVIF and other formats beyond
  PNG, JPEG, GIF and WebP).
- Log path redaction in error texts is pattern-based; a path in an unusual form could survive
  (aliased, not removed). Verbose logging is an environment variable, not a setting.
- The Usage folder walk (G4) still has no entry cap or cancel.
- `security_tests::self_test_listeners_and_probes_start_only_from_the_self_test_gate` reads
  `main.rs` text (ignoring layout), so moving the self-test start-up again means updating its
  expectations. Since S1b both self-tests start the temporary folder and fake Ollama; only the
  chat steps and the canary probe page need `OBSERVATORY_SELFTEST_CHAT=1` as well.
- Some log calls (telemetry pause/resume, second launch, shutdown report) still pass one free
  sentence through `applog::info` (`INFO app note: text="…"`, redacted as free text) instead of
  key=value fields.

### Branches and rollback points (in the private `Observatory-archive`)

| Ref | What |
|---|---|
| `master` | original egui app, untouched |
| `telemetry-stages-0-3` | audit stages 0–5 + M1: the preserved working egui version |
| `unified-architecture` | architecture review, addendum, `design/mockup-shell.html` |
| `phase0-tauri-spike` | core split + Tauri app (current work) |
| tag `rollback/pre-tauri` | state before any Tauri work |
| tag `milestone/phase0-tauri` | Phase 0 verified |
| tag `milestone/phase1-gpu` | GPU telemetry verified |
| tag `milestone/phase1-shell` | shell, routes, palette verified |
| tag `milestone/phase1-charts` | chart hover, bucketing, Fit zoom verified |
| tag `milestone/phase2a-ollama` | Ollama client verified (fake server + read-only live check) |
| tag `milestone/phase2b-chats` | chat storage in LOCAL's format verified |
| tag `milestone/phase2c-chat` | Chat page + Rust chat bridge verified (fake Ollama, self-test) |
| tag `milestone/phase2d1-settings` | settings, model commands, context meter, links open in browser |
| tag `milestone/phase2d2-attachments` | images, text files, PDFs (pdf.js) |
| tag `milestone/phase2d34-skills-dev` | skills and Developer mode |
| tag `milestone/phase2d5-side-preview-usage-import` | side chat, HTML preview, usage, import from LOCAL |
| tag `milestone/security-review-fixes` | security review fixes (see Security review below) |
| tag `milestone/review-polish` | final-review polish items 1–15, 18, 21 |
| tag `milestone/review-features` | final-review feature items 16, 17, 19, 20, 22, 23, 26 |
| tag `milestone/code-cleanup` | module folders, chat split, shared helpers, README, egui retirement plan |
| tag `rollback/pre-egui-removal` | last commit with the egui root crate (its core tests already moved; S7a) |

### Rules that bind this work

- Never read my earlier app (LOCAL) or any LOCAL folder. The import from it was
  removed in Polish C and is not to be restored.
- The `final` reference pack (kept outside the repo, licence file missing) is read **only by Opus 4.6
  subagents**, which produce prose specs. The lead agent does not open it. No verbatim code
  from it enters this repo unless I produce the licence.
- Downloaded projects (goose, oi-kit, final) are never built or run.
- Never read `~/.config/opencode` or any credentials/`.env`.
- Never open the app window; use the headless self-test.
- Remote: public https://github.com/Zeadows/Observatory, branch `main` (since 2026-12-11; the
  full earlier history is in the private `Zeadows/Observatory-archive`). Pushing milestone work
  there is approved. Force-pushing needs my explicit approval.
- Credits go only to "zead" (2026-12-09): no `Co-Authored-By: Claude` or "Generated
  with Claude Code" lines in commits or PRs, whatever a tool suggests. History was rewritten
  on 2026-12-09 to remove them, so every hash and tag changed. A pre-rewrite bundle is kept
  outside the repo.

### How to verify a change

```
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
cargo test --workspace --locked --offline          # 574 Rust tests pass, 5 ignored (2026-12-09, S7a, after the egui crate was retired)
cargo test -p observatory-ollama --locked --offline -- --ignored live --nocapture   # read-only check of the real Ollama
node --test "app/ui/tests/*.test.js"               # 265 UI tests (S7a); a directory arg fails on Node 24
cargo build -p observatory-app --release --locked --offline
OBSERVATORY_SELFTEST_OUT=<scratch>/st.json OBSERVATORY_SELFTEST_IDLE_SECS=30 target/release/observatory-app.exe
```

The self-test keeps the window hidden, exits 0 after the page reports real values, and
writes page text (including the GPU card), time to data, per-process memory and idle CPU.

**Chat self-test** (the real app, real WebView, a real chat turn, no real Ollama and none of
my data). Same command plus `OBSERVATORY_SELFTEST_CHAT=1`; it is only honoured together with
`OBSERVATORY_SELFTEST_OUT`:

```
OBSERVATORY_SELFTEST_OUT=<scratch>/chat.json OBSERVATORY_SELFTEST_CHAT=1 target/release/observatory-app.exe
```

The app uses a fresh folder under the system temp dir (chats, settings, log and the WebView's own
profile; deleted at exit) and an in-process fake Ollama on `127.0.0.1:0` (`fake_ollama.rs`, the
one the tests use, compiled into the binary; it serves one model, `selftest:1b`, and a streamed
reply with reasoning and a code block). There is no address override anywhere else: normal runs
and the plain self-test always use `127.0.0.1:11434`. `js/selftest.js` opens Chat, picks the
model, types into the composer, presses Send, waits for the `saved` reply to render, then opens
Settings, and reports `chat_reply_text`, `chat_saved`, `chat_list_titles`, `settings_rendered`
and caught JS errors (`js_errors`). `selftest.rs` checks that against the chat file in the
temporary store (user and assistant message, reasoning, stats) and against the log (a completed
turn is logged and no message text is). The JSON gains `chat_verification`
(`ok`, `problems`, `log_lines`). Exit 0 = every check passed, 4 = a check failed (the problems are
in the JSON and on stderr, which the release build does not show), 2 = the page never reported.
The chat self-test also runs a pdf.js worker step (`page.preview.worker`): it extracts text from
a sample PDF (including CJK) and starts `js/selftest-worker.js`, which must find eval, `Function`
and fetches to the canary and IPC blocked; the canary must see no connection (review 03 F5).
The plain self-test (without the variable) is unchanged; its log also goes to a temporary folder.

**Log file:** `<app data dir>/logs/observatory.log` (`%APPDATA%\com.zead.observatory\logs`),
written by `applog/` (D19; the module doc is the reference). Lines are
`<UTC ISO time> <LEVEL> <area> <event>: key=value …`. It records start-up (version, aliased data
dir), shutdown, every command error returned to the page (command name, a short code, redacted
detail), one line per chat turn (chat id, model, how it ended, timings, token counts), nvidia-smi
state changes, panics, and page errors sent through `log_ui_error` (20 a minute; only the error
type and script location). Paths are shown as `%USERPROFILE%`, `%APPDATA%`, `%LOCALAPPDATA%` and
`%TEMP%`; credentials and `Authorization` values become `<redacted>`. It never records message
text, prompts, system prompts, file contents or any setting except model names (`applog::tests`
check each rule). `OBSERVATORY_LOG_VERBOSE=1` keeps full aliased paths and skill names in error
texts, never content. Rotation at 1 MiB keeps `observatory.1.log` and `observatory.2.log`; at
start-up extra files and rotated files older than 14 days are deleted. The `diag_export` command
writes version, OS, aliased folders and the log, redacted again, to
`AppPaths::exports` (`<app data dir>/exports/observatory-diagnostics-<time>.txt`), or under
`%TEMP%\Observatory\exports` after a fatal start-up fault, when the data folder must not be
touched (no UI button yet). Start-up faults and warnings are logged as
`app startup fault: kind=… title=… path=… detail=…`. Settings, General,
shows the log folder path (text only). Add any new log call with the same rules in mind.
Current baseline (Phase 1, GPU on): data in 2.4 s, ~224 MiB private (nvidia-smi 22 MiB),
6.8–7.9 % of one core idle (7.4 % after the chart redesign).
Preview the UI without the app: `python -I app/preview/bundle.py app/ui app/preview/mock.js
<out.html> <mode>`; modes `live|empty|nogpu`, optionally `+15` (15-min window), `+fit`,
`+hover` (scripted crosshair). The release exe is locked while I have the app open:
ask them to close it rather than building elsewhere. After a run, no `nvidia-smi.exe` may remain (check with
`Get-CimInstance Win32_Process -Filter "Name='nvidia-smi.exe'"`). WebView2 prints a harmless
"Failed to unregister class Chrome_WidgetWin_0" on exit.

Visual check without the app: `app/preview/bundle.py` turns `app/ui` into one
self-contained HTML file with a mock bridge (`app/preview/mock.js`), for example
`python -I app/preview/bundle.py app/ui app/preview/mock.js <scratch>/live.html live`
(modes `live`, `empty`, `nogpu`; optional route such as `roadmap`). Render it with the HTML
preview tool in both themes and at 800 and 1280 px. Keep the mock's data shapes identical to
`telemetry/bridge.rs`, and add new JS modules to the bundler's `ORDER`. Use a new output file
name per render, because the previewer may cache by path.

Chat page (2c UI, `app/ui/js/chat/*`, `app/ui/js/pages/chat.js`): preview with route `chat`
and mode `chat` (sample chats), `chatempty`, `offline` or `nomodels`, plus flags such as
`+open`, `+send`, `+mid`, `+think`, `+error`, `+stop`, `+reject`, `+search`, `+rename`,
`+delete`, `+palette` (the full list is at the top of `mock.js`). Example:
`python -I app/preview/bundle.py app/ui app/preview/mock.js <scratch>/mid.html chat+mid chat`.
The mock's chat shapes follow `docs/architecture/2026-12-09-phase2c-chat-contract.md`.
Links in replies never navigate the window: since 2d-1 a click asks the core to open them in
the default browser (`open_external`), and right-click offers Copy link.

Settings page (2d-1): route `settings`, flags `+smodel`, `+sgen`, `+sui` (tab), `+light`/`+dark`
(saved theme), `+prompt`, `+changed`, `+thinkon`; Chat additions: `+meter` (82 % context,
banner), `+busy` (reply running elsewhere), `+reasoning`, `+linkmenu`. Example:
`python -I app/preview/bundle.py app/ui app/preview/mock.js <scratch>/gen.html live+sgen+changed settings`.

Final-review polish, section (b) (2026-12-09): one size formatter (`bytesText` in
`js/format.js`, binary units everywhere, Rust messages say MiB); the header status is per
page (`setStatus` in `shell.js`: Monitor shows telemetry age, Chat shows Ollama from
`chat_models`, other pages nothing); `open_folder` (Rust `folders.rs`) opens only folders
under the app data dir, the log dir or the measured models dir, used by the folder/copy
buttons in Settings (`js/settings/paths.js`) and "Open log folder" in Ctrl+K; the palette
lists chats by title once you type, with icons and right-aligned keys; the chat list folds
(Ctrl+B) and the chat header drops labels as it narrows (`is-compact`/`is-narrow`/`is-tight`).
New preview flags: `+longtitle`, `+palrust`, `+palempty`.

### Earlier history

2026-12-08: Stages 4 and 5, `docs/VISION.md`, `docs/ROADMAP.md` and M1 (in-session history)
were committed on `telemetry-stages-0-3`. I then decided Observatory absorbs LOCAL;
the review and addendum on `unified-architecture` were approved on 2026-12-09.

## Not done yet

- **Planned changes after 0.2.0 (2026-12-10):**
  1. **Monitor while chatting:** built in S10 on branch `s10-monitor` (strip and pop-out; see
     Current status), since merged. **Still open:** a monitor that keeps running on its own when
     Observatory's main window is closed (tray mode), a later stage.
  2. **Model facts on the Generation tab:** built in S10 (same branch).
- **Stage 6 done 2026-12-09:** MIT OR Apache-2.0, copyright "zead" (all credits go to "zead"; the repo stays private for now). `THIRD-PARTY-NOTICES.md` lists
  the shipped crates (generated from `cargo metadata --filter-platform x86_64-pc-windows-msvc`,
  normal deps of observatory-app) and pdf.js. Since S4 `scripts/update-third-party.ps1` regenerates it
  and `THIRD-PARTY-LICENSES.txt` (full texts, shipped by the installer). Remote then: private
  https://github.com/Zeadows/Observatory (default branch `phase0-tauri-spike`); since 2026-12-11
  that history is in `Zeadows/Observatory-archive` and the public repo uses `main`.
- **Phase 5 decisions** (ACP crate, OpenCode permission config and network opt-outs).
- **Installer built 2026-12-09** after the clean-up: `cargo tauri build --bundles nsis -- --locked --offline`
  from `app/src-tauri` gives `target/release/bundle/nsis/Observatory_0.0.1_x64-setup.exe` (4.33 MiB;
  per-user, publisher zead, ships LICENSE-MIT, LICENSE-APACHE, THIRD-PARTY-NOTICES.md). Not installed
  or run by an agent. S4 rebuilt it with the hooks and THIRD-PARTY-LICENSES.txt (see the S4 entry);
  since the review fixes it embeds the WebView2 bootstrapper (6.18 MiB).
- **S5 live check (one bounded session against the real Ollama):** that streaming
  `/api/chat` honours `truncate: false` (a 400, not a silent cut, for an oversized chat); the
  exact 400 wording still parses; `/api/ps` reports `context_length` for a loaded model; what a
  busy Ollama really returns (503 body? 429?) and that a cold start ("connection refused" while
  Ollama starts) is retried; how close the calibrated estimate is to `prompt_eval_count` on a
  few models (the 30 % backstop must not fire on normal replies); that chat templates accept
  the summary as a user message; Ollama's default context on the installed version (4096
  assumed).
- **My remaining checks:** the first chat against the real Ollama, and a look at the real window
  (every screen since Phase 2 was checked only in the preview bundle and the hidden self-tests).
- **Small leftovers:** some width `@media` rules still overlap the width classes; typed errors in Rust (start from
  `bridge_util.rs`); reply branching; Monitor
  temperature/power history. Residual security risks are listed under Security review.

## Conventions for the next agent

- Add a metric source by implementing `observatory_core::telemetry::Collector`; never query
  hardware on the UI thread. Format every value through `readings` (dash for missing,
  GiB = 1024³). The core's tests are in `crates/observatory-core/tests/`.
- Adding a Tauri command: follow `docs/ADDING-A-COMMAND.md`. How the parts fit:
  `docs/ARCHITECTURE.md`.
- Write the failing test first and record the red output in the commit message.
- The egui conventions that used to be here (`PageId`, `pages::planned`, the kittest notes, the
  off-screen rasterizer) applied only to the egui app, retired in S7a (tag
  `rollback/pre-egui-removal`; code on `telemetry-stages-0-3`).
