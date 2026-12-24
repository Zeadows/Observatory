# Observatory architecture

A short map of how Observatory fits together, written 2026-12-09 (stage S7a) and checked
against the code on 2026-12-17. Each section points at the code and the longer documents. What
each mode can read, change and run, and where data is kept, is in one table in the
[README](../README.md#what-each-mode-can-do). Day-to-day state is in [HANDOFF.md](HANDOFF.md);
direction in [VISION.md](VISION.md); the command shapes in the
[chat contract](architecture/2026-12-09-phase2c-chat-contract.md).

## The big picture

```
  app/ui (the page: plain HTML, CSS and JavaScript modules, no build step)
        |   window.__TAURI__.core.invoke(...), Channels, the `telemetry` event
        |   only commands granted in capabilities/default.json; a strict CSP
        v
  app/src-tauri (observatory-app: the Tauri 2 process, the Rust core)
        area/bridge.rs  thin #[tauri::command] wrappers  ->  area/service.rs  logic
        permissions/  the one authority for tool calls     applog/  the log
        |
        +-- crates/observatory-chats   chats, settings and uploads on disk (LOCAL's format)
        +-- crates/observatory-ollama  Ollama client and the InferenceProvider
        +-- crates/observatory-core    CPU/RAM sampler, history, readings, GPU, child processes
```

Dependencies point one way: the page calls the app, the app calls the crates, and the crates
never know about the app or each other's callers. The repository root is a virtual workspace
(the old egui root crate was retired in S7a; see
[the retirement plan](architecture/2026-12-09-egui-retirement.md)).

## The crates

| Crate | Job | Start reading |
|---|---|---|
| `crates/observatory-core` | Telemetry: the owned sampler thread, in-session history, display rules (dash for missing, GiB = 1024³), read-only NVIDIA readings from a supervised `nvidia-smi`, and `child.rs` (children in a kill-on-close job object). No GUI code. Its integration tests are in `tests/`. | [`lib.rs`](../crates/observatory-core/src/lib.rs) |
| `crates/observatory-ollama` | A loopback HTTP/1.1 client with an opt-in transport for another machine: models, streaming chat as normalised events, cancel, timeouts, retries; the request body (`truncate: false`); the `InferenceProvider` trait and its two implementations, Ollama and servers that speak the OpenAI chat API (`compat.rs`) | [`lib.rs`](../crates/observatory-ollama/src/lib.rs), [`provider.rs`](../crates/observatory-ollama/src/provider.rs) |
| `crates/observatory-chats` | Storage in LOCAL's byte-exact JSON format: chats, settings, uploads, the chat index, versions (`branches`), the LOCAL v1 layer; atomic, flushed writes | [`lib.rs`](../crates/observatory-chats/src/lib.rs) |
| `app/src-tauri` (`observatory-app`) | The app: window, commands, services, permissions, log, self-tests, installer config | [`main.rs`](../app/src-tauri/src/main.rs) |

## The app process

[`main.rs`](../app/src-tauri/src/main.rs) builds the Tauri app:
1. The single-instance plugin first (D1; skipped in self-tests), then the dialog plugin
   (used from Rust only; the page gets none of its permissions).
2. `generate_handler!` registers every command.
3. `setup` builds the main window in code (`worker_csp.rs`, so workers get their own CSP),
   runs start-up (`lifecycle/startup.rs`: data folder checks, the OS lock
   `observatory.lock`, the data manifest and any migration, then the services, whose start
   sweeps leftover temporary files) and hands the services to Tauri's state. A fatal start-up fault shows an error page instead of crashing.
4. On exit, `lifecycle/shutdown.rs` stops replies (saving partial text as stopped), the side
   chat, telemetry and `nvidia-smi`, and flushes the chat index.

Each area is one folder under `app/src-tauri/src/`: `chat`, `side_chat`, `settings`,
`skills`, `dev` (the Coding tools: lookups, file changes with their Undo checkpoints,
commands, workspace context and the path policy), `preview` (sandboxed HTML preview),
`uploads`, `knowledge` (collections a chat may search; it shares `retrieval.rs` with the workspace
context in `dev`), `memory` (notes about me and about a project; same shared ranking), `workflows` (Labs: the node graph's documents, boxes and engine), `data` (usage, backup, restore, trash, manifest, Undo records), `models` (installed
models, fit, tests, Discover), `local_ai`, `updates`, `diag` (app info, log export, self-test),
`telemetry`, `permissions`, `lifecycle`. `remote_ollama.rs` holds the connections
besides this PC's Ollama (Ollama on another computer, and my own server): addresses, approvals
and transport. Each has a thin
`bridge.rs` (the commands) and the logic beside it, tested on its own. Commands run their work
off the main thread through [`bridge_util.rs`](../app/src-tauri/src/bridge_util.rs), which
also logs every error with the command's name.

## The webview and the bridge

- The page is `app/ui`: `index.html`, `css/`, `js/main.js` → `shell.js` (sidebar, routes, Ctrl+K; S12a top bar in `titlebar.js`, status chip in `statuschip.js`)
  → `js/pages/*.js`, with `js/chat/*` and `js/settings/*` for their parts. No framework, no
  bundler. `build.rs` copies `app/ui` (without `tests/`) into `app/src-tauri/gen/ui`, which
  is what the exe embeds.
- The page reaches Rust only through **commands** (`invoke`), **Channels** for streamed chat
  events, and the `telemetry` event. A command must be listed in three places, which a test
  checks: see [ADDING-A-COMMAND.md](ADDING-A-COMMAND.md).
- [`capabilities/default.json`](../app/src-tauri/capabilities/default.json) grants exactly the
  app's own commands plus core events: no shell, filesystem, HTTP or dialog permission.
- Links in replies open in the default browser only after `external.rs` checks them.
- The preview of an HTML reply runs in a separate, locked-down frame (`preview/`).
- Maths in replies is drawn by vendored KaTeX (`vendor/katex/`, loaded on first use) and fenced
  code is coloured by vendored Prism running in a worker (`js/chat/prismworker.js`); the page
  builds both as DOM nodes, never HTML strings (`js/chat/richtext.js`).
- `app/preview/bundle.py` with `app/preview/mock.js` turns the page into one HTML file with a
  fake bridge, for looking at screens without the app.

## The data folder

One folder, by default `%APPDATA%\com.zead.observatory` on Windows and
`~/.local/share/com.zead.observatory` on Linux (Tauri's `app_data_dir`), or a temporary folder
in the self-tests. [`paths.rs`](../app/src-tauri/src/paths.rs) (`AppPaths::under`) names what
is inside, and a test fails if another module builds these paths. The exceptions are
`remote-ollama-approval.json` and `compatible-server-approval.json`, which `remote_ollama.rs`
names beside `settings.json`.

| Path | What |
|---|---|
| `chats/<id>.json` | one file per chat |
| `chat-index.json` | the chat list cache (S6a); rebuilt whenever missing, damaged or stale |
| `uploads/` | attached files, in LOCAL's layout |
| `skills/`, `skills-audit.jsonl` (+ `skills-audit.old.jsonl`) | my skills and their audit trail (moved to the older copy past 512 KB) |
| `knowledge/<id>/` | a knowledge collection (S16): `collection.json` (sources and one row per file) and one file of passages and vectors per source file; in backups. See `docs/architecture/2026-12-24-knowledge-collections.md` |
| `workflows/<id>/`, `workflows/picks.json` | a workflow (S17): `workflow.json` and `run-<id>.json` for its last 20 runs; `picks.json` holds the files and folders chosen for boxes; in backups. See `docs/architecture/2026-12-24-workflows.md` |
| `workflow-reviews.json` | what I agreed each workflow may do; not in backups |
| `memory/about.json`, `memory/project-<hash>.json` | notes about me and about each project (H7), one file per scope; in backups. See `docs/architecture/2026-12-24-project-memory.md` |
| `settings.json` | LOCAL's settings plus Observatory's own keys |
| `model-tests.json` | S13 local model test results, versioned and keyed by installed model digest |
| `logs/observatory.log` (+ `observatory.1.log`, `observatory.2.log`) | the structured log: rotated at 1 MiB; an older file not written for 14 days is deleted at start-up. If `logs/` can't be used, the log goes to `%TEMP%\Observatory\logs` with a warning |
| `exports/` | exported chats and diagnostics |
| `observatory.lock` | held locked while the app runs |
| `observatory-data.json` | the data manifest: store versions and migrations (S3) |
| `trash/`, `backups/`, `restore/` | 30-day trash (expired entries removed at start-up), automatic backups, a staged restore (S3), which a dry run checks against the data here first without writing anything |
| `checkpoints/` | Undo records: a copy of each file before the model changed it (H2); at most 256 MB or 300 replies, not in backups |
| `workspace-embeddings/` | rebuildable search vectors for Coding context (H5), not in backups |
| `sandbox/` | Linux: temporary files (`t/`, one folder per command) and caches (`c/`) of the commands the model runs; the only folder here they may write in. Not in backups |
| `plugins.key` | the random key that seals confirmed plug-ins (D20), so a copied or edited `settings.json` enables nothing; not in backups, exports or diagnostics |
| `plugins/<id>/` | each plug-in's own working and temporary folder (D20), deleted when it is removed; not in backups |
| `remote-ollama-approval.json` | another computer's address approval and workspace access, not in backups |
| `compatible-server-approval.json` | the same for my own server when it is on another computer |
| `downloads/` | the one-click Ollama installer while it runs (S8b) |

The WebView's own profile lives under `%LOCALAPPDATA%\com.zead.observatory` on Windows. Its
storage holds small page preferences (theme, Settings tab, Monitor view, Side Chat's "Can see
main chat" choice per computer, which other versions' commands were mentioned), apart from the data folder and not in backups.

## Chat storage format

A chat file is LOCAL's format version 1: `{ id, title, createdAt, updatedAt, messages: [...] }`
plus any keys LOCAL or Observatory added, written exactly as `JSON.stringify(value, null, 2)`
so an unchanged part stays byte for byte. Observatory's additions are extra keys that LOCAL
ignores: each assistant message's `request` (the compact "What was sent" record, S1a),
summaries (S5) and **versions** (S6a): `messages` is always the conversation shown; versions
not shown live under a top-level `branches: [{ parent, message }]`, absent when there are none,
so a chat without versions is identical to LOCAL's. What each feature does with them is in the
[branching note](architecture/2026-12-24-branching-and-replay.md) (S15). Files from a newer version open read-only.
Ids must match `^[a-f0-9]{24}$`. Every save is written to a temporary file, flushed and renamed;
a save over the 32 MiB read limit is refused. The full rules are in the
[chat contract](architecture/2026-12-09-phase2c-chat-contract.md) (sections S1a, S3, S5, S6a)
and [`local_v1.rs`](../crates/observatory-chats/src/local_v1.rs).

## The permission engine

[`permissions/`](../app/src-tauri/src/permissions/mod.rs) (S2b; D3, D17) decides every tool
call, in Rust, right before it runs:
- capabilities **Read, Write, Execute, Network**, each with a scope (a folder or a host).
  Read has the four lookups, Write the file-change tools (`dev/edits.rs`), Execute
  `run_command` (`dev/commands.rs`). Network has nothing behind it yet
- profiles **Chat Only** (default, no workspace tools; `load_skill` is offered when skills are
  turned on) and **Coding** (Read, Write and Execute in the
  workspace folders, also called Developer mode); **Chat + Web** and **Coding + Web** can't be
  chosen until a web backend exists
- permission modes for Coding (`mode.rs`): Manual (default), Accept edits, Plan, Auto, and
  Bypass for one chat only, never saved. Changes are further decided by the edit approval
  setting; commands by saved command approvals and, in Auto, project trust
- decisions deny > ask > allow; the default is deny; "Allow for this chat" approvals last for
  the session
- raising a profile, saving or removing rules and granting workspace access (to this PC or
  another computer) need a **native confirmation** shown by Rust, then a one-time token. A
  single call's approval (a lookup, a change, a command, trusting a project) is answered on an
  in-page card, which Rust checks again before the call runs (`chat/service/commands.rs`)
- nothing in a chat file, a model reply, a skill, tool output or an import can change a profile
  or rule
- grants are bound to the model server that receives the turn (H2): chat approvals, saved
  allow rules, command rules and project trust apply only to this PC's Ollama and to my own
  server on this PC. A model server on another computer starts with no workspace access; Read, Write and Execute each need their
  own native confirmation for that address, stored with its network approval in
  that connection's approval file and forgotten when the connection is turned off. With another
  computer, Bypass acts as Manual and Auto asks before every project check
  ([`remote_ollama.rs`](../app/src-tauri/src/remote_ollama.rs))

[`engine.rs`](../app/src-tauri/src/permissions/engine.rs) documents the evaluation order.
Web search is designed, not built: [D18](architecture/2026-12-09-d18-search-design.md).

Plug-ins (local MCP servers) are in `app/src-tauri/src/mcp/`:
[D20](architecture/2026-12-09-d20-mcp-design.md). Only `mcp/launch.rs` starts one, after checking
its files' hashes, and the permission engine decides each call. A plug-in is not confined: it
runs with my access. After a plug-in's result, every later command and change in the reply asks; in
Bypass they ask as soon as a plug-in's tools are offered. A stored confirmation counts only with a
seal made with this PC's `plugins.key`. On Linux a checked file isn't locked, so it could be
swapped before the start.

## The provider layer

[`InferenceProvider`](../crates/observatory-ollama/src/provider.rs) (S5, D21) is what the chat
needs from a model server: health, models, model details and context limits, loaded models, one
streamed turn with cancel, unload. It has two implementations: `OllamaProvider`, and
`CompatibleProvider` for a server that speaks the OpenAI chat API, with more detail from
llama-server's `/props`
([design](architecture/2026-12-24-compatible-server-connection.md)). `checked()` accepts loopback and explicitly configured self-hosted providers. The application validates and approves remote origins before supplying its Rust-side transport. It knows nothing about tools, permissions or
storage. The chat service builds one neutral request, in the shape Ollama takes, and
estimates the context before sending; `wire` turns it into the bytes for that server (unchanged
for Ollama). Main chat, Side Chat and summaries all stream through the provider. Model ids say
which connection they belong to (`@remote:`, `@server:`, `@remote-server:`; none is this PC's
Ollama), and managing models stays Ollama only. Only temporary failures before the first byte are retried (at
most three, shown), and the stats are saved.

[`local_ai/`](../app/src-tauri/src/local_ai/mod.rs) (S8a) is the Local AI On/Off control and
the setup's system check: it starts `ollama serve` as a child in its own Job Object, stops only
what it started (an outside Ollama is only told to unload), and asks Ollama to download a model
after a labelled click. The setup wizard's UI is in `app/ui/js/setup/`; every outside link is in
`app/ui/js/setup/links.js`. Since S8b it checks `ollama.exe`'s Authenticode signature
(publisher pinned to Ollama Inc., `observatory_core::signature`) before every start, and can
download and run Ollama's installer (`local_ai/install.rs`, Windows' own `curl.exe`) after the
same check.

[`updates/`](../app/src-tauri/src/updates/mod.rs) (S8b) checks GitHub for a newer Observatory
through `tauri-plugin-updater`, from Rust only (the page has no `updater:*` permission), by the
`updates.mode` setting, and installs a minisign-verified installer in NSIS update mode after
I approve it. What a check sends is in the module docs and the contract's "Stage S8b".

## The event log and the log file

- **Event log** ([`events.rs`](../app/src-tauri/src/events.rs), S5): an in-memory ring of 500
  events for this run (model loads, retries, errors, overflows, possible truncation,
  compaction, cancellations, permission decisions), shown in Monitor › Recent events through
  `diag_events`. No content: fixed wording, model names, counts and timings only.
- **Log file** ([`applog/`](../app/src-tauri/src/applog/mod.rs), D19):
  `logs/observatory.log`, one structured line per event (`<time> <LEVEL> <area> <event>:
  key=value …`), paths aliased (`%APPDATA%` …), credentials redacted, never message text,
  rotated at 1 MiB, kept 14 days. `OBSERVATORY_LOG_VERBOSE=1` adds detail, never content.
  `diag_export` writes a cleaned diagnostics file.

## Tests and self-tests

- **Rust:** unit tests beside the code in every crate, plus `crates/observatory-core/tests/`.
  `app/src-tauri/src/security_tests.rs` holds the cross-cutting security checks (including the
  three command lists), `release_tests.rs` the release plumbing (one version source). Tests
  that need the real Ollama are `#[ignore]`.
- **Page:** `node --test "app/ui/tests/*.test.js"`.
- **Self-tests:** the release exe run with `OBSERVATORY_SELFTEST_OUT=<file>` keeps the window
  hidden, renders the real page in the real WebView against a temporary data folder and an
  in-process fake Ollama ([`diag/`](../app/src-tauri/src/diag/mod.rs)), and writes a JSON report.
  `OBSERVATORY_SELFTEST_CHAT=1` adds a full chat turn and many page steps, checked against the
  stored files and the log. Neither touches real data or the real Ollama.

## The gate, CI and the installer

- **Gate:** `powershell -File scripts/check.ps1` runs fmt, clippy `-D warnings`, all Rust tests,
  the page tests, the benchmark's own unit tests (no models), the release build, both
  self-tests, the third-party files check, the uninstaller's data-safety test and a dry run of
  the publishing script, offline. It must end with "All checks passed".
- **CI:** [`.github/workflows/ci.yml`](../.github/workflows/ci.yml) runs the same steps except the
  self-tests, the data-safety test and the publishing dry run, on Windows, with actions pinned
  by SHA. That includes the benchmark's unit tests
  (`python -I -m unittest discover -s bench -t bench -p "test_*.py"`). A second job
  (S9) runs on Ubuntu 22.04: fmt, clippy, the Rust tests, the `.deb` and `.AppImage` build and
  both self-tests under xvfb, and uploads the packages.
- **Linux (S9):** the same app; what differs is behind `cfg(target_os = "linux")` in a few
  places: `observatory_core::child` (process groups and a parent-death signal instead of job
  objects), `win_fs.rs` (`O_NOFOLLOW`, `/proc/self/fd`, the mount table, `statvfs`),
  `external.rs` (`xdg-open`), `permissions/confirm.rs` (a GTK dialog), `local_ai/` (where
  Ollama is, an ownership check instead of a signature, the systemd service) and `updates/`
  (notify only). The page learns its system from `startup_status.platform` (`js/platform.js`).
  The list of differences is in HANDOFF (S9).
- **Installer:** NSIS through `cargo tauri build --bundles nsis -- --locked --offline` from
  `app/src-tauri`, with hooks in `app/src-tauri/nsis/` that keep data on upgrades and guard the
  optional data deletion. Everything about releases is in [RELEASING.md](RELEASING.md).
- **Third-party files:** `scripts/update-third-party.ps1` regenerates `THIRD-PARTY-NOTICES.md`
  and `THIRD-PARTY-LICENSES.txt` from the shipped dependency graph; both ship in the installer.
