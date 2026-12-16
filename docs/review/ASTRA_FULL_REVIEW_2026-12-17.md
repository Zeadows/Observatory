1. Keep building Observatory as a way to see, control and verify work done by local AI.
2. I would hold the next public build until the safety and reporting gaps below are closed.
3. Side Chat can send a local conversation to a different computer without naming it before Send.
4. A remote model can inherit local file and command permissions, including trusted project runs.
5. A passing test can hide another suite’s failure, and Usage drops earlier model calls.
6. The strongest feature is the record of what each model saw and why.
7. Hardware readings and load checks help people choose a model their PC can handle.
8. Backups, change recovery and a substantial offline test suite give the project a solid base.
9. The README still calls Developer mode read-only even though it can edit files and run programs.
10. Fix those trust gaps before adding more agents, creative tools or automation.

# Observatory full review · 17 December 2026

Reviewed `main` at `6b43fe811d7febb22ca9789942722c7d9d5ff703`, workspace version 0.5.1 plus unreleased work. Paths and lines refer to that commit. “Delivered” means a connected implementation supported by code inspection and, where indicated, automated checks. I did not open the app. I distinguish reproduced results, deterministic code paths and earlier measurements throughout.

## 1. What it actually does and why it is worth keeping

Observatory is a desktop control panel for someone who delegates work to an Ollama model. You choose a model, see whether it fits your PC, chat with your files, and optionally let it inspect or change a project and run checks. The same app records what the model received, which actions were allowed, how long inference took and what the GPU was doing. You can inspect a diff, undo a recorded edit, reopen an earlier answer and back up the conversation. The product is most valuable to someone who can judge the result but needs convincing evidence before accepting what the model says it did.

**Yes, with a narrower goal.** The most compelling demo is a real task from start to finish. Choose a model that fits, see which files it wants, approve a small change, see a check run against that change, compare cost and undo it. The owner should be able to answer “Did it work, what did it see, and can I get back?” without reading a terminal transcript. A dashboard of unrelated services will dilute that advantage.

**Alternatives.** I used the repository’s comparisons and harness code as positioning evidence, without contacting external services or testing rival products. Jan is the desktop chat comparison. Aider and OpenCode are the local coding comparisons. Someone happy with chat alone or a terminal agent already has good reasons to stay there. Observatory earns a switch if a non-programmer can connect an answer to its actual inputs, machine limits, approvals and lasting changes in one place. Do not repeat the exclusivity claim in `docs/architecture/research/2026-12-09-final-product-review.md:9`. These checks cannot establish what no competitor does. See also `docs/review/2026-12-09/05-ux-design-competitive.md:147-148` and `docs/bench/README.md:97`.

**Cut or defer.** Stop expanding the native harness into a general framework. Retain the local-model optimisations, permission enforcement, evidence and recovery. Let an optional OpenCode adapter prove the same evidence contract before building subagents or another workflow engine. Defer cloud inference, the system toolbox, activation graphics, characters, and browser or computer control. Leave creative graphs and rendering to tools such as ComfyUI and TiXL. Add an opt-in connection only when there is a specific job to observe. An MCP server is executable software and needs its own explicit trust decision. The integration principle in `docs/architecture/2026-12-11-engine-choices.md:6-11` makes more sense than the race to build a competing harness in `docs/architecture/2026-12-10-harness-plan.md:3-12`.

**What is missing most** is a reliable before-and-after account of one task. Before Send, show the receiving computer, material included and things it can do without asking. Afterwards, show changes still present, the exact checks still failing or missing, total measured cost, and what Undo can actually restore. Much of the data already exists.

## 2. Vision against the implementation

| Promise | Verdict | What is actually connected |
|---|---|---|
| Useful everyday local chat | Delivered | Streaming, stop, retry notices, attachments, previous answer versions, search and side questions. See `crates/observatory-ollama/src/chat.rs:10-18`, `app/src-tauri/src/uploads/service.rs:301-329`, `app/src-tauri/src/chat/bridge.rs:175-275` and `crates/observatory-chats/src/branches.rs`. |
| Make hardware limits useful | Delivered within supported hardware | The sampler publishes readings, pauses and joins. Missing GPU data has a reason. Fit can probe actual loaded context and step down after spill. See `app/src-tauri/src/telemetry/bridge.rs:67-74,154-222`, `app/src-tauri/src/models/fit.rs:327-393` and `models/service.rs:949-1045` under the same source root. No live GPU result was verified here. |
| Manage local models | Delivered for Ollama | Search, pull, tests and delete exist. The app distinguishes a remote machine whose memory it cannot measure. See `app/src-tauri/src/models/discover.rs:93-175`, `models/service.rs:478-515,604-652`, `app/ui/js/chat/fit.js:226`. No second runtime demonstrated. |
| Show exactly what was sent and why | Partial | Per-round stats, permissions, destination and reconstruction with a history fingerprint are unusually useful. Images become placeholders and oversized records can become summaries. “Exact request behind any reply” overpromises. See `app/src-tauri/src/chat/request_body.rs:37-57,358-389`, `chat/request_record.rs:38,690-744`, `app/ui/js/chat/sentfmt.js:58-68`. |
| Local by default and permanently loopback-only | Contradicted in part | Local is the default. A user can enable another HTTP(S) origin. Model discovery reaches external sites on request. Startup checks GitHub after disclosure unless switched off. See `app/src-tauri/src/remote_ollama.rs:30-55,377-400`, `updates/service.rs:224-246`, `updates/mod.rs:40-45`. Revise `docs/VISION.md` principles 1 and 10 and its L1–L4 table. Offline use after preparation remains credible. |
| Give small models useful context at measured cost | Partial | Effort budgets, local keyword and optional embedding retrieval, compaction, spent-context handling and a real benchmark exist. Embeddings can be selected automatically when installed. See `app/src-tauri/src/dev/effort.rs:43`, `dev/context/retrieval.rs:315-386`, `chat/service/turn.rs:377-410,888-899`. Usage misses cost. |
| Permissioned work and recovery | Partial | Real read/write/execute decisions, approval cards, checkpoints, staged restore and trash. Program side effects exceed the scope of Undo. Remote authority and trust renewal need work. |
| Customise, understand defaults, recover | Partial | Concrete reset controls for connection and command limits, appearance profiles, safe mode and settings search. Reset does not forget a remote approval. No evidence every setting or keyboard binding meets the promise. See `app/ui/js/pages/settings.js:431-487`, `app/ui/js/settings/commandcard.js:33-34,137-138`. |
| Unified external agents, creative services, persistent machine timeline, reproducible lab in the app | Missing as an integrated workflow | The bench is separate. A grant type explicitly has no subagent consumer (`app/src-tauri/src/permissions/grant.rs:14`). D18 and D20 are designs. The model catalog’s online search is distinct from giving the agent web access. |
| Lightweight all day and visually finished | Partial, owner review outstanding | Windowed history, paused sampling and designed empty states exist. See `app/ui/js/pages/monitor.js:156-163`. Earlier idle and large-history measurements remain open. No current visual acceptance inferred. |

## 3. Findings in order of consequence

High means a plausible unexpected disclosure, execution or false assurance in a supported workflow. Medium means a bounded reliability, retention or control failure. These are source traces unless a reproduction is specified. No live remote server, untrusted program or destructive test was used. Under this section, Rust app paths are relative to `app/src-tauri/src/` and UI paths begin at the repository root.

### H1 · Side Chat can change recipient without a pre-send warning

The main picker says “Model for the next reply” but also saves the global default (`app/ui/js/chat/models.js:144,157-166`). An existing main chat keeps its own model ahead of that default (187-194). Side Chat independently resolves the **saved default** on every send (`side_chat/service.rs:252-260,274-285,394-405`). Its composer checks reachability and sends the side history and optional main ID without showing a target (`app/ui/js/chat/side.js:175-189,197-225`). The recipient appears under a finished answer (`app/ui/js/chat/sidefmt.js:12-24,33-37`). The share switch persists in local storage (`side.js:18-30,310-312`).

**Failure.** Choose a previously configured remote model for one chat, reopen a chat whose main chip is local, then ask a side question with sharing on. The remote default receives side history, the main messages that fit and standing instructions (`side_chat/service.rs:286-337`). The sharing switch is genuine consent to include context, but the receiving computer is unclear. Raw attachment files are excluded from the main copy. No remote address is chosen on a fresh install.

**Fix.** Keep a one-chat pick separate from “Make default”. Resolve and show the actual side destination before sending, bind Send to it in Rust, and require a new sharing choice when it changes. Test local → remote → reopen local with old side messages.

### H2 · A new recipient inherits the chat’s local powers

Remote turns skip automatic workspace retrieval (`chat/service/turn.rs:377-381`). Explicit tools follow a different path. `chat/service/mod.rs:414-429` enables tools from profile, folders and model capability. `chat/tool_permissions.rs:23-39` includes changes and commands. The engine uses chat, tool and folder grants (`permissions/engine.rs:372-418`), with lookup prompts off by default (`crates/observatory-chats/src/settings.rs:322-326`). Project trust is runner and canonical path based (`permissions/mode.rs:159-177`). None of these decisions binds the grant to the receiving model server.

**Failure.** A tool-capable remote model selected in an existing Coding chat can request allowed file contents without another prompt. In Auto it can also change project code and run an already trusted project check (`permissions/engine.rs:471-486,529-548`, `dev/commands.rs:385-391`). The setup card warns about outgoing tool results and folder paths (`app/ui/js/pages/settings.js:431-436`). That disclosure does not explain inherited execution authority. Chat Only has no workspace access. Manual and saved denials still matter.

**Why prompt injection matters.** The app labels untrusted inputs and looks for suggested commands (`chat/service/request.rs:107-110,310`, `chat/service/agent.rs:6-63`). The latter is evidence, not an enforcement boundary. Approved programs run with user access. Environment filtering, executable rechecks and Windows job cleanup are useful but do not confine file or network access (`dev/commands/process.rs:382-411,450-481`, `permissions/model.rs:173`). Linux network restrictions are best effort (process.rs:591-669). A project test can execute code changed since it was trusted. This is a risk of delegated authority, not evidence of an active compromise.

**Fix.** Start each new remote origin with no workspace powers. Require a separate native decision for read, write and execution there. In Auto, prompt again before running newly changed executable project inputs unless a restricted runner contains the effects. Show the actual scope and limits of Undo on that decision.

### H3 · “Verified” can conceal a failure or a run with zero tests

`chat/service/agent.rs:321-349,409-425` takes the latest recognised launch per changed root. It does not require the runner that failed or the one requested. A recognised full command at the root with exit zero and no recognised skip count qualifies. Nothing requires evidence of a test actually passing. Even the requested-test comparison at 373-391 treats full Cargo invocations with different coverage flags as equivalent except for ignored tests.

**Failure.** In a mixed project, Cargo tests fail after the edit, then Node tests pass at the same root. The latest result wins. `app/ui/js/chat/verifyfmt.js:63-75` then skips all recognised test runs. I passed these two synthetic command records to the real JS formatter. It returned “Not verified: cargo test failed” with status `testsFailed` and the empty string with `verified`. That reproduces warning suppression. The Rust decision is a source trace. A successful zero-test discovery run can also qualify. A later file-changing command does not advance the revision recorded by `since_last_change` (394-407), which only sees applied structured edits.

**Fix.** Track each requested check by root, runner, coverage and revision. Retain unrelated failures until an equivalent rerun passes. Distinguish “command exited successfully” from “tests passed”. Invalidate evidence after potentially mutating commands. Existing same-runner tests at 515-541 should keep passing.


### H4 · Reset leaves durable network trust, and a changed HTTP peer is reported after sending

`app/ui/js/pages/settings.js:455,478-488` resets the connection to Off. `remote_ollama.rs:241-260,269-275,287-308` clears the setting but leaves the separate approval. Saving the same previously confirmed non-private address again skips native confirmation. Off does stop selection while off. A second issue is timing. For plain HTTP hostnames the code can remember an IP, but `request.send()` precedes capturing the actual response peer (581-588). The difference is calculated at 365-370 and displayed by `app/ui/js/chat/sentfmt.js:58-60`.

**Failure.** A reused hostname resolves to a different computer after approval. A private prompt can reach that computer before the owner sees “was … at approval”. This concerns configured HTTP, not a demonstrated TLS failure. Proxies and redirects are disabled, localhost is pinned and metadata addresses are filtered (82-96,119-161). Those protections should stay.

**Fix.** Provide an actual revocation on Reset. For sensitive HTTP traffic enforce the approved peer at connection time or require authenticated HTTPS. Do not send a body while the destination is uncertain. Use two fake servers to assert the unapproved server receives zero conversation bytes. Also handle the split save at 311-317. A failure writing approval currently returns an error after the new address has already been saved.

### M1 · Usage reports the last call as the cost of a whole reply

`chat/service/turn.rs:1025,1102-1105,2302-2312,2379` records each round, then copies only the last successful request into message stats. `data/usage.rs:185-227` sums those stats for visible assistant messages. `app/ui/js/settings/usage.js:192-196` says it covers every saved chat. Hidden answer versions and earlier rounds are absent from the totals. A stop or failure after a successful call also goes down the stats branch before stopped/failed classification.

**Failure.** A three-call turn with 1,000, 1,500 and 2,000 prompt tokens contributes 2,000 instead of 4,500. These are example inputs, not a measured run. Expensive tool loops look cheap. Compute a compact cumulative record before trimming, count outcomes separately and label incomplete legacy totals. Keep last-call speed separate from whole-task latency. Specify whether figures cover active answers or all attempts.

### M2 · Usage bypasses the normal chat read limit

The ordinary store enforces 32 MiB (`crates/observatory-chats/src/store.rs:577,602-624,644-645`). Usage enumerates names and calls unrestricted `fs::read` followed by lossy text conversion and parsing (`data/usage.rs:160-184,381`). If the directory cannot be listed, it returns an empty default. An oversized damaged chat rejected elsewhere still allocates its contents during Usage refresh. An inaccessible directory can look like an empty history. Use the same capped reader and expose partial results with counts and an actionable error. Test a limit-plus-one file and a listing failure. No large-file stress test was performed.

### M3 · Deleting history does not account for all project data

`paths.rs:82-85,109-110` and `chat/service/mod.rs:342-345` create separate stores for saved edits and workspace embeddings. Checkpoints contain **old file contents** and are evicted under space or task pressure (256 MiB or 300 tasks, `dev/checkpoints.rs:10-31,399-445`). Embeddings are derived vectors, capped per folder (`dev/context/retrieval.rs:21-22,265-269`). Chat trash moves chats and uploads (`data/trash.rs:1-18`). Neither store appears in the backup allow-list (`data/layout.rs:4-18`) or Usage inventory (`data/usage.rs:364-382`).

**Failure.** Permanently empty a coding chat from Trash or remove a workspace. Old source copies or derived data can remain invisible to the owner. Restoring the chat backup on another PC cannot bring back those Undo files. This is broader than the vector-cache item at `docs/BACKLOG.md:117-120`. Show sizes, retention and backup exclusions. Offer separate, confirmed cleanup and explain which Undo actions it sacrifices. Never silently delete recovery data.

### M4 · Removing restrictive rules is incorrectly classified as lowering access

`permissions/rules.rs:5-11` says the UI creates allows, but restored or hand-edited settings can contain asks and denials. `permissions/service.rs:214-237` removes one or all without a native decision. Compare `permissions/engine.rs:328-358,400-418`. With ordinary Coding defaults, deleting a saved deny can change a read from refused to automatic. This confirms a known H4 limitation in `docs/BACKLOG.md`. It requires an existing restrictive rule and a settings action. I found no route from model text to that action. Compare the resulting authority and confirm any increase, including Reset all.

### M5 · The user-facing safety description is materially false

`README.md:18-21` and `docs/ARCHITECTURE.md:114-126` describe read-only lookups. Compare `chat/tool_permissions.rs:18-39` and `permissions/model.rs:167-173`. The UI’s Coding profile description is much better than the public introduction. `docs/ROADMAP.md:23-32` still calls model and permission phases planned. `docs/VISION.md` still defers GPU and licence choices. `CHANGELOG.md:6-72` explains fine-grained harness changes while omitting the second-machine trust model. Someone enabling Coding from the README cannot reasonably anticipate its reach. Publish a short capability matrix for each mode and origin, data retention and the limits of Undo. Mark dated proposals historical.

## 4. Engineering quality and earlier reviews

**Architecture.** The telemetry, chat storage and Ollama crates have useful boundaries. Async bridge commands, an executable permission engine, strict preview policy (`app/src-tauri/src/preview/service.rs:199-245`), worker CSP tests (`worker_csp.rs:112-160`) and checked file handles (`dev/policy.rs:564,775-803`) are sound investments. Keep them. The primary maintenance risk is `chat/service/turn.rs:600-2454`. One function coordinates generation, budgets, approvals, editing, checks, retries, accounting and saving. It is easy for “last command”, “last edit” and “last successful model call” to diverge here. Extract a testable per-turn record of actions, revisions, costs and evidence first. Avoid a wholesale rewrite.

A provider trait exists (`crates/observatory-ollama/src/provider.rs:122-152`), but the main turn clones the destination client and calls `stream_chat_attempts` directly (`chat/service/turn.rs:611,933`). Side Chat also uses the destination client. Treat the provider abstraction as partial until another adapter can preserve cancellation, retries, permissions and the request record without editing the loop.

**Error handling and interaction.** The `save_failed` event keeps the reply visible and supplies a reason (`turn.rs:2436-2448`). Main Chat retains an unavailable destination instead of silently substituting another model (`app/ui/js/chat/chatfmt.js:189-200`). The Monitor explains why zoom is disabled with no readings. Side Chat needs that same care before Send. Review the approval bar at narrow width with long paths, risk text and large type. I did not assess its appearance or keyboard behaviour in a window.

**Earlier findings checked against current code.** The two reviews reuse finding numbers. They describe different apps.

| Earlier finding | Current judgment |
|---|---|
| December 8 engineering audit F1–8, F11–15, F17–19 | The egui startup and dead screens are retired. The new sampler has a stop-aware wait and joins on drop (`crates/observatory-core/src/telemetry.rs:228,329-359`). The bridge publishes snapshots, pauses GPU sampling and shuts down. Integration tests, CI and real page modules exist. This supersedes the original dead-sampler diagnosis. It does not prove every screen is polished. |
| December 9 final report F1, F5–9, F17 | Compact records, capped saves, indexed chat summaries, branches and explicit save failures are real (`chat/request_record.rs:540-574`, `crates/observatory-chats/src/index.rs:294`, `store.rs:620-645`, `branches.rs`). The old per-message history duplication was addressed. M1–M3 identify limits outside that fix. |
| F2–4, F10, F18–19, F21–22 | Data lock and cross-process tests exist (`lifecycle/lock.rs:31,67-99`). Staged restore verifies a manifest, makes a pre-restore backup and journals rollback (`data/restore.rs:1-32`). Trash and notice files exist. The LOCAL import was retired. Installer upgrade, restart recovery and real WebView behaviour remain unverified here. |
| F11–15, F20 and later H4/H5 ledger | Bounded announced retries, native raises for sensitive choices (`permissions/service.rs:164-185,500-511`), worker restrictions, telemetry pause and IPC consistency checks (`security_tests.rs:941`) exist. Provider coverage and universal confirmation are partial. The earlier loopback-only conclusion in `docs/review/2026-12-09/03-providers-agents-security.md` no longer applies. |
| F16 and performance report 11 | Search, version navigation, status text and empty states are in code. The prior 20,000-chat index rebuild took 5.1 s, paused CPU was 1.5–2.8% of a core against 0.3%, and the page payload estimate exceeded target (`docs/review/2026-12-09/11-performance-remeasure.md:214-221`). Those are historical figures, not current measurements. The old import timing is no longer a useful release gate. |

**Evidence of model quality.** The latest complete paired report I found, `docs/bench/2026-12-12-after-5e-batch2.md:3-37`, records 34/76 passes after versus 37/76 before, zero context cutoffs versus six before, and 33 failures exhausting steps. That supports better context handling without evidence of higher task success. The report’s zero false verifications in that sample does not cover H3. The bench invokes the real chat service with a test-only confirmer (`app/src-tauri/src/bench/mod.rs:194-236,485-504`). It is useful evidence about model output under a defined policy, not proof of safe unattended operation. `bench/bench.py:1906-1909,2008-2027` already computes cost per pass. Use that measure for product decisions.

## 5. Public readiness

**Hold the next promoted build.** The private-to-public plan and the checked-out history disagree. `docs/HANDOFF.md:5-7,189-196` describes a fresh public start and archived earlier history. Locally, HEAD has one root, `5ca6d57` dated December 11, and 203 reachable commits. All local refs together reach 1,618 commits. The checkout is not shallow. This supports a history split. It cannot establish what is published, private, deleted or downloadable. I did not contact a host. If a further clean start is intended, export an allow-listed tree into a single new root. Never mirror every local ref. Decide whether the existing release endpoint (`app/src-tauri/src/updates/mod.rs:40-45`) is still the intended channel.

- **Personal setup.** The shipped default model is empty and initial mode is Chat (`crates/observatory-chats/src/settings.rs:63-67`). I found no tracked bench work or capture directory in the filename checks. The calibration report still identifies a custom benchmark tag, model fingerprint, context and seed (`docs/bench/2026-12-12-calibration.md:9-11`), and `docs/HANDOFF.md:44-53` discusses private diagnosis and local tuning. These are experiment details, not proof of an entire personal inventory. Under the owner’s stricter rule I would keep machine-specific notes and aliases outside the public tree, and publish reproducible generic recipes and aggregate measurements. Review or omit the 42 historical PNGs under `docs/review`. I did not clear their pixels or metadata for release.
- **Secret screening.** I checked filenames across local refs for environment files, credential stores, private-key names and common key/container extensions. No matches in that set. A Git history pattern check emitting only commit IDs and filenames flagged four changes to one research Markdown file with a loose pattern. A second scan requiring a leading token boundary and full private-key header syntax matched zero changes. No matched values were printed or inspected. Treat the broad hits as unresolved pattern noise, not proof of a leak or a clean bill of health. No coverage of unreachable objects, remotes, binary content or arbitrary secret formats.
- **Licensing.** Dual MIT/Apache-2.0 files, platform-specific notices and text inventories exist. The generator includes PDF.js, Adobe CMaps, KaTeX and Prism (`scripts/update-third-party.ps1:242-247`). Both committed inventories matched. The generator reported five crates without their own licence file on each target. Review those entries before distribution. The Windows notice also lists five MPL components. These counts do not establish that the two sets coincide. The Linux AppImage notice explicitly includes GPL/LGPL libraries and points to sources and release-specific versions (`THIRD-PARTY-SYSTEM-LIBRARIES-linux.md:3-27`). I did not verify the actual archive, source availability, binary notices or licence compliance. No missing top-level licence was found.
- **Release automation.** The backlog’s Linux signing problem is still present. `scripts/publish-release.ps1:223-246` requires signing capability whenever a Linux directory is supplied and removes the previous signature before regenerating it. A publish-only operator cannot reuse a signed handoff. Separate signing from publication and verify the exact artifact and signature before reuse. The installer Sandbox configuration disables networking (`tools/sandbox/observatory-test.wsb:15`). It is an installer test kit, not the Coding runtime’s sandbox.

## 6. Verification performed

Windows PowerShell, Rust 1.100.1 and Node 24.19.0. The initial and pre-report Git status were clean. All builds used existing caches. Tests and builds used ordinary generated outputs and disposable fixtures. The report is the only new repository document.

| Command | Observed result |
|---|---|
| `cargo fmt --all --check` | Passed |
| `cargo check --workspace --locked --offline` | Passed |
| `cargo test --workspace --locked --offline` | 921 passed including one doctest, 0 failed, 12 ignored, including helper entry points, live Ollama, installed-program and bench tests |
| `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` | Passed |
| `node --test "app/ui/tests/*.test.js"` | 483 passed, 0 failed, 0 skipped |
| `cargo build -p observatory-app --release --locked --offline` | Passed |
| `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/update-third-party.ps1 -Check` with Cargo offline | Passed for Windows (286 crates) and Linux (328 crates). All four generated files matched. |
| `python -B -m unittest discover -s bench -p "test_*.py"` with temporary storage under target and Cargo offline | 35 passed. Warnings concerned temporary fixture result locations. |
| In-memory Node module probe of `unverifiedText` with failed Cargo and passing Node records | Reproduced H3’s missing warning, independent of DOM rendering. |

I did not run the combined `scripts/check.ps1`, hidden-window WebView self-tests that write additional reports, installer safety or publication dry runs, Sandbox, Linux builds, package inspection, live inference, GPU tuning, downloads, remote-server trials, advisory lookups or a visual review. CI’s Windows job runs Rust, UI, build and notices (`.github/workflows/ci.yml:84-96`). The Python benchmark tests are absent from that workflow. A passing build does not establish containment, successful real-world coding, licensing clearance or visual approval.

## 7. Ten next steps, in priority order

Agent-hours include implementation, focused regressions and documentation. They exclude owner acceptance, hardware runtime and any independent legal review.

| Order | Work and acceptance condition | Agent-hours |
|---|---|---:|
| 1 | Separate per-chat selection from defaults. Display and bind Side Chat’s destination. Never carry shared context to a changed recipient without confirmation. Cover the H1 sequence with two fake endpoints. | 8–12 |
| 2 | Bind workspace and execution grants to the receiving origin. Default a new remote recipient to Chat Only. Confirm removal of restrictive rules and test profile, mode and restore transitions. | 14–22 |
| 3 | Revoke saved approval on Reset, make the two-file save failure recoverable and enforce peer trust before transmitting. Assert zero body bytes reach a changed peer. | 10–16 |
| 4 | Require renewed approval for trusted checks after changes to executable inputs. State the host access and Undo limits on the card. Exercise a harmless changed-project fixture on both platforms. | 12–20 |
| 5 | Extract revision and check evidence from the turn loop. Cover mixed runners, zero discovery, narrower flags, mutation after a pass and retries. Derive the UI warning from that same evidence. | 12–18 |
| 6 | Correct README, architecture, roadmap, in-app descriptions and release notes together. Show one truthful table of each mode’s access, recipients, defaults and resets. | 4–7 |
| 7 | Store and total every model round. Count stops separately. Cap Usage reads and show incomplete history. Test three rounds, alternate versions, an unreadable folder and oversized files. | 10–16 |
| 8 | Inventory checkpoints and vectors in Data. Add explicit cleanup per workspace and make backup exclusions and lost Undo capability visible. Test trash, restore and cleanup independently. | 10–16 |
| 9 | Prepare a clean release candidate from approved files. Review screenshots and benchmark details, validate both package inventories, verify previously signed Linux inputs and perform offline upgrade/restore checks. | 12–20 |
| 10 | Add bench unit tests to CI and rerun the everyday comparison with one variable changed at a time. Report first-token delay, total tokens, seconds per pass, false assurances, idle CPU and cold large-history performance. | 8–14 |

**Owner review.** Most useful first check when a window is appropriate is switching between a local main chat and a remote default. Can you tell which computer will receive the next side question and what it can do? Then review a mixed test failure, a long approval path at large text, a missing GPU and a restored chat without its Undo files. Those are the moments where a working feature either earns trust or loses it.
