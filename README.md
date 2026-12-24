# Observatory v0.6.0 (preview)

**Your local AI, fully in view.**

Observatory is a desktop app for running AI models on your own PC, for Windows and Linux. It
chats and codes with the models in your own [Ollama](https://ollama.com), shows what your
graphics card is doing while they work, and shows you exactly what was sent to the model and
why. It is free, open source, and has no accounts and no cloud services.

**What is different about it**

- **It knows your PC.** It reads your graphics card and memory, tells you which models fit, and
  suggests settings for them. A quick test measures each model's real speed on your machine.
- **Nothing is hidden.** "What was sent" rebuilds the request behind every reply. Reply details
  show speed and an estimate of the energy used.
- **A coding agent you stay in charge of.** It asks before it changes files or runs programs,
  five permission modes set how much it may do, and every file change can be undone.
- **It gets out of the way of your games.** Game mode pauses agent work and frees graphics
  memory when a game starts, then carries on afterwards.

**This is a preview.** I built it for my own PC and a few friends are testing it. Expect rough
edges, and please report what you find in Issues.

## Get it

1. Install [Ollama](https://ollama.com) (Observatory's setup can do this for you on Windows).
2. Download the latest installer (Windows `.exe`) or package (Linux `.deb`) from
   [Releases](https://github.com/Zeadows/Observatory-releases/releases/latest).
3. Run it. The first start walks you through picking a model that fits your PC.

The Windows installer isn't code-signed yet, so Windows may show "Windows protected your PC".
Choose **More info**, then **Run anyway**. Each release lists SHA-256 checksums if you want to
check the file first. There is no Mac build.

## What leaves this PC

By default chat goes only to Ollama on this PC (`127.0.0.1`). Observatory reaches anything else
only in these cases:

- **Ollama on another computer**, if you add its address in Settings › Model. Requests to its
  models carry what the chat sends (see the table below), and tool results once you allow it
  workspace access. Ollama has no login and HTTP is not encrypted. The app asks before saving
  an address it can't verify as local or private.
- **Your own server**, if you add its address in Settings › Model: a program that offers the
  OpenAI chat API, such as llama.cpp's `llama-server`. It must be on this PC or your own network;
  internet addresses and cloud services are refused, and API keys aren't supported yet. It has only
  been tested with stand-in servers so far. A server on
  another computer follows the same rules as Ollama there. Observatory can't see whether a server
  passes requests on to an online service, so check how yours is set up.
- **Model search** (Models › Discover) asks ollama.com and huggingface.co, only when you search.
  Downloads go through Ollama.
- **The update check** makes one check with github.com at start-up (GitHub hands the request to
  its file server, `githubusercontent.com`), only after the app has told you about it. Settings ›
  General › Updates can turn it off. On Windows a signed installer is downloaded and run only as
  that setting says, and never without asking before it installs.
- **Installing Ollama** from the setup downloads its installer from ollama.com when you click
  Install (Windows).
- **Programs that Coding runs** (tests, builds) run with your account's permissions
  and can read any file your account can. On Linux with Landlock (kernel 5.13 or newer) the
  system keeps their changes inside your workspace folders and blocks the network. Before kernel
  6.2 they can still empty files elsewhere. There is no setting for other folders yet: to let
  commands change one, such as a shared build folder, add it to the workspace. One way round
  that is open on almost every system today: a program can ask another one that is already
  running, such as Docker or the desktop's service manager, to do something for it. Settings ›
  Developer › Command limits › Block local connections closes it, and breaks some tools. On Windows
  nothing does that yet: they can change other files and reach the network. Each command's
  details say what was limited and how.

Direction: `docs/VISION.md`. Plan: `docs/ROADMAP.md`. Current state and next steps:
`docs/HANDOFF.md`. How it fits together: `docs/ARCHITECTURE.md`. Adding a command:
`docs/ADDING-A-COMMAND.md`. Releases: `docs/RELEASING.md`.

The app is built with Tauri 2: a Rust core and a plain JavaScript page with no build step.

## What it does today

- **Chat** with models in Ollama on this PC or on another computer, or on your own server. You can attach files (PDFs
  are read with pdf.js), use skills and open a side chat. Chats start in **Chat Only**, where the
  model has no workspace tools (it can still load a skill you turned on). **Coding** (also called
  Developer mode) lets the model read and change files in folders you add and run programs on
  this PC; see [What each mode can do](#what-each-mode-can-do). Previews of HTML replies are
  sandboxed. "What was sent" rebuilds the request behind each reply: images show as
  placeholders, and a very large request is kept only as a summary. Chats can be pinned,
  searched (Ctrl+F, Ctrl+Shift+F) and exported as Markdown or JSON.
- **Models** lists installed models, tests their speed and tool calls on this PC, estimates
  whether a model and its context fit your memory, and finds and downloads new ones.
- **Monitor** shows CPU, memory, GPU and VRAM over 1, 5 or 15 minutes, lists loaded models and shows GPU temperature and power
  when the driver reports them. Reply details include an estimate of board energy.
- **Library** manages skills, plug-ins (local MCP servers, off by default), and knowledge
  collections: files and folders on this PC that a chat may search when you turn them on with its
  Knowledge button. The reply lists the passages used. **Library › Memory** keeps short notes
  about you and about each project, which chats use when they fit the message. It is off by
  default, and nothing is saved unless you write it or approve it.
  Custom instructions are in Settings › General. **Labs** is
  optional and previews experimental features. The first is **Workflows**: a job built from boxes
  joined by wires, such as reading a folder, asking a model and saving a report, run on this PC.
- **Settings** has these tabs: General, Model, Generation, Appearance, Profiles, Interface, Developer, Usage
  (disk space and per-model totals) and Data (back up, restore, trash, Undo records and delete).
- **Ctrl+K** opens a command palette with every page, action and chat.

Planned areas are listed on the Roadmap page. They never appear as working navigation.

## What each mode can do

Each chat has a profile. New chats start as Chat Only; you can change the default in Settings ›
Developer and each chat's own choice in its header. A change that allows more needs a
confirmation window shown by the app. Chat + Web and Coding + Web are listed but can't be chosen:
there is no web backend.

| Profile | Model on | Reads | Changes | Runs | Sent to the model |
|---|---|---|---|---|---|
| Chat Only | this PC | nothing (it can load a skill you turned on) | nothing | nothing | the chat so far (older messages as a summary if you made one), attachments, custom instructions and skills you turn on |
| Chat Only | another computer | the same | nothing | nothing | the same, over the network. When an existing chat moves there, Observatory asks before sending earlier messages or files that were for another machine |
| Coding | this PC | files in the workspace folders you add, without asking by default: up to 20 lookups a reply (Settings › Developer allows up to 50; the effort level and its step limit can stop it sooner). Lookups skip files named like keys, `.env` or passwords, hidden files and links. Other files can still hold private text | files in those folders, as the permission mode allows. Each change is checkpointed for Undo | programs in a workspace project after you approve, or when a saved approval or (in Auto) project trust matches | the above, plus what it read, folder paths, command output and, when Observatory finds them, a project map and excerpts |
| Coding | another computer | nothing until you allow reading for that address in Settings › Model | nothing until you allow changes for it | nothing until you allow commands for it. Auto then asks before each project check; Bypass acts as Manual | the chat, attachments, custom instructions and skills as above, the paths of the folders you allowed it, what it was allowed to read, and the output of commands it was allowed to run (even without a Read grant). No automatic project excerpts |

Programs that Coding runs aren't held to the lookup filters: they can read anything your account
can. The table's "Changes" column is about the model's file tools. What a program can change
depends on the system. On Linux with Landlock: only the workspace folders you added (for another
computer's model, only those you allowed it to run commands in), Observatory's own folder for
temporary files and caches, and shared memory, unless it asks another running program to act for
it (see above). Elsewhere: anything your account can. Open a
command's details to see which it was.

Permission modes apply to Coding chats. The default is **Manual**.

- **Manual** asks before each change (Settings › Developer › Approving changes can ask once per
  reply instead) and before each command unless an approval applies.
- **Accept edits** makes changes without asking and asks before commands unless approved.
- **Plan** only reads and runs restricted read-only Git commands, then proposes a plan.
- **Auto** makes changes without asking (it asks before deleting a folder), follows your rules
  for commands and runs recognised tests, builds and checks in trusted projects without asking.
- **Bypass permissions** works for one chat only and is never saved as a default. It skips
  prompts for eligible changes and commands after the safety checks.

In every mode, saved deny and ask rules still apply, and nothing outside the workspace folders is
read or changed by the model's file tools.

**Resetting.** Settings › Developer has a Reset for the default permission mode, and lists saved
permissions, command approvals and trusted projects, each with a button to remove it. "Allow for this
chat" approvals end when Observatory closes. Turning the connection to another computer off in
Settings › Model forgets its approval and workspace access. When another computer changes files
or runs a command (other than read-only Git), this PC's project trust and command approvals are
removed for every project, in the workspace or not, since one project can load another's files.
A command that would have run on that trust or approval asks again and says files may have
changed, even for a folder you add back later or one brought back by a restore (also one that
was cut off partway). A trust, command or change card that was already waiting can't be
approved after that, and nothing can be trusted, allowed or started while that computer's step
is still running. An approval is checked once more as the program starts, so a change in
another chat between your answer and the start stops it. Three things don't ask again: a chat in
Bypass still runs eligible commands after the safety checks, Auto and Plan still run restricted
read-only Git commands, and a change that reaches a project only through something outside your
folders (a dependency or another program, say) isn't detected.

**Earlier messages and another computer.** The choice to include or leave out a chat's earlier
messages is kept per chat and per connection. A summary you save counts as this PC's text, so
it is asked about too before it goes to another computer, even in a chat that only used that
computer. If you cancel a later question in the same attempt and nothing is sent, the choice
you just made is put back. While a model on that computer is picked, a line above the message
box says what the open chat has saved for it, and **Ask next time** forgets it for that chat
and connection only, so the next message there asks again. Turning that computer's connection
off and on again in Settings › Model forgets the choice for every chat, along with its
workspace access.

**What Undo can't do.** Undo restores files that the model changed with its file tools. It can't
reverse what a program did: a build, a test, an install, files a command wrote or anything sent
over the network. It works only while the reply's copies are still kept, the file is still as
the model left it (or a later change to it is undone first), and its folder is still in the
workspace. Undo records are kept up to 256 MB or 300 replies, oldest removed first, and backups
don't include them. Only records Observatory can confirm it wrote are removed to make room, and
only the files each one names; a reply still saving a file is kept. When nothing else can go,
the change is refused with an "Undo records are full" message instead. If the Undo folder is a
link and holds anything Observatory can't confirm, nothing there is removed to make room.

## Where your data lives

By default everything is under `%APPDATA%\com.zead.observatory` on Windows and
`~/.local/share/com.zead.observatory` on Linux (the system's app data folder). The page's own
WebView storage is separate (on Windows under `%LOCALAPPDATA%\com.zead.observatory`): it holds
small page preferences such as the theme, the Settings tab, Monitor's view and Side Chat's "Can
see main chat" choice for each computer.

| What | Where | How to remove it |
|---|---|---|
| Chats and their attachments | `chats/`, `uploads/` | Delete a chat, or Settings › Data › Delete all chats. Both move to the trash. Files attached but never sent are removed after a day, when Observatory starts |
| The chat list | `chat-index.json` | Rebuilt from `chats/` whenever it is missing or out of date |
| Deleted chats | `trash/` | Removed at the first start 30 days after deletion. Settings › Data › Trash deletes one now or empties it |
| Undo records (copies of files before the model changed them) | `checkpoints/` | Settings › Data › Undo records and search vectors, by folder. A reply that changed several folders is listed under each, and deleting it removes its Undo for all of them (the dialog names them). Deleting a chat or emptying the trash doesn't remove them |
| Search vectors for Coding context | `workspace-embeddings/` | The same card. They are rebuilt when needed |
| Temporary files and caches of the programs Coding runs (Linux) | `sandbox/` | Temporary files go when the command ends. The caches stay until you clear them in Settings › Usage or end a project's trust |
| Saved permissions, command approvals, trusted projects | `settings.json` | Settings › Developer |
| Another computer's approval | `remote-ollama-approval.json`, `compatible-server-approval.json` | Turn the connection off in Settings › Model |
| "Allow for this chat" approvals, Side Chat's messages | memory only | Closing Observatory |
| Plug-ins you added, the key that seals your confirmations, and each one's own folder | `settings.json`, `plugins.key`, `plugins/` | Library › Plug-ins. Removing one deletes its folder |
| Skills, and a record of each skill load and change | `skills/`, `skills-audit.jsonl` (+ `skills-audit.old.jsonl`) | Skills in Library. The record moves to one older copy past 512 KB; delete the files by hand |
| Knowledge collections: the text of the files you added, cut into passages, with search data | `knowledge/` | Library › Knowledge: remove a file or folder, delete a collection, or delete all. Your own files are not touched |
| Memory: notes about you and about each project | `memory/` | Library › Memory: delete a note, or forget everything for a project or for all |
| Model test results | `model-tests.json` | Delete the file by hand. Tests run again when you ask |
| Automatic backups | `backups/` | The newest five of each kind are kept. Delete the folders by hand. Backups you make go where you choose |
| Exports | `exports/` | Delete the files by hand |
| Logs (never message text, prompts or file contents) | `logs/`, or `%TEMP%\Observatory\logs` when that folder can't be used | Rotated at 1 MiB with two older files kept. At start-up an older file not written for 14 days is deleted |
| Settings | `settings.json` | Change them in Settings. Many have a Reset beside them |

A backup holds chats, attachments, settings, skills, knowledge collections, memory and the trash. It leaves out logs, exports,
Undo records, search vectors and another computer's approval. Restoring on this PC keeps the Undo
records already here.

Settings › Usage shows how much space chats, uploads, collections and logs take, with Open folder and Copy path
buttons. Its speed divides each request's written tokens by that request's own writing time. A
request that sent no writing time is left out and named, and older replies that saved only
totals for several requests make the speed approximate (marked "about" or "~"). The export dialog has an Open folder button too.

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
| `crates/observatory-tray-icon` | No code: switches on Tauri's tray icon (its `Cargo.toml` says why) |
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
