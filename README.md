# Observatory v0.5.1 (preview)

**Your local AI, fully in view.**

Observatory is a local-first AI workstation for Windows and Linux. It chats with the models in your own
[Ollama](https://ollama.com) and shows what your PC is doing while they run. Chat uses Ollama on
`127.0.0.1` by default. If you configure another Ollama machine in Settings › Model, chat
requests for its models can include your messages, attachments and tool results. Ollama has no
login and HTTP is unencrypted. The app asks before saving an address it cannot verify as local
or private. GPU telemetry is read-only.
Direction: `docs/VISION.md`. Plan: `docs/ROADMAP.md`. Current state and next steps:
`docs/HANDOFF.md`. How it fits together: `docs/ARCHITECTURE.md`. Adding a command:
`docs/ADDING-A-COMMAND.md`. Releases: `docs/RELEASING.md`.

The app is built with Tauri 2: a Rust core and a plain JavaScript page with no build step.

## What it does today

- **Chat** with local models or Ollama on another computer. You can attach files (PDFs are read
  with pdf.js), use skills and open a side chat. Developer mode (Coding) can read and edit files
  in folders you allow and run programs on this PC. Another Ollama address needs its own approval
  to read files, change files or run commands. Undo covers checkpointed edits only.
  Previews of HTML replies are sandboxed. "What was sent" shows the exact request behind any
  reply. Chats can be pinned, searched (Ctrl+F, Ctrl+Shift+F) and exported as Markdown or JSON.
  They are stored as one JSON file each.
- **Monitor** shows CPU, memory, GPU and VRAM over 1, 5 or 15 minutes, lists loaded models and shows GPU temperature and power
  when the driver reports them. Reply details include an estimate of board energy.
- **Library** manages skills and standing instructions. **Labs** is optional and previews
  experimental features.
- **Settings** has these tabs: General, Model, Generation, Appearance, Profiles, Interface, Developer, Usage
  (disk space and per-model totals) and Data (back up, restore, trash and delete).
- **Ctrl+K** opens a command palette with every page, action and chat.

Planned areas are listed on the Roadmap page. They never appear as working navigation.

## Where your data lives

Everything is under `%APPDATA%\com.zead.observatory`:

| Folder | Contents |
|---|---|
| `chats` | Your chats, one JSON file per chat |
| `uploads` | Attached files |
| `skills` | Your skills |
| `exports` | Exported chats |
| `logs` | Log files. These never contain message text, prompts or file contents. |
| `settings.json` | Your settings |

Settings › Usage shows how much space chats, uploads and logs take, with Open folder and Copy path
buttons. The export dialog has an Open folder button too.

## Build, test, run

All commands work offline once the Cargo cache is populated. A fresh clone needs one online
`cargo fetch`. Run them from the repository root.

```
cargo run -p observatory-app --release --locked --offline    # the app, optimised
cargo build --release --locked --offline -p observatory-app  # the exe: target/release/observatory-app.exe

cargo fmt --all --check
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
cargo test --workspace --locked --offline
node --test app/ui/tests/*.test.js                           # page logic (Node 18+; list the files, not the folder)
```

### Self-tests (no window appears)

The release exe has two headless self-tests. Both run with the window hidden and write a JSON
report.

```
# The plain self-test: the page renders real telemetry. Exits 0 on success.
OBSERVATORY_SELFTEST_OUT=C:\path\to\report.json target/release/observatory-app.exe

# The chat self-test: a real chat turn in the real page against an in-process fake Ollama,
# in a temporary data folder. Exits 0 when every check passed (chat_verification.ok is true).
OBSERVATORY_SELFTEST_OUT=C:\path\to\chat.json OBSERVATORY_SELFTEST_CHAT=1 target/release/observatory-app.exe
```

Add `OBSERVATORY_SELFTEST_IDLE_SECS=30` to the plain self-test to measure idle CPU as well. The
chat self-test never contacts the real Ollama and never touches your data.

### Looking at the page without the app

`app/preview/bundle.py` turns `app/ui` into one self-contained HTML file with a mock bridge
(`app/preview/mock.js`). You can open that file in any browser:

```
python -I app/preview/bundle.py app/ui app/preview/mock.js out.html chat+open chat
```

The modes and flags are listed at the top of `mock.js`. When you add a JavaScript module,
also add it to `ORDER` in `bundle.py`, with dependencies before the modules that use them.

## Code map

| Path | What |
|---|---|
| `crates/observatory-core` | Telemetry: the sampler, readings, history and the GPU loop |
| `crates/observatory-ollama` | Ollama discovery, streaming chat and unload, using loopback by default |
| `crates/observatory-chats` | Chat, settings and upload storage in LOCAL's format |
| `app/src-tauri/src` | The app's Rust core. There is one folder per area (`chat`, `side_chat`, `settings`, `skills`, `dev`, `preview`, `uploads`, `data`, `diag`, `telemetry`). Each has a thin `bridge.rs` for the Tauri commands, and the logic sits beside it with its tests (`service.rs` in most areas) |
| `app/ui` | The page: `index.html`, `css/`, `js/` (`pages/` for each page, `chat/` and `settings/` for their parts, `dom.js` for the shared DOM helpers) and `tests/` |
| `docs/architecture/2026-12-09-phase2c-chat-contract.md` | Every command the page calls, with its shapes |

Each Tauri command must be listed in three places: `generate_handler!` in `main.rs`,
`COMMANDS` in `build.rs`, and `capabilities/default.json`.

## The old egui app

The original egui app (the former root crate) was retired on 2026-12-09; the repository root
is now a virtual workspace, so always build with `-p observatory-app`. The egui code is kept on
the branches `master` and `telemetry-stages-0-3` and at the tag `rollback/pre-egui-removal`. Its
tests that guard the shared core moved to `crates/observatory-core/tests/`. See
`docs/architecture/2026-12-09-egui-retirement.md`.

## Licence

Copyright (c) 2026 zead. Licensed under either of [MIT](LICENSE-MIT) or
[Apache-2.0](LICENSE-APACHE), at your option. Third-party components keep their own licences:
see [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
