# Review 07: gap review (what reports 01–06 did not cover)

*2026-12-09. Read-only. Scope: the eight gaps named in the brief. Findings already in reports
01–06 are referenced, not repeated. Every claim has a file:line; measurements were taken with
scratch scripts outside the repo (Node 22 against the real `app/ui/js/chat/markdown.js`, and a
scratch Rust probe linked against `crates/observatory-chats`, temp folders only).*

Test runs for this review: `cargo test --workspace --locked --offline` → **321 passed, 0 failed,
3 ignored** (the three live-Ollama tests). `node --test app/ui/tests/*.test.js` → **134 passed**.

Priority key: **P0** security, data loss, permission enforcement · **P1** persistence, backup,
recovery, integrity · **P2** installer, lifecycle, compatibility · **P3** context, inference
reliability, errors · **P4** UI and accessibility · **P5** extensibility.

## Summary

- **No new break of the security boundary was found.** Every tool call is checked in Rust at
  execution time; skills, attachments and imported chats cannot raise authority; the app opens
  no TCP port in a normal run; nothing stores secrets.
- **The most serious new finding is a UI freeze from untrusted text** (G1): the Markdown parser
  has several quadratic paths. 40 KB of `[` takes 1.8 s to parse, 80 KB of `[a ` 2.4 s, and the
  live renderer re-parses the whole reply on every animation frame. A degenerate or
  prompt-injected reply, or an imported chat, can hang the window, and the saved chat hangs it
  again each time it is opened.
- **Image size checks fail open** (G2) when the header cannot be read.
- **Settings that parse as JSON but are the wrong shape, or carry a UTF-8 BOM, are silently
  reset** on the next save (G3); a BOM is what Windows PowerShell 5.1 (`Set-Content -Encoding utf8`, `Out-File`) and older Notepad write.
- **Path resolution is spread over 11 places**, with two settings that live only in WebView
  storage (G7). **Start-up faults** behave four different ways (G6).

## Ranked findings

| # | Pri | Finding | Severity |
|---|---|---|---|
| G1 | P3 (availability; reachable from untrusted text) | Markdown parser is quadratic on several inputs; live re-parse per frame multiplies it | **High** |
| G2 | P3 (malicious attachments) | Image pixel limit fails open when the header is unreadable; the page decodes dropped images before any check | Medium |
| G3 | P1 | Wrong-shape or BOM-prefixed `settings.json` is reset to defaults with no set-aside copy (BOM case: set aside but still reset) | Medium |
| G4 | P0 (low) | `usage_get` and import accept UNC paths: an SMB connection (and NTLM hash) to any host; the folder walk is uncapped and uncancellable | Low–Medium |
| G5 | P0 (low) | Bare and `<…>` links skip the link check: a homograph `https://pаypal.com` shows as typed, with no host label and no question | Low |
| G6 | P2 | Start-up fault matrix: a `logs` *file* kills the app before any log exists; a `chats` file panics in setup with the window never shown; unreadable settings start the app but fail every turn; misleading OS error texts | Medium |
| G7 | P2 | Path resolution in 11 places, two settings (models folder, LOCAL path) only in `localStorage`, data in Roaming | Medium (maintainability) |
| G8 | P2 | Self-test TCP listeners and the fake Ollama ship in the release binary, gated by environment variables only | Low |
| G9 | P3 | Thread and process ownership: chat and side-chat threads are detached and nobody stops them at exit; long blocking commands (import, usage walk, list/search) cannot be cancelled | Medium (01 F4/04 cover parts) |
| G10 | P4 | A third UI source of "Developer mode is on" (`emptystate.js:65`) ignores refused folders and the model's tool support | Low |
| G11 | P4 | File names keep bidi and zero-width characters (display spoofing) | Low |
| G12 | P5 | Command wrappers are not tested through IPC; only ~10 of 51 commands are exercised end to end, by the chat self-test | Medium (regression risk) |
| G13 | P5 | Limits are duplicated in JS and Rust with no drift test | Low |
| G14 | P5 | No credential store exists; design recorded for future provider tokens; ids use `RandomState`, not a CSPRNG | Info |

---

## Part A: the eight areas

### A1. Malicious Markdown and HTML (model replies, imported chats)

**Where it is:** `app/ui/js/chat/markdown.js` (parser → plain tree), `app/ui/js/chat/render.js`
(tree → DOM via `createElement`/`textContent`, tag allow-list `MD_TAGS` at `render.js:13-17`).

| Concern | Evidence | Verdict |
|---|---|---|
| HTML injection | Raw HTML stays text (`markdown.js:1-4`); `el()` throws on tags outside `MD_TAGS` (`render.js:19-25`); no HTML-string API anywhere (tests `chat.test.js` "chat code never uses HTML-string APIs", `polish.test.js`, `tools.test.js`, `preview.test.js`) | **Sound** |
| Link schemes | `safeHref` allows only `http:`/`https:`, refuses control chars and whitespace, refuses relative URLs (`markdown.js:15-31`); checked again in `linkEl` (`render.js:28`) and again in Rust (`external.rs:81-113`, refuses `@` userinfo at `:46`) | **Sound**. `data:`, `javascript:`, `file:` never become links |
| Images | Never loaded; rendered as `[image: alt]` reference (`markdown.js:215-226`, `render.js:68-72`) | **Sound** (no zero-click beacon) |
| Code blocks | `pre > code` with `textContent` (`render.js:113-115`); language label cut to 30 chars (`markdown.js:384`) | **Sound** |
| Deep nesting | Inline recursion capped at depth 8 (`markdown.js:172`), quotes at 6 (`:401`), list levels at 4 (`:453`), Rust JSON recursion limit 128 for stored chats (report 02) | **Sound** (measured: 40,000 `>` parses in 0.9 ms) |
| **Very long input / ReDoS** | See G1. Quadratic scans in `findBracketEnd` (`:137-153`, called from every `[` at `:228-229` and `![` at `:215-216`), `_` closing search (`:291-303`), and backtracking in `FENCE` (`:315`: `[^`\s]*` then `[^`]*` overlap) and `TABLE_SEP` (`:320`: `\s*\|?\s*` overlap). `LiveMarkdown.update` re-parses the full text and `JSON.stringify`s every block on each frame (`render.js:224-239`) | **Defect (G1)** |
| Deceptive links | `linkCheck` compares the words' claimed host with the real host for `[words](url)` only (`markdown.js:70-81`, applied at `:235`); deceptive links ask before opening (`replyactions.js:40`). Bare URLs (`:259-270`) and `<url>` (`:247-257`) get no check | **Gap (G5)**. Userinfo tricks (`http://paypal.com@evil.io`) are refused by Rust, so they fail safe |
| Nested links | `[https://a](https://b)` produces a link node inside a link node (measured), i.e. `<a>` inside `<a>` | Cosmetic, P4 |
| HTML preview content | The Preview button takes the code block's `pre` text from the DOM (`replyactions.js:133-136`), sanitises it in the page (`preview.js:68-72`, `preview-sanitize.js`), Rust re-checks it (`preview/check.rs`), serves it on `http://preview.localhost` with `sandbox` CSP into `<iframe sandbox="">` | **Sound** (covered in depth by report 03 and the chat self-test isolation probe) |

**Measurements (Node, real parser, one parse each; the live renderer repeats this every frame):**

| Input | 20 KB | 40 KB | 80 KB |
|---|---|---|---|
| `[` repeated | 860 ms | 1,791 ms | — |
| `[a ` repeated | 185 ms | — | 2,389 ms |
| `_a ` repeated | 948 ms | 3,115 ms | — |
| fence line ```` ```aaaa…` ```` (one line) | 238 ms | 982 ms | — |
| table header then a line of spaces ending in `x` | 278 ms | 1,033 ms | — |
| `[x](` repeated | 214 ms | 478 ms | — |
| `*a`, `~~a`, `_` runs, `*` runs, `<` runs, bare URLs, 40-deep lists | all < 10 ms | | |

Replies may be up to 4 MiB (`observatory-ollama/src/chat.rs:22`) and imported chat files up to
32 MiB, so the worst case is minutes to hours of a frozen window. Degenerate repetition is a
known failure mode of small local models, and a prompt-injected file can ask for it.

### A2. Malicious attachments

| Concern | Evidence | Verdict |
|---|---|---|
| Size | 20 MiB in the page (`attachfmt.js:7`, `attachments.js:350`) and in Rust before decoding base64 (`uploads/service.rs:193`), and for folder files by metadata (`dev/service.rs:187`) | Sound |
| Type | Decided from bytes, never the name (`uploads.rs:104-120`) | Sound |
| **Huge images / decompression bombs** | Rust refuses > 40 MP **only when the header can be read**: `size.is_some_and(...)` (`uploads/service.rs:129-135`). The JPEG walker returns `None` on any byte that is not `0xFF` at a marker position (`uploads.rs:139-152`), e.g. one extraneous byte before SOF, which libjpeg and Chromium tolerate. A PNG whose IHDR is not at offset 12 also yields `None`. Such files are accepted with no limit. Paths affected: `dev_attach` (no page re-encode), imported uploads, and `upload_add` from any caller. The page's own drag/drop path decodes the dropped image with `createImageBitmap(file)` **before** any check (`attachments.js:64`), then shrinks to 1,600 px; stored images are decoded again for thumbnails (`attachments.js:29`) | **Defect (G2)** |
| PDFs | pdf.js in a dedicated Worker with no bridge, no eval, no fonts, no wasm, no XFA (`pdftext.js:65-83`); 500 pages, 200,000 chars, 60 s timeout, abort; worker and port terminated in `finally` (`pdftext.js:104-115`). Worker has no CSP (03 F5). Memory inside the worker is not capped (only the timeout ends a Flate bomb) | Sound apart from 03 F5; memory cap is P3-low |
| Text encodings | UTF-8 (BOM dropped) or UTF-16 with BOM only; NUL refused; everything else "unsupported" (`uploads.rs:161-190`) | Sound (fails closed) |
| File names / path traversal / reserved names | Names are never paths: files are stored as `<24-hex id>.<ext>` and ids are checked first (`uploads.rs:10-11`, `is_upload_id` `:216`). `clean_file_name` keeps the last path part, strips C0 controls and DEL, caps 120 chars (`uploads/service.rs:66-90`). Reserved names matter only for skills (refused, `security_tests.rs::huge_pictures_and_reserved_names_are_refused`) and exports (core-made `slug-stamp.ext`, `extras.rs`, test `export_names_are_safe_and_dated`) | Sound. **Gap (G11):** bidi overrides (U+202A–202E, U+2066–2069) and zero-width characters survive |
| Name in the prompt | `quote_name` turns `"` into `'` (`uploads/service.rs:257-259`). File *text* can contain `</attached_file>` and pretend to be the user: prompt injection, expected, see A3 | Accepted risk |
| Upload ids | 24 hex chars, checked before any path (`uploads.rs:216`); unknown ids refused (`resolve_new`, `uploads/service.rs:231`) | Sound |

### A3. Prompt injection

**Every tool call is checked in Rust at execution time, whatever the model asks.** The loop in
`chat/service/turn.rs:288-400`:

1. `load_skill` runs only if offered this request, and returns only an enabled skill's text, never
   a file (`:290-296`; test `load_skill_can_never_read_a_path_or_another_file`).
2. Chat mode never runs a file tool: `if !run.setup.developer { continue; }` (`:320-322`).
3. A tool name must be one of the four and offered in this request, and the per-reply limit must
   not be reached (`:323-339`); unknown names count against the limit
   (`unknown_tool_calls_are_bounded_by_the_lookup_limit`).
4. "Ask before each lookup" waits on a Rust channel; the page can only answer the id that is
   waiting (`:340-355`, `chat/service/ask.rs`).
5. The path is resolved against the allowed folders on **every** call
   (`run_tool_cancellable(&run.setup.folders, …)` `:366`, `resolve_allowed` in `dev/tools.rs:282,388`).
6. Every request body is checked before it leaves (`assert_request_allowed`,
   `chat/service/request.rs:67-68`).

| Source of injected text | Can it steer beyond policy? | Evidence |
|---|---|---|
| Files read by lookups, attachments | No authority change. Can steer *which* allowed lookups run (bounded by limit and Ask), and can plant an exfiltration link (03 F15) | above |
| Skills (SKILL.md, CORE.md) | Text only. Header accepts only `name`/`description`, unknown header lines refused (`skills/store.rs:181-194`; test `parse_skill_file_handles_windows_line_endings_and_refuses_unknown_header_lines`); `a_skill_that_claims_to_grant_tools_changes_nothing`; `skills_never_add_tool_permissions_chat_mode_never_runs_a_file_tool`. Settings change only through IPC from the page | **Cannot change permissions or settings** |
| Imported chats | Roles other than user/assistant, and any `tool_calls`, are dropped by the request builder (`observatory-ollama/src/chat.rs:51,93-104`; test `chat_request_keeps_only_real_turns`). Import never imports `mode`, re-checks folders (`security_tests.rs::import_cannot_allow_a_whole_drive_or_turn_developer_mode_on`). Imported custom instructions are shown in the dry run (`import_report_names_every_folder_and_shows_the_start_of_the_prompt`) | No authority change |
| Revocation mid-reply | Setup is a snapshot (03 F9) | Known |

Verdict: **sound**. Residuals are 03 F4 (page can raise authority unconfirmed), F6 (TOCTOU), F9,
F15. No new item.

### A4. Local API exposure and outbound connections

| Question | Evidence | Verdict |
|---|---|---|
| TCP listeners | Only `diag/fake_ollama.rs:27` and `diag/selftest_preview.rs:44`, both `127.0.0.1:0`. Reached only from `ChatSelfTest::start`, which runs only when `OBSERVATORY_SELFTEST_OUT` is set **and** `OBSERVATORY_SELFTEST_CHAT=1` (`main.rs:51-65`). The plain self-test opens none | **No port in normal runs.** Gate is runtime-only; code ships in release (G8) |
| Custom URI schemes | Only `preview` is registered (`main.rs:141`, `preview/bridge.rs:40-71`): GET, frame-only (`sec-fetch-dest`), 32-hex ids, 30 min TTL, own CSP (tests in `preview/service_tests.rs`). Tauri's built-ins: app assets (`http://tauri.localhost`) and IPC (`http://ipc.localhost`); the asset protocol is off (`tauri` features `[]`, `app/src-tauri/Cargo.toml`) | Sound |
| IPC origin and capability scope | `capabilities/default.json`: `"windows": ["main"]`, no `webviews`, no `remote` block, only `core:event:default` plus the 51 app commands. A script-capable frame on `preview.localhost` cannot invoke (chat self-test: "the preview frame could call the core", `selftest_preview.rs:146`) | Sound; the proof runs only in the chat self-test, not in `cargo test` |
| Devtools / remote debugging | No `devtools` feature, no `additionalBrowserArgs` | Sound (debug builds have devtools, as Tauri does by default) |
| Outbound from Rust | Ollama client accepts only loopback (`only_loopback_addresses_are_accepted`), redirects refused (`redirects_are_refused`); no HTTP client crate in the tree (`Cargo.toml` of all four crates). Processes: `explorer.exe` from `%SystemRoot%` (`external.rs:133-142`), `nvidia-smi` by name (03 F14) | Sound |
| **UNC paths** | `check_folder` accepts any absolute path (`data/usage.rs:249-263`), including `\\host\share`; `measure` then walks it (`usage.rs:44-69`). The LOCAL import path is likewise owner-typed. Windows authenticates to the SMB host (NTLM) on first access. The page is the only source, so this needs the owner's typing or a compromised page (03 F4) | **Gap (G4)** |
| Outbound from the page | CSP `connect-src ipc: http://ipc.localhost`, no remote origins (`tauri.conf.json`); grep of `app/ui` finds no remote URL except XML namespaces. pdf.js worker has no CSP (03 F5). WebView2's own traffic not measured (03 F14) | Known |
| Telemetry | None. No analytics, crash reporter or update check | Sound |

### A5. Credentials

- **Nothing stores secrets.** No `keyring`, `wincred`, `CredRead`/`CredWrite`, DPAPI or
  `CryptProtectData` anywhere (grep of all `.rs` and `Cargo.lock`). `settings.json` has no secret
  keys (02 "Credentials"). Ollama needs none.
- `windows-sys 0.61.2` is already a direct dependency of `observatory-core`
  (`crates/observatory-core/Cargo.toml`) with only JobObjects/Threading/Security features.
- Ids come from `RandomState` SipHash (`observatory-chats/src/ids.rs:10-21`): unpredictable
  enough for file ids, **not** a documented CSPRNG. `getrandom` 0.3/0.4 is already in the
  lockfile transitively.

**Recommended design for future provider tokens (G14):**

1. **Store:** Windows Credential Manager, generic credentials, `CRED_PERSIST_LOCAL_MACHINE`,
   target name `Observatory/<provider-id>/<account>`, via `windows-sys`
   (`Win32_Security_Credentials`: `CredWriteW`, `CredReadW`, `CredDeleteW`) behind a small
   `SecretStore` trait so tests use an in-memory fake. `keyring` 3.x (MIT OR Apache-2.0) is
   the alternative if cross-platform is ever wanted; it adds a dependency for no gain on
   Windows-only. Blob limit is 2,560 bytes (`CRED_MAX_CREDENTIAL_BLOB_SIZE`), enough for tokens.
2. **settings.json keeps only a reference** (`"credential": "Observatory/openai/default"`) and a
   "set / not set" flag, never the value.
3. **IPC is write-only:** `secret_set(provider, value)` and `secret_delete(provider)`; there is
   no `secret_get`. Rust reads the secret only when building the request.
4. **Redaction:** request records, "What was sent", logs, exports and backups never contain it;
   headers are recorded as `Authorization: <set>`. A test greps every output path for a canary
   token.
5. **Backups** (Stage 3.2) list which providers had a credential, not the value; restore asks
   the owner to re-enter.
6. Use `getrandom` for any nonce or token the app itself generates.

**Acceptance:** a unit test with a fake store proves the value never appears in settings,
records, logs, exports or the IPC response of `settings_get`; an `#[ignore]` test round-trips a
real Credential Manager entry under a test target name and deletes it.

### A6. Duplication and parallel systems

**Settings stores.** One Rust `SettingsStore`, shared as one `Arc` (`main.rs:178`); one page
store (`settings/store.js`). Parallel *copies*: `localStorage` caches of theme and interface
(`settings/store.js:73-79`, `settings/interface.js:47-53`), applied before the core answers. That
is a deliberate cache. **But two settings exist only in `localStorage`:** the chosen Ollama
models folder (`settings/usage.js:22-27`) and the LOCAL import path (`settings/data.js:27-32`).
They are not in `settings.json`, not covered by the planned backup (D9), not reset by any
Reset, and live in the WebView2 profile outside the data folder. UI-only preferences in
`localStorage` too: settings tab, chat-list collapsed, side-chat "see main chat", Monitor window
and Fit (`pages/settings.js:49`, `chat/list.js:218`, `chat/side.js:22`, `pages/monitor.js:38-47`).

**"Is Developer mode on" sources.**

| Where | Rule | Evidence |
|---|---|---|
| Rust (authoritative) | `mode == "developer"` and ≥ 1 *usable* folder and the model has tools | `settings/service.rs:122-124` |
| Composer bar `devState` | stored mode and *stored* folders (03 F7) | `chat/toolfmt.js:209-221` |
| **Empty-state screen** | stored mode only; stored folders for the text; ignores refused folders and tool support | `chat/emptystate.js:65-79` |
| "What was sent" | the record's `mode`, written by Rust | `chat/sentfmt.js:72` (correct) |

**Path resolution (the owner wants it centralised).** The data dir is resolved once
(`main.rs:146-149`), but every sub-path is rebuilt where it is used:

| Path | Computed at |
|---|---|
| data dir | `main.rs:148` (`app_data_dir`, i.e. `%APPDATA%\com.zead.observatory`, **Roaming**) ; self-test `diag/selftest.rs:118-119` |
| `chats/` | `observatory-chats/src/store.rs:28`; again `data/usage.rs:319,331`; `diag/selftest.rs:186-188` |
| `uploads/` | `observatory-chats/src/uploads.rs:367`; again `data/usage.rs:320`; data dir derived **backwards** from `store.dir().parent()` in `chat/service/mod.rs:169` |
| `skills/` | `chat/bridge.rs:38` **and** `chat/service/mod.rs:175` |
| `skills-audit*.jsonl` | `skills/session.rs:196-197` |
| `settings.json` | `observatory-chats/src/settings.rs:388`; again `data/usage.rs:315` |
| `logs/` | `applog.rs:90`; self-test scratch `main.rs:77-78`; `diag/selftest.rs:248` |
| `exports/` | derived backwards from the chat store dir, `chat/service/extras.rs:62-68` |
| WebView2 profile | Tauri default (not set; `%LOCALAPPDATA%\com.zead.observatory\EBWebView`), self-test override `main.rs:69-73` |
| LOCAL default | hard-coded workstation-specific import folder, `data/import.rs:43` |
| Ollama models default | `home/.ollama/models`, `data/usage.rs:287` (deliberately ignores `OLLAMA_MODELS`, `usage.rs:12`) |

Store instances are also duplicated (3 `ChatStore`, 2 `UploadStore`; report 02 D11).

**Limits duplicated JS/Rust (G13):** `attachfmt.js:7-12` (20 MiB, 8 files, 500 pages, 200,000
chars, 60 s) mirror `observatory-chats/src/uploads.rs:29-37`; only the preview allow-list has a
shared fixture (`preview.test.js` / `check_tests.rs::the_lists_match_the_pages_allowlist`).

### A7. Streaming cancellation and orphans

| Thread / task / process | Spawned at | Owner and stop | Gap |
|---|---|---|---|
| Telemetry sampler | `observatory-core/src/telemetry.rs:230` | `TelemetryBridge` state; `Drop` disconnects and joins (`:285-292`) | Runs while hidden (04) |
| GPU reader + `nvidia-smi -lms 1000` | `gpu.rs:167,193` | `GpuMonitor::drop` kills the child and joins (`gpu.rs:216-229`); every child is in a kill-on-close job object (`child.rs:1-40`) | Microsecond window before job assignment (`child.rs:12-13`); bare-name lookup (03 F14) |
| Chat turn | `chat/service/turn.rs:127` (detached) | `running` map + `CancelToken`; Stop and delete cancel it | **Nobody cancels at exit** (01 F4); the thread is not joined |
| Side-chat turn | `side_chat/service.rs:325` (detached) | one at a time, `side_chat_stop` | same |
| Ask-before-lookup wait | `chat/service/ask.rs` | cancel token, 5-minute timeout, dropped channel = deny | Sound |
| Every command body | `bridge_util.rs:17` (`spawn_blocking`) | none: runs to completion | `import_run` (37 s at 20,000 chats, 04), `usage_get` walk of any folder (G4), `chats_list`/search (04 F1) cannot be cancelled or superseded |
| File lookups | `dev/tools.rs:635` `run_tool_cancellable` | turn's cancel token | Sound |
| `explorer.exe` (links, Open folder) | `external.rs:138` | intentionally unsupervised (the browser must outlive the app) | Sound |
| Self-test timeout, report and canary threads | `main.rs:226`, `telemetry/bridge.rs:361`, `selftest_preview.rs:51` | process exit | Self-test only |
| pdf.js Worker | `pdftext.js:52` | `finally` terminates worker and port | Sound |
| Page timers | `askcard.js:46` (cleared), `loadedcard.js:137` (cleared), `monitor.js:229` (page lifetime) | — | Sound |

### A8. Missing, corrupted or incompatible data at start-up

Start-up order (`main.rs:146-206`): `app_data_dir` → `Logger::open` (creates `logs/`) → panic hook →
telemetry → `SettingsStore::open` → `ChatState::open` (`ChatStore::open` creates `chats/`, cleans
unsent uploads, seeds skills) → side chat (`ChatStore::open` again) → import service
(`ChatStore::open` a third time). Any `?` error panics in Tauri's event loop as "Failed to setup
app" (`tauri-2.13.0/src/app.rs:1533`); the window is created hidden (`tauri.conf.json`
`visible:false`) and shown only at the end of setup (`main.rs:217-221`). The `Err` branch at
`main.rs:254-257` only catches `build()` errors, not setup errors.

Measured with the scratch probe (temp folders) and read from code:

| Fault | What happens | Evidence |
|---|---|---|
| `settings.json` not JSON, empty, or with a UTF-8 BOM | Reads as defaults; next save moves it to `settings.damaged.json` (overwriting an earlier one, 02 D5) and writes defaults. **A BOM file is treated as damaged**: Windows PowerShell 5.1 `Set-Content -Encoding utf8` and older Notepad write a BOM | probe: `garbage`/`empty`/`bom` → `damaged_copy=true`; `settings.rs:397-415,427-431` |
| `settings.json` valid JSON of the wrong shape (`[1,2]`, `null`, `"x"`, `{"perModel":[],"allowedFolders":7}`) | Reads as defaults; next save **overwrites it with no set-aside copy** | probe: `damaged_copy=false`; `Settings::clean` (`settings.rs:148`) |
| `settings.json` is a folder / unreadable | App starts; `get` and `update` fail with "Access is denied", so every turn and Settings save fails | probe; `settings.rs:397-402` |
| `chats` is a file | `ChatStore::open` fails ("Cannot create a file when that file already exists") → setup panic → logged by the hook → app exits, window never shown | probe; `store.rs:27-29` |
| `logs` is a file, or the data dir cannot be written | `Logger::open` fails **before** the panic hook is installed (`main.rs:151-153`) → silent exit, nothing logged anywhere | `applog.rs:89-91` |
| `uploads` is a file | Starts; unsent clean-up error ignored (`chat/bridge.rs:36`); attaching fails with "create the uploads folder: Cannot create a file when that file already exists" | probe |
| `skills` is a file | Starts; seeding failure logged (`chat/bridge.rs:38-42`); Skills tab shows the store error | code |
| A chat file that is a folder, or zero bytes | Listed silently without it; opening it says "Access is denied" or "damaged" | probe: `list=Ok(1)` |
| Data dir read-only (ACL) | **Inconclusive.** My deny-write ACE on a temp folder also blocked reads (Windows `W` includes `SYNCHRONIZE` and the narrower ACE still blocked reads), so I could not isolate pure read-only. Observed: `ChatStore::open` reports "already exists" (misleading), logger creation fails → silent exit as above | probe |

---

## Recommendations with acceptance criteria

**R-G1 (P3, do in Stage 2 alongside 2.8). Linear-time Markdown.**
- Pre-compute matching brackets once per inline run (a stack pass over the string) instead of
  `findBracketEnd` from every `[`; give `findClosing` a "no closer after position k" memo so each
  delimiter type scans at most once; rewrite `FENCE` as `^ {0,3}(`{3,}|~{3,})\s*([^`\s]*)` plus a
  separate `includes('`')` test, and `TABLE_SEP` without adjacent overlapping `\s*` (trim first).
- Cap parse work: blocks past 200 KB of a single message render as plain text with a "shown as
  plain text (very long)" note; the live renderer re-parses only from the start of the last
  block that changed, not the whole reply.
- **Acceptance:** a Node test parses each adversarial input in the table above at 1 MB in
  < 200 ms (fails today); a test that `LiveMarkdown.update` called 1,000 times on a growing
  200 KB reply stays under 2 s total; existing `chat.test.js` cases unchanged.

**R-G2 (P3). Image checks fail closed.**
- `read_attachment`: refuse PNG/JPEG whose size cannot be read ("This picture's header can't be
  read"), and make the JPEG walker skip `0xFF` fill and extraneous bytes as libjpeg does.
- Page: read the dimensions from the header bytes (same rule as Rust, shared fixture) before
  `createImageBitmap`, and refuse > 40 MP before decoding.
- **Acceptance:** `security_tests.rs` gains cases: JPEG with an extraneous byte before a
  65,535 × 65,535 SOF, PNG with IHDR moved, truncated header → all refused; a Node test feeds the
  same fixtures to the page check.

**R-G3 (P1, with Stage 2.5). Never silently discard settings.**
- Strip a leading UTF-8 BOM before parsing `settings.json` and chat files (LOCAL compatibility
  is unaffected: Observatory never writes one).
- If the file parses but is not an object, or any known key had to be replaced, set the
  original aside as `settings.damaged-<timestamp>.json` (also fixes the overwrite in 02 D5) and
  show a one-line notice in Settings.
- **Acceptance:** settings tests: BOM file keeps its values; `[1,2]`, `null`, wrong-type file
  produces a set-aside copy that is byte-identical to the original; two successive damages
  leave two copies.

**R-G4 (P0-low). No network paths from typed folders.**
- `check_folder` (usage) and the import source refuse UNC and `\\?\UNC\` paths and mapped
  network drives (`GetDriveTypeW == DRIVE_REMOTE`), reusing the rule `dev/policy.rs` already
  applies to allowed folders; `measure` gets an entry cap (e.g. 200,000) and a deadline, and
  reports "stopped counting at …".
- **Acceptance:** usage and import tests: `\\localhost\c$`, `\\?\UNC\x\y` refused with a plain
  message; a synthetic tree past the cap returns a partial result flagged as partial.

**R-G5 (P0-low). One link check for every link.**
- Apply `linkCheck` to bare and `<…>` links too, comparing the *displayed* text's host
  (Unicode) with the real host (punycode): when they differ, show the host label and ask.
  Flatten links nested inside link words.
- **Acceptance:** `security.test.js`: `https://pаypal.com` (Cyrillic а) bare and in `<…>` is
  marked deceptive; `[https://a](https://b)` yields one link node.

**R-G6 (P2, with Stage 2.6 / 01 R5).**
- Logger failure is not fatal: fall back to `%TEMP%\Observatory\logs`, then to no file; install
  the panic hook first, writing to the fallback.
- Setup errors show a native message box naming the path and the OS error in plain words
  ("The folder … is a file", "Observatory can't write to …"), then exit.
- Map `AlreadyExists` from `create_dir_all` on an existing non-folder to "… exists but is a
  file".
- **Acceptance:** an integration test (temp data dir via the self-test data-dir hook) for each
  row of the fault table asserts: the app either starts with a visible notice or exits with a
  log line in the fallback location and a message; never a silent exit.

**R-G7 (P2, before Stage 3.1/3.2). One `AppPaths`.**
- A single `AppPaths { data, chats, uploads, skills, skills_audit, settings, logs, exports,
  webview, trash, backups }` built once in `main.rs` and passed to every service; stores take
  their folder, not the data dir; nothing derives a path from another store's folder.
- Move the models folder and LOCAL path from `localStorage` into `settings.json` (new keys,
  default + reset, principle 10). Decide Roaming vs Local deliberately (recommend keeping
  Roaming for continuity, documented, since the installer and import already rely on it).
- **Acceptance:** `grep` test: no `join("chats"|"uploads"|"skills"|"logs"|"exports")` outside
  `paths.rs`; a test builds `AppPaths` on a temp dir and every service writes only under it;
  Settings › Usage shows the same paths.

**R-G8 (P2). Self-test code out of the shipped surface, or explicitly accepted.**
- Either a `selftest` Cargo feature (on for the self-test build) compiling out `fake_ollama`,
  the canary and the env-var gate, or a documented decision to keep it (it binds loopback only
  and needs the owner's environment). Recommend the feature, once CI builds both variants.
- **Acceptance:** `cargo build --release` without the feature contains no `TcpListener`
  symbol use (checked by a grep test over `diag/` cfg attributes); both self-tests still pass.

**R-G9 (P3). Every long task has an owner and a stop.**
- On `RunEvent::ExitRequested`, cancel all running chat and side-chat tokens, wait up to 2 s for
  the partial reply save (01 R4).
- `import_run` and `usage_get` take a cancel token stored in their service; a new call cancels
  the previous search/list (04 recommendation).
- **Acceptance:** fake-Ollama test: exit during a stream saves a "stopped" reply; a test starts
  an import on 5,000 synthetic chats, cancels, and asserts the store is consistent.

**R-G10 (P4).** One exported `developerActive(settings, details)` in JS fed by a Rust-computed
`settings.developerActive` (03 R9); `emptystate.js` and `devState` both use it.
**Acceptance:** Node test: all folders refused → empty state says Chat.

**R-G11 (P4).** `clean_file_name` also removes U+200B–200F, U+202A–202E, U+2066–2069, U+FEFF.
**Acceptance:** uploads test with `invoice\u{202E}fdp.exe`.

**R-G12 (P5, Stage 4.6).** An IPC contract test: a Rust test builds the app with
`tauri::test::mock_builder()` (Tauri's `test` feature, dev-dependency only) and invokes each of the 51 commands with the argument names
`app/ui/js/**/api.js` uses (parsed from the JS), asserting "not an argument error". Plus the
command-list drift test already planned.
**Acceptance:** renaming any command argument on either side fails `cargo test`.

**R-G13 (P5).** A `limits.json` fixture generated from Rust constants and compared by a Node
test, like the preview allow-list.
**Acceptance:** changing `MAX_UPLOAD_BYTES` without the JS fails a test.

**R-G14 (P5).** The credential design above, implemented only when the first token-bearing
provider is approved.

## What I did not verify

- Behaviour inside the real WebView2 (Chromium's own limits for huge images, actual freeze
  duration in the window). Measurements are Node/V8, which is the same engine family.
- A true read-only data folder (see A8).
- Tauri's origin classification for `preview.localhost` beyond what the chat self-test probe
  already proves; I did not run either self-test (no window allowed; the plain and chat
  self-tests are headless but were outside this read-only brief).
- WebView2 background traffic.
