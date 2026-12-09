# Discovery review 03: providers, models, context, tools, agents and security

*2026-12-09 · discovery only (nothing in the repo was changed except this file) · branch
`phase0-tauri-spike` at `e840e44` · reviewer 3 of 6*

Scope: the Ollama provider, model capabilities, context handling, the tool loop and its
permissions, the planned agent/harness boundary, and the security boundary between the webview,
model-generated content and the Rust core.

How this was checked: I read the code listed under each heading and the five design documents
named in the brief, grepped the whole tree for network, process, HTML-sink and permission code,
and ran both test suites (results in §1.7). I did not contact the real Ollama, open a window,
read the owner's data or log, or run the app.

---

## 1. Current state (with evidence)

### 1.1 Provider: `crates/observatory-ollama`

| Area | State | Evidence |
|---|---|---|
| Loopback only | **Verified.** `OllamaClient::new` refuses any address that is not `is_loopback()` (127.0.0.0/8, ::1). The only production construction is `default_local()` (127.0.0.1:11434). The other is the self-test's in-process fake on `127.0.0.1:0`. No setting, env var or command changes the address. Plain HTTP/1.1 over `std::net`: no TLS, no proxy support, no DNS, and redirects are refused. `reqwest`/`hyper` are in `Cargo.lock` but not in the build graph (`cargo tree -i reqwest` finds nothing). | `client.rs:22-33`, `main.rs:174-177`, `http.rs:236-242` |
| Discovery | `/api/version`, `/api/tags` (cloud models are filtered out by tag suffix or `remote_host`/`remote_model`), `/api/show` (capabilities, context, shape; cloud models refused), `/api/ps`. | `models.rs:10-21, 172, 190-233` |
| Unload | `/api/generate` with `keep_alive: 0`. The name is checked against the name rule only. | `models.rs:253-260`, `settings/service.rs:490` |
| Pull, push, create, delete | **None.** No `/api/pull`, `/api/push`, `/api/create`, `/api/delete` or `/api/copy` anywhere in Rust or JS. Nothing downloads a model. The no-models banner only offers to copy `ollama pull llama3.2` for the owner to run in a terminal. | grep; `ui/js/chat/models.js:117-151` |
| No silent cloud | Every turn runs `resolve_model` → `model_details`, which refuses cloud models, so a cloud name typed or imported into `settings.model` cannot be used. The side chat and `settings_save` do the same. | `chat/service/mod.rs:342-350`, `side_chat/service.rs:231-236`, `settings/service.rs:359-363` |
| Streaming chat | `/api/chat` with `stream: true`. It has a 120 s first-byte timeout, a 60 s stall timeout, a 16 MiB line cap, a 4 MiB reply cap, stops at `done: true`, checks cancel every 100 ms, and uses a 3 s connect timeout. One-shot calls have a real 15 s overall deadline. | `chat.rs:245-252`, `http.rs:20-23, 63-66` |
| Retry | Up to **10 attempts** on HTTP 429/500/503 before the stream starts. The delay starts at 2 s and grows ×1.5 to a 15 s cap, about 100 s in all. **Nothing is emitted while it retries**, and the retries are not in the request record (finding F2). | `chat.rs:206-223, 360-385` |
| Provider abstraction | **None.** There is no `ChatProvider` trait, although the providers addendum §4 asked for one. `ChatService`, `SideChatService` and `SettingsService` hold a concrete `OllamaClient`. Request bodies are Ollama-native JSON (`build_chat_request` returns a `serde_json::Value`). The permission check, the request record and "Copy request (JSON)" all parse that Ollama JSON. D2 (`source: direct:ollama` on each thread or turn) and the approval event types are not implemented (finding F3). | grep `trait ` (only `telemetry::Collector`); `chat/tool_permissions.rs`, `chat/request_body.rs` |

**Ollama off or no models (UI states).** These are handled well. `chat_models` never rejects;
it returns `reachable: false`. The picker shows "Checking Ollama…", then "Ollama is not running"
or "No models installed", and is disabled. A banner says "Can't reach Ollama. Start Ollama, then
try again." with Ollama's error and a Try again button, or for no models shows the
`ollama pull` command with Copy. The composer placeholder becomes "Start Ollama to chat". The
starter chips are disabled with a reason. Models are re-checked when the Chat tab returns.
If the only installed models are cloud ones, the page shows "No models installed", which is
honest because they are filtered out. Evidence: `chat/models.js:20-50, 116-178`,
`chat/emptystate.js:9-43`, `chat/composer.js:20,48`, `pages/chat.js:374-376`. One gap:
`stream.js:101-104` can show a "retryable" notice ("Ollama is busy. Trying again…"), but the
core never sends one (F2).

### 1.2 Context

| Area | State | Evidence |
|---|---|---|
| Context meter | Backward-looking. It shows the last stored reply's real `promptTokens + outputTokens` against its `contextLimit` (else the model's configured `num_ctx`). It turns amber at 60 % and red at 85 %, and from 75 % a banner offers a new chat. A details dialog shows growth per reply. | `ui/js/chat/meter.js`, `chat/context.js` |
| Limit used | `contextLimit` = the `num_ctx` sent (card defaults, then the owner's option), else `/api/show`'s `parameters.num_ctx`, else **unknown**. When nothing sets `num_ctx`, Ollama picks its own default, which the app neither knows nor shows. | `settings/service.rs:115-119` |
| Pre-send estimate | **None** for the main chat. The skills budget uses characters (35 % of the context), and the side chat trims the main chat's copy to about half the context with `CHARS_PER_TOKEN`. | `side_chat/service.rs:165-175`, `skills/session.rs` |
| Trimming or compaction | **None** in the main chat. The full history goes every turn. The request does not set Ollama's `truncate` (I did not check whether the installed Ollama version supports it). I believe Ollama keeps the system prompt and newest message and drops the oldest messages when a prompt exceeds `num_ctx`, without saying so, but this was not tested against the installed version. Only an outright refusal is turned into LOCAL's "too long for the model's memory" text (finding F1). | `chat.rs:110`; `turn.rs:failure_text` |
| Capabilities | Read from `/api/show` `capabilities` (`vision`, `tools`, `thinking`), never guessed from the name. `think` is only sent to thinking models. Tools are only offered to `tools` models. Images become a text note for non-vision models. | `models.rs:206-231`, `settings/service.rs:124` |
| Images | Re-encoded in the page (PNG or JPEG, at most 1600 px). Pictures claiming over 40 MP are refused. Sent as base64 only to vision models. Shown from bytes on a `<canvas>`, so no URL is ever loaded. **Image tokens are not counted in any budget** (the budgets count characters). | contract §2d-2 |
| PDFs | Text only. pdf.js 6.5.438 runs in a page-created module Worker with eval, fonts, wasm and XFA off. Rust re-checks the `%PDF-` magic. Limits are 500 pages, 200,000 characters and 60 s. The worker runs **without a CSP** (finding F5). | `ui/js/chat/pdftext.js` |

### 1.3 Tools, skills and the tool loop

Where each permission is enforced:

| Rule | Where it is enforced | Evidence |
|---|---|---|
| Which tools exist per mode (`chat`: none; `developer`: four read-only tools; `load_skill` only when skills are active) | **Rust.** `allowed_tools`, plus `assert_request_allowed` on every request body before it leaves, so that check covers tool definitions, `role: tool` messages and `tool_calls` | `chat/tool_permissions.rs`, `chat/service/request.rs:41-70` |
| Developer mode is effective | **Rust**, decided at turn start from `settings.json`: mode is `developer`, at least one folder passes the rules **today**, and the model has `tools`. The UI's own `devState` is only a display copy (finding F7). | `settings/service.rs:105-135` |
| A file tool only runs in Developer mode | **Rust.** `if !run.setup.developer { continue; }` | `turn.rs:321` |
| Only tools offered in this request run | **Rust** (`offered.contains(name)`) | `turn.rs:296-330` |
| Lookup limit, the cap on calls per response and per reply, name and argument size | **Rust**, applied before anything is recorded or run | `turn.rs:225-232, 328, 586-612` |
| Folder policy (drives, home, system and secret folders, links, 8.3 names, streams, devices, hidden, cloud placeholders, hard links) | **Rust** (`dev/policy.rs`, `dev/tools.rs`). Stored folders are re-checked at every turn and on every settings read | `policy.rs:340-613` |
| Ask before each lookup | **Rust** waits on a channel. The page only answers via `chat_lookup_answer` (the id must match the waiting lookup). Stop, a 5-minute timeout or a dropped channel counts as deny | `chat/service/ask.rs` |
| Skills cannot add tools | **Rust.** A skill is text in the system prompt. `load_skill` returns only an enabled skill's text | `skills/session.rs`, `tool_permissions.rs:6-8` |
| Side chat has no tools | **Rust.** It builds its request with no tools, but it does **not** run `assert_request_allowed` (finding F13) | `side_chat/service.rs` |

**Nothing relies on the prompt for enforcement.** The Developer-mode system lines say "you
cannot write…", but that is information for the model, not a control. **Nothing relies on the
UI for enforcement either.** The UI is, however, the only *source* of permission changes, and
it changes them with one unconfirmed IPC call each (finding F4).

### 1.4 IPC surface (51 commands, `build.rs` = `capabilities/default.json` = `generate_handler!`)

All three lists match. The capability applies to window `main` only. It grants only
`core:event:default` plus the app's own commands: no shell, fs, http, dialog or opener plugin.
The Rust side has no event listeners, so `core:event:default` only lets the page listen.

| Group | Commands | Input validation (checked) | Notes |
|---|---|---|---|
| Telemetry and diagnostics | `telemetry_snapshot`, `telemetry_history` (window clamped 10 s to 15 min), `selftest_report` (a no-op unless the self-test env var is set), `selftest_mode`, `app_info`, `log_ui_error` (rate-limited, length-capped, control characters stripped) | yes | The self-test commands are no-ops in normal runs, so they are fine to keep |
| Chat | `chat_models`, `chats_list`, `chat_get`, `chat_create`, `chat_rename`, `chat_delete`, `chat_send`, `chat_edit`, `chat_regenerate`, `chat_stop`, `chat_pin`, `chat_export`, `chats_delete_all` (typed confirmation), `chat_request_body`, `chat_lookup_answer` | ids `^[a-f0-9]{24}$` and `{16}`, model-name rule, text lengths, attachment ids; export names are made by the core in `exports/` | minimal |
| Settings and models | `settings_get`, `settings_save` (key allow-list, types, ranges), `settings_save_model` (`OPTION_LIMITS`), `models_details`, `models_loaded`, `models_unload` | yes | `settings_save` can raise permissions (`mode`, `askBeforeLookup`), see F4 |
| Links and folders | `open_external` (strict URL grammar, http/https, explorer.exe from `%SystemRoot%`, no shell, commas escaped), `open_folder` (only the app's own roots) | yes | see F15 for links that carry data out |
| Uploads | `upload_add` (type from bytes, 20 MB, 40 MP), `upload_text`, `upload_image`, `upload_delete` | yes | |
| Side chat and preview | `side_chat_send` (1–60 messages, roles, lengths), `side_chat_stop`, `preview_create` (re-checked by `preview/check.rs`, 512 KB, 30 per minute) | yes | |
| Data | `usage_get` (any folder path the page sends is walked for sizes), `import_default_path`, `import_preview`, `import_run` (reparse points refused, `mode` never imported, folders re-checked) | yes | `usage_get` can walk any local folder, but it returns only sizes and counts: low |
| Skills | `skills_list`, `skills_audit`, `skills_switch`, `skills_save`, `skills_delete` (typed confirmation), `skills_core` | yes (device names refused) | |
| Developer | `dev_folder_add` (`check_folder_to_allow`), `dev_folder_remove`, `dev_browse`, `dev_attach`, `dev_pdf_bytes` | yes, through the same `resolve_allowed` | they work in Chat mode too (F12); TOCTOU (F6) |

**CSP** (`tauri.conf.json`): `default-src 'none'; script-src 'self'; style-src 'self';
img-src 'self' data:; font-src 'self'; connect-src ipc: http://ipc.localhost; worker-src 'self';
frame-src http://preview.localhost; base-uri 'none'; form-action 'none'; frame-ancestors 'none';
object-src 'none'`, plus `freezePrototype: true`. This is strict: there is no `unsafe-inline`
or `unsafe-eval` and no remote origins. `withGlobalTauri: true` is needed without a bundler and
is acceptable while no untrusted script can run in the main frame.

### 1.5 What model-generated content can reach

| Path | State |
|---|---|
| Markdown | Its own parser builds a token tree, and the renderer creates elements from an allow-list (`MD_TAGS`) with `textContent`. **There is no `innerHTML`, `outerHTML`, `insertAdjacentHTML`, `document.write` or `createContextualFragment` anywhere in `app/ui/js`.** The tests `chat.test.js:249`, `polish.test.js:188`, `tools.test.js:168` and `preview.test.js:146,158` grep for these sinks. The only `DOMParser` is the preview sanitiser's detached document. No inline event-handler attributes appear in `index.html` (the CSP would block them anyway). The `.onmessage` and `.onload` property assignments in `api.js:12` and `attachments.js:51-55` are JS handlers on a Channel and a FileReader, which is safe. |
| Links | `<a>` without `href`. The address is kept in `data-href` and opened only on a click through `open_external`. The real host is shown when the words name another host. Markdown images are **never loaded**: they render as `[image: …]` links, so there is no zero-click beacon. |
| HTML preview | Sanitised in the page, re-checked in Rust, served on its own origin (`http://preview.localhost`) with `sandbox; default-src 'none'; script-src 'none'` and frame-only GETs, a 30-minute life, and an `<iframe sandbox="">`. One documented caveat: WebView2 injects `__TAURI__` into every frame, but the self-test proves that a script-capable frame on that origin cannot invoke commands. |
| Tool calls | At most 10 per response, a total per reply, a 64-character name cap and an 8 KiB argument cap. Unknown names count against the limit. Only offered tools run. |
| Tool output → model | Bounded (6,000 characters per read, 40 search hits, 100 find hits, 200 list entries). **Prompt injection from file contents is possible and expected.** Its only way out of the machine is a link the owner clicks (F15). |

### 1.6 Filesystem, network and logs

- **Outbound network.** Rust connects only to loopback Ollama (and the fake in tests or the
  self-test). The webview's CSP allows no remote origin. Processes started: `nvidia-smi`
  (looked up by name), and `explorer.exe` from `%SystemRoot%`. **Not verified:** WebView2's
  own background traffic (SmartScreen, component updates) and the pdf.js worker (which has no
  CSP, F5).
- **Filesystem.** Writes go only under the app data dir (chats, uploads, skills, settings,
  exports, logs). Reads go to the allowed folders (with the policy above), the LOCAL import
  folder (copy-only, reparse points refused), and any folder the page sends to `usage_get`
  (sizes only).
- **Logs.** No message text is logged: `log_turn` writes ids, timings and counts, and the chat
  self-test asserts this. **But** `applog::logged` writes the full error string of every failed
  command, and those strings can hold local paths (`Not found: S:\…`, folder refusal reasons),
  `/name` skill names typed by the owner, and import paths. `log_ui_error` writes the page's
  exception messages verbatim (up to the cap). See F10.

### 1.7 Tests run

- `cargo test --workspace --locked --offline`: every test binary reported `ok`, with 0 failed.
  The ignored tests are the live Ollama check and similar. My output filter kept only the last
  20 lines, so I could not total the count; the binaries shown sum to 285 passed and 3 ignored.
- `node --test "app/ui/tests/*.test.js"`: 134 tests, 134 passed.
- The fake-Ollama tests cover "not reachable is not an error", "other HTTP errors are not
  retried" and "an error line mid-stream fails the turn". No test asserts that a retry is
  *visible* (F2).

---

## 2. Findings

Severity is the impact if it happens. Exploitability says what an attacker (or plain bad luck)
needs. No critical issue was found. The boundary is in good shape for what ships today. Most
findings are about transparency or about readiness for the next phases.

| # | Severity | Finding | Exploitability |
|---|---|---|---|
| F1 | **High** (correctness and principle 9) | **Long chats probably lose history without telling anyone.** The main chat sends the full history with no `truncate` setting, no pre-send estimate and no compaction. As I understand Ollama (not tested against the installed version), it drops the oldest messages to fit `num_ctx` without saying so; the meter would then sit near 100 % (it counts the tokens Ollama actually evaluated) while older messages are gone. When `num_ctx` is unset, the meter's limit is unknown or wrong. | No attacker. It happens to every chat that outgrows the context, which is quick with 4–8 K defaults and attached files. Confidence medium: it needs one read-only check against the installed Ollama version. |
| F2 | Medium | **Silent retries.** Up to 10 attempts (about 100 s) on 429, 500 or 503. Nothing is streamed, none of it is in the request record, and the UI's existing "busy, trying again" notice is never triggered. A 500 is also Ollama's answer to a failed model load (for example out of memory), so the app may ask Ollama to load the same model ten times. This breaks principle 9 ("no silent retries"). | No attacker. It happens when Ollama is busy or a model cannot load. |
| F3 | Medium (design debt) | **No provider boundary.** There is no `ChatProvider` trait. The Ollama wire format runs through the permission check, the request record and the request rebuild. The thread or turn `source` (D2) and the approval event type (D3) from the approved addendum do not exist. A second provider (LM Studio, llama.cpp) or a harness would need edits in about 6 modules. | n/a |
| F4 | Medium (design, latent) | **Authority can be raised from the webview without confirmation.** One `settings_save {mode:"developer"}` plus `dev_folder_add` turns on file reading, and `settings_save {askBeforeLookup:false}` removes the approval prompt. Rust checks the *values* but not that a person chose them. | Needs script running in the main frame. Today there is no HTML sink, the CSP is strict and previews are isolated, so it is **not exploitable now**. It becomes relevant once MCP or web content or harness output is rendered, or a webview bug appears. |
| F5 | Medium | **The pdf.js worker has no CSP** (residual risk from HANDOFF). Tauri adds its CSP only to HTML responses. A worker whose script came from a same-origin URL is governed by its own response's CSP, so it can `fetch()` any address and open WebSockets. It has no Tauri bridge (no invoke key). | Needs code execution inside pdf.js from a hostile PDF (a CVE-2024-4367-class bug; that one is closed by `isEvalSupported:false`, and fonts and wasm are off), and the owner must attach that PDF. Impact: the PDF's text, and possibly the worker's other inputs, sent out over the network. |
| F6 | Low now, **High once a write tool exists** | **TOCTOU between check and read.** `resolve_allowed` walks the path with `symlink_metadata` and returns `abs`. Then `fs::metadata(&abs)` (follows links), `hard_link_count` (`File::open` follows links) and `fs::read(&abs)` re-open the path by name (`tools.rs:389-404`, `491-497`; `service.rs:183-200`). A component swapped for a junction in that window is followed. | Needs a process already running as the owner that writes into an allowed folder at the right moment. Such a process could read the target itself, so today the gain is small. With write or exec tools this becomes a write outside the project. |
| F7 | Low | **Refused folders still appear as chips** (HANDOFF residual). Worse, `devState` decides whether Developer mode is on from the *stored* list (`toolfmt.js:209-221`), while Rust decides from the *usable* list. If every stored folder is refused, the bar says Developer mode with N folders, but the core answers as a normal chat. | No attacker. This is misleading UI. |
| F8 | Low | **File-symlink import tests skip without the privilege** (HANDOFF residual) and only `println!` that they did. A regression in link handling for files could pass CI unnoticed. Junctions are tested. | n/a |
| F9 | Low | **Permission changes do not reach a running reply.** `Setup` is a snapshot at turn start. Switching to Chat mode, removing a folder or turning Ask on mid-reply has no effect until the next reply, which can be up to `maxLookups + 3` rounds later, or 5 minutes for a waiting ask. | Needs the owner to revoke while a reply runs. |
| F10 | Low | **Logs hold paths and some owner-typed names.** The HANDOFF claim "never content" is true for message text, but command error strings with paths, folder names and `/name` names are logged verbatim, and so are UI exception messages. A shared log file would reveal the folder layout and project names. | Needs the owner to share the log. |
| F11 | Low | **The refusal text is misleading.** A known tool that was not offered in this request gets "Lookup limit reached (N per reply)" even when the limit was not reached (`turn.rs:328-339`). | n/a |
| F12 | Low (design) | **Visibility and execution share one list.** `allowedFolders` means both "the model may read" and "the owner may browse and attach". `dev_browse`, `dev_attach` and `dev_pdf_bytes` work in Chat mode. This is fine today (the owner is acting), but the permission profiles below need the two separated. | n/a |
| F13 | Low | **The side chat skips the final request check and keeps no record.** It never builds tools, but there is no `assert_request_allowed` as defence in depth, and no "What was sent" record (it reports only `sawMainChat`). | n/a |
| F14 | Low (needs verification) | **Unverified outbound traffic and process lookup.** WebView2's own outbound traffic (SmartScreen reputation checks, the Edge update service) was not measured. `nvidia-smi` is started by bare name, and Windows looks first in the application's directory, which is user-writable under a per-user NSIS install. Both are outside this review's core scope. | A planted `nvidia-smi.exe` needs write access to the install folder (same user). |
| F15 | Low–Medium | **Prompt-injection link exfiltration.** A file read by a lookup (or an attached file) can tell the model to write a link that carries secrets it has read in the query string. One click by the owner sends them. The deceptive-link check compares only hosts. The full address is in the tooltip only. | Needs a hostile file in an allowed folder or an attachment, plus one click. This is the only exfiltration path found. |

Things that held up and need no action: loopback-only, no pulls, no cloud models, no HTML
sinks, the preview isolation, the `open_external` grammar, the exact match between the command
list and the capability, the per-turn re-check of stored folders, the tool-call caps, the
fail-closed option filter, and the 8.3, stream and device name refusals.

---

## 3. Recommendations

Ordered by when to build them. **Now** means before or during Phase 3. **Phase 4** means with
the permissions work. **Later** means Phase 5 or after. Effort is in focused agent-days, with
tests.

### R1. Make context honest, then compact (fixes F1). **Now → Phase 3**

1. *Measure first (0.25 d, needs the owner's OK).* Send one over-long prompt to a small
   installed model to see whether the installed Ollama drops messages without saying so, and
   whether it accepts `truncate: false`. Record the version.
2. *Show the limit and estimate (1 d).* After `resolve_setup`, when `num_ctx` is unknown,
   read Ollama's effective context from `/api/ps` `context_length` once the model is loaded,
   or show "unknown (Ollama's default)". Before sending, estimate tokens:
   `chars / 3.5` for text plus a fixed cost per image (configurable, default 768), calibrated
   from the last reply's real `prompt_eval_count / chars` ratio for this chat.
3. *Never lose history silently (0.5 d).* Send `truncate: false` if supported. If not, refuse
   in Rust before sending when the estimate exceeds `num_ctx − reserve`, with "This chat no
   longer fits the model's memory: compact it, or start a new chat".
4. *Transparent compaction (2–3 d).* A **Compact** action, offered by the 75 % banner and the
   refusal, never automatic by default (an automatic mode can be a setting with a default and
   a reset, per principle 10):
   - Summarise all messages before a preserved tail (the last 2 user turns, plus the system
     prompt, which is never summarised) with the same model, no tools and a fixed, visible
     summariser prompt. Tool call and result pairs stay together. Images and attachment
     bodies are replaced by their names.
   - Store the result as a new message kind in the chat file: `{ role: "summary", covers:
     [firstId, lastId], content, model, createdAt, request }`. **The original messages stay
     in the file**, marked `summarised: true`. They are never deleted, so the summary can be
     undone.
   - `expandHistory` sends the summary in place of the covered messages. The UI shows a
     divider ("12 earlier messages summarised: view summary · view originals · undo").
   - The request record lists `summarisedIds`, and "What was sent" shows the summary text.
   - Circuit breaker: after 2 failed compactions in a row, stop offering it and say so.

   **Acceptance:** a chat over its limit is never sent truncated. Compacting shows exactly
   what was summarised and can be undone. The stored chat keeps every original message.
   LOCAL ignores the new key.
   **Tests:** a fake Ollama with a context limit, where the estimate refuses before sending;
   a summary round trip through the chat file (byte-exact for untouched messages);
   `expandHistory` with a summary; undo; the circuit breaker; UI tests for the divider and
   dialog texts.

### R2. Show every retry (fixes F2). **Now, 0.5 d**

- Emit `ChatEvent::Error { retryable: true, message: "Ollama is busy (503). Trying again in
  3 s (attempt 2 of 10)…" }` before each wait. The page already renders this.
- Record `retries: [{ status, waitedMs, message }]` on each `Round`.
- Do not retry a 500 whose body names a load failure (`"model requires more system memory"`,
  `"unable to load model"`, `"error loading model"`). Fail at once with that message. Cap
  500-retries at 2.

**Acceptance:** each retry is visible live and in "What was sent", and a load failure fails
within one attempt. **Tests:** extend the fake-Ollama retry tests to assert the events, the
record and the load-failure fast path.

### R3. A minimal provider boundary (fixes F3). **Phase 3, 2–3 d**

Build it when the second provider is actually scheduled, but put the seam in during Phase 3,
because capability records and telemetry touch the same code. Minimal interface (in
`app/src-tauri/src/provider/`, not a new crate):

```rust
pub enum Locality { Local, Cloud }            // never inferred; set by the provider type
pub struct ProviderId(&'static str);          // "ollama", "openai-compat:lmstudio", ...

pub trait ChatProvider: Send + Sync {
    fn id(&self) -> ProviderId;
    fn locality(&self) -> Locality;           // Local only, until the owner opts into cloud
    fn list_models(&self) -> Result<Vec<ModelSummary>, ProviderError>;
    fn model_details(&self, name: &str) -> Result<ModelDetails, ProviderError>; // capabilities
    fn stream_turn(&self, req: &TurnRequest, cancel: &CancelToken,
                   on_event: &mut dyn FnMut(ChatEvent)) -> TurnOutcome;
    fn loaded(&self) -> Option<Result<Vec<LoadedModel>, ProviderError>> { None }
    fn unload(&self, _name: &str) -> Option<Result<(), ProviderError>> { None }
    fn wire_body(&self, req: &TurnRequest) -> serde_json::Value; // for "Copy request (JSON)"
}
```

- `TurnRequest` is provider-neutral (messages, images, the system prompt, the
  `ToolDef { name, description, schema }` list, think, options). `assert_request_allowed`
  moves to check `TurnRequest` (the neutral form), so the permission check does not depend on
  any provider's wire format.
- Thread and turn records gain `source: "direct:ollama" | "direct:openai-compat@127.0.0.1:1234"`
  (D2).
- **The second provider** is an OpenAI-compatible server (LM Studio on `:1234`, llama.cpp
  `llama-server` on `:8080`). It reuses `http.rs` with loopback-only addresses, a per-provider
  port the owner types, SSE parsing and no API key. Capabilities come from `/v1/models` plus
  owner-set switches (vision, tools), because those servers do not report them. Until set,
  they show as "unknown", never assumed.
- **Rules that stay in code:** `Locality::Cloud` providers do not exist until an owner decision
  (keyring credentials, an allow-listed host, a "leaves this PC" badge on every message). A
  failed local provider is an error, never a fallback to another provider. There is no code
  path that pulls or downloads a model, and a test greps for `/api/pull`, `/v1/models/download`
  and similar paths.

**Acceptance:** the Ollama behaviour and stored bytes are unchanged. A fake OpenAI-compatible
server passes the same turn tests. The loopback check covers the new client. **Tests:** run the
existing chat-service tests against both fakes; a locality-badge test; a "no fallback" test
(provider A down means an error, and B is never called).

### R4. Permission profiles enforced in Rust (fixes F4, F9, F12; prepares Phase 4/5). **Phase 4, 4–6 d for the core**

**Model.** Separate *visibility* (what the owner can see or browse), *capability* (what tools
exist for the model) and *decision* (deny, ask or allow per call):

```
Profile { id, label, tools: { <tool-class>: Decision }, scope: ProjectScope, limits: Limits }
Decision = Deny | Ask | Allow            // precedence deny > ask > allow; default Deny
ToolClass = read_files | search_files | load_skill | web_fetch | web_search
          | write_files | exec | mcp:<server>/<tool> | harness:<name>
ProjectScope = { roots: [CanonicalPath], read_only_roots: [...] }  // checked folders
Limits = { calls_per_reply, rounds, bytes_out_per_tool, wall_clock, network_hosts }
```

Built-in profiles, each with a visible default and a reset:

| Profile | read/search files | load_skill | web | write | exec |
|---|---|---|---|---|---|
| Chat only (default) | deny | allow | deny | deny | deny |
| Chat + web | deny | allow | ask | deny | deny |
| Coding | allow (in scope) | allow | deny | ask (later) | deny (later: ask) |
| Coding + web | allow (in scope) | allow | ask | ask (later) | deny (later: ask) |

**Enforcement (all in Rust, fail-closed):**
- One `PermissionEngine::decide(profile, call, context) -> Decision`. Unknown classes and
  unknown tools deny. Rules combine with deny > ask > allow, and an `allow_always` saved during
  a session can never override a deny.
- The *offered* tool list comes from the same engine (denied tools are not offered), and every
  call is decided again at run time, so offering is a hint, not a grant.
- **Approval:** keep today's `ask` channel and generalise it to
  `approval_requested { id, class, tool, summary, resolved_target, args }` and
  `approval_resolved { id, decision: allow_once | allow_for_reply | deny | cancelled }`.
  Show the **resolved** target (the canonical path or exact URL host), not only the model's
  arguments. Stop or a timeout resolves `cancelled` or `deny`.
- **Raising authority needs a person (F4).** Changes that widen authority (switching to a
  profile with more allows, adding a root, turning Ask off, raising limits) go through a Rust
  command that answers with a pending change, and it applies only after a **native**
  confirmation that page script cannot click: a Rust-side `MessageBox` / `rfd`-style dialog,
  or Tauri's dialog plugin used **from Rust**, not exposed to the page. Lowering authority
  applies at once. Imports can only lower.
- **Revocation (F9):** the turn holds an `Arc<PermissionSnapshot>` with a generation number.
  Each tool call checks that the generation has not changed, and if it has, re-decides
  against the new state. A revocation cancels any approval waiting under the old state.
- **Visibility vs execution (F12):** `dev_browse` and `dev_attach` check `scope.roots` (what
  the owner may see). The model's tools check `profile.tools[class]` **and** scope. Developer
  mode as a *view* (devbar, lookups shown) only shows things. Execution comes from the profile.
- **Execution limits:** per reply, calls (today's caps), rounds, total wall clock (new: 10 min
  default), bytes returned per tool. Per tool: timeout, and for exec later a Job Object with
  kill-on-close, a working directory under scope and an environment allow-list.

**Acceptance:** every tool call has exactly one recorded decision, with the rule that made it.
Raising authority from the page alone never takes effect. Revoking mid-reply stops the next
call. **Tests:** a decision-table test (every class × profile × rule source); a fuzzed
unknown-tool deny test; a test that a page-only change raising authority stays pending;
revoke mid-reply (fake Ollama issuing 3 calls, revoke after the first); approval timeout and
cancel; and a test that a profile change never affects other chats' running replies wrongly.

### R5. Subagents never exceed their parent. **Later (Phase 7), design now, 0.5 d of types**

- A subagent receives a `Grant` derived from the parent's: `child = parent ∩ requested`,
  computed per field (each tool decision is the *stricter* of the two, scope roots are a
  subset checked by canonical containment, limits are the minimum, and the budget is drawn
  from the parent's remaining budget, not added to it).
- `Grant` is a Rust value with no public constructor except `Grant::root(profile)` and
  `parent.narrow(req)`. The type system makes widening impossible. `Ask` in the parent stays
  `Ask` in the child, and the approval card names the chain ("subagent 'tests' of this reply
  wants…").
- Cancel propagates down (a token tree), never up. A child's `allow_always` is scoped to the
  child.

**Tests:** property test that `narrow(x) ≤ parent` for every field; a parent's deny wins over
a child's request; budget exhaustion is shared.

### R6. MCP and ACP plug-in points. **Later (Phase 5+), design only**

- **MCP servers** (Observatory as MCP *client*): each server is a provider of tools under the
  class `mcp:<server>/<tool>`. They are started from Rust only (stdio, Job Object, no shell,
  an environment allow-list, working directory set to scope). Their tools are listed in Settings
  with **Deny by default**, so the owner enables tools one by one. Their output is treated as
  untrusted model input and capped (R4 limits). An MCP server may be marked
  "may use network", which only the Coding + web profile can allow. No remote (HTTP/SSE) MCP
  servers until a decision on L4.
- **OpenCode via ACP** (as the addendum says): the harness runs its own tools under its own
  permission configuration. Observatory (a) starts it with client capabilities off, (b)
  presents `session/request_permission` through the **same** approval card and engine (class
  `harness:opencode`, and the profile decides whether its requests may even be asked), (c)
  maps the ACP stop reasons to `turn_finished`, and (d) badges the thread `harness:opencode`
  and "may use network". The owner decides the OpenCode permission configuration before it is
  enabled. Observatory never passes MCP servers to a harness without an explicit per-server
  grant.

### R7. pdf.js worker CSP (fixes F5). **Now, 0.5–1 d**

Give the worker response its own CSP header: `default-src 'none'; connect-src 'self';
script-src 'self'`. The worker needs `connect-src 'self'` to fetch the cmaps. Options, in
order of preference:
1. If Tauri 2.13 lets the app add response headers for its own assets (check
   `WebviewWindowBuilder::on_web_resource_request` on Windows, or the `app.security.headers`
   config), set the header for `/vendor/pdfjs/pdf.worker.min.mjs` only.
2. Otherwise serve `vendor/pdfjs/*` through a small Rust handler on the app origin that adds
   the header. It must be same-origin, because `worker-src 'self'`.

**Acceptance:** a self-test step starts the worker and asks it to `fetch('https://example.invalid/')`
and `fetch('http://127.0.0.1:<canary>/')`, and both must be blocked by CSP. That uses the same
canary pattern as `selftest_preview.rs`. PDF text extraction including CJK cmaps still works.
**Tests:** the self-test probe, plus a unit test of the header for that path only.

### R8. Handle-based reads (fixes F6, required before any write tool). **Phase 4, 1–1.5 d**

Replace "check the path, then open the path" with "open once, check the handle, read the
handle":
- Open with `CreateFileW(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
  GENERIC_READ, share read)` (std's `OpenOptionsExt::custom_flags` and `attributes` do this
  with no new crate).
- On the handle: `GetFileInformationByHandle` for attributes, link count and the reparse bit,
  then `GetFinalPathNameByHandleW` for the canonical path. Check that path against the root
  and run `check_real_parts` on it, then read through the same `File`.
- For a walk, open each directory by handle and enumerate from it
  (`GetFileInformationByHandleEx(FileIdBothDirectoryInfo)`), or at least re-verify each file's
  final path by handle before reading.

**Acceptance:** no `fs::read`, `fs::metadata` or `File::open` by path remains in `dev/` after
the policy check. A grep test enforces this. **Tests:** a race test that swaps a directory for
a junction between resolve and read through a test hook; a hard-link test through the handle.

### R9. One source of truth for "is Developer mode active" (fixes F7). **Now, 0.5 d**

- `settings_get` and every save return `developer: { requested, effective, reason,
  usableFolders, refusedFolders }`, computed by `resolve_setup`'s rule. Model capability is
  added when the page asks with a model name, or through `models_details`.
- `devState` only renders that value. Refused folders show as struck-through chips with a
  warning icon and the reason in a tooltip, and are excluded from the starter questions.

**Acceptance:** with all stored folders refused, the bar says "Developer mode is off: no
usable folders (2 refused)". **Tests:** a Rust settings test, and UI tests in `tools.test.js`
for the chip states.

### R10. Make the symlink tests impossible to skip silently (fixes F8). **Now, 0.25 d**

- When `OBSERVATORY_REQUIRE_LINK_TESTS=1` is set (on CI and in the release checklist), fail
  instead of skipping. Windows Developer Mode allows unprivileged symlinks, and GitHub's
  Windows runners are administrators.
- Also test the decision logic with a synthetic metadata stub (`is_link` driven by an
  attribute value), so the rule is covered even without the privilege.

### R11. Log hygiene (fixes F10). **Now, 0.5 d**

- `logged` writes `command X failed: <kind>` plus a stable error code. The plain-English text
  (with its paths) goes to the page only. Alternatively, keep the text but replace anything
  that looks like a path with `<path>`, and `/name` with `/<skill>`.
- `log_ui_error` keeps only the exception type plus the source file and line (`at chat/stream.js:104`).
- Write a short "what the log contains" note in Settings › Diagnostics.

**Tests:** extend the chat self-test's log check with a failed `dev_browse` on a path that
contains a marker string, and assert the marker is absent.

### R12. Small fixes. **Now, 0.5 d in total**

- F11: a distinct refusal when a tool was not offered ("`read_file` is not available in this
  request").
- F13: run `assert_request_allowed("chat", …, false)` on side-chat requests, and give the side
  chat a compact `request` record in its `done` event.
- F15: when a link's query or fragment is over 64 characters, or the reply used lookups or
  attachments, `open_external` from the page shows the full address in the confirmation dialog
  ("This link will send: …"). Add a test in `security.test.js`.
- F14: start `nvidia-smi` from its absolute path (`%SystemRoot%\System32\nvidia-smi.exe`, or
  the NVSMI folder under Program Files, found once), never by bare name. Measure WebView2's
  outbound traffic once with a packet capture during the self-test, and if there is any, pass
  `--disable-features=msSmartScreenProtection` and the like through
  `additional_browser_args`.

### Build now vs later (summary)

| When | Items | About |
|---|---|---|
| Now (before or with Phase 3) | R1 steps 1–3, R2, R7, R9, R10, R11, R12 | 4–5 d |
| Phase 3 | R1 step 4 (compaction), R3 (provider seam, OpenAI-compatible second provider when scheduled) | 4–6 d |
| Phase 4 | R4 (profiles, engine, approvals, native confirm, revocation), R8 (handle reads) | 5–7.5 d |
| Phase 5 and later | R6 (ACP harness, then MCP), R5 (subagent grants) | sized when scheduled |

---

## 4. Owner decisions

1. **Live context check (R1.1).** May an agent send one long, throwaway prompt to a small
   installed model to measure how Ollama handles overflow? This is the only way to confirm
   F1.
2. **Compaction default.** Should compaction be **manual only** (recommended: offered by the
   banner and by the refusal), or automatic at a threshold with a visible divider?
3. **Retry policy (R2).** Should retries drop to at most 3 (2 for HTTP 500), shown live?
   (Recommended.)
4. **Second provider (R3).** Is an OpenAI-compatible local server (LM Studio or llama.cpp) wanted,
   and which one first? Loopback only, with the port typed by you.
5. **Profiles (R4).** Do you accept the four built-in profiles and their defaults, and
   **Chat only** as the default for new chats?
6. **Native confirmation for raising permissions (R4, F4).** This adds a Rust-side dialog
   dependency (`rfd`, MIT/Apache-2.0, or the official dialog plugin used from Rust only). It
   needs an online `cargo fetch` once.
7. **Web access.** Before "Chat + web" can exist: which search backend (a local SearXNG on
   loopback, or a public API, which is L4 and leaves the machine), and is web fetching limited
   to an allow-list?
8. **Logs (R11).** Should paths be removed from the log, or kept for debugging?
9. **MCP (R6).** Stdio servers only, every tool off by default, and no remote MCP until L4.
   Do you agree?

---

## Test summary

Both suites were run at `e840e44` during this review and passed (see §1.7). I did not run the
release build, the self-tests or the live Ollama check.
