# Phase 2c contract: chat between the webview and Rust

The Rust side (`app/src-tauri`) and the Chat page (`app/ui`) are built separately and meet
only here. Change this file first if either side needs something different.

**Scope of 2c:** text chat with LOCAL's behaviour: send, stop, edit the last message,
regenerate, reasoning ("thinking") shown when the model sends it, per-reply stats, plus the chat
list with new, rename, delete and search, and a model picker.

**Not in 2c (2d; attachments arrived in 2d-2, see the end of this file):** attachments, skills, developer tools, side chat, HTML preview, settings and
generation options, and (since removed) an import from LOCAL in the UI. Commands for these do not exist yet; the UI
must not show enabled controls for them.

## Data shapes

All Rust → JS payloads are JSON. A chat and its messages are passed **as stored**, in LOCAL's
v1 format (camelCase keys), so the UI can be ported from LOCAL unchanged:

```
Chat        { id, title, titleSetByUser, model, createdAt, updatedAt, messages: Message[] , ...unknown }
UserMsg     { id, role: "user", content, createdAt, attachments? }
AssistantMsg{ id, role: "assistant", content, thinking, model, think, createdAt,
              stopped: bool, error: string|null,
              stats: { ...Ollama counts..., contextLimit } | null, mode?, lookups?, skills?, skillCost? }
```

Ollama `stats` keys as LOCAL stores them (read LOCAL's `app\server\routes\chat-stream.js`;
the Rust side must write the same keys, mapping from `observatory_ollama::TurnStats`).

`ChatSummary` (lists) uses **snake_case**, because it is Observatory's own type:
`{ id, title, model, updated_at, created_at, message_count, snippet: string|null }`.
Timestamps are ISO-8601 strings (`2026-12-09T14:32:05.123Z`).

`ModelInfo`: `{ name, size_bytes|null, family|null, parameter_size|null, quantization|null }`.
Cloud models are filtered out on the Rust side.

## Commands (`window.__TAURI__.core.invoke(name, args)`)

Argument names are camelCase in JS, as Tauri converts them.

| Command | Args | Returns | Errors (rejected promise, a plain-English string) |
|---|---|---|---|
| `chat_models` | none | `{ reachable: bool, version: string\|null, models: ModelInfo[], error: string\|null }`; never rejects for "Ollama is off" | none |
| `chats_list` | `{ query?: string }` | `ChatSummary[]`, newest first; with a query, it searches (LOCAL rules, snippet filled) | storage failure |
| `chat_get` | `{ id }` | `Chat` or `null`; **2d-1:** `{ chat, busy }` (see below) | bad id, damaged file |
| `chat_create` | `{ model }` | `Chat` (empty, title "New chat") | |
| `chat_rename` | `{ id, title }` | `ChatSummary` | not found, empty title |
| `chat_delete` | `{ id }` | `bool` | cancels a running reply first |
| `chat_send` | `{ chatId: string\|null, content, model, onEvent: Channel }` | resolves when the turn has **started** (see the stream below) | 409-style "A reply is already being written in this chat", empty message, no such model |
| `chat_edit` | `{ chatId, messageId, content, model, onEvent }` | as `chat_send`; only the last user message may be edited (LOCAL rule) | |
| `chat_regenerate` | `{ chatId, model, onEvent }` | as `chat_send` (drops a trailing assistant reply, answers the last user message again) | "Nothing to regenerate" |
| `chat_stop` | `{ chatId }` | `bool` (was a reply running) | |

`chat_send` with `chatId: null` creates the chat. The title becomes LOCAL's `defaultTitle` of
the first user message unless `titleSetByUser`.

**Polish D:** `chat_send` also takes `continuedFrom?: string`, the chat a summary came from.
A new chat whose first message carries the summary block is titled "<that chat's title>
(continued)", never from the summary. Stored lookup and skill records carry `textAt`, the
length of the reply text (UTF-16 units) when the step happened. A scheduled check that could
not run is stored with `notRun`.

## The stream (`onEvent`, a `tauri::ipc::Channel`)

Each message is one JSON object with a `type`. In order:

1. `{ type: "start", chat: ChatSummary, userMessage: UserMsg|null, replacedId: string|null, assistantId }`.
   This is sent after the user message is saved. `userMessage` is null for regenerate.
   `replacedId` is the edited message whose reply was dropped.
2. Then `observatory_ollama::ChatEvent`s exactly as serialized: `turn_started`,
   `text_delta {text}`, `reasoning_delta {text}`, `usage {stats}`, `error {message, retryable}`,
   and `turn_finished {reason: completed|max_tokens|cancelled|failed, stats}`, which comes once.
3. `{ type: "saved", message: AssistantMsg, chat: ChatSummary }` is last, after the reply is
   written to disk. It is sent for stopped and failed turns too (`stopped: true` or `error`
   set), as LOCAL stores them.

The UI renders from 2; the stored message in 3 is the truth and replaces the live one. If 3
never arrives (the app is closing), the UI shows the reply as interrupted.

## Rules

- One reply at a time per chat (`chat_send`/`edit`/`regenerate` on a busy chat is rejected).
  Different chats may stream at once.
- History sent to Ollama follows LOCAL's choice of which earlier messages to include (read
  `chat-stream.js`). Generation options are Ollama's defaults in 2c.
- Chats live in Observatory's own data folder (`<app data dir>/chats`), never in LOCAL's.
- Stopping keeps the partial reply (`stopped: true`), as LOCAL does.

## Phase 2d-1: settings, model commands, links (added 2026-12-09)

**Scope:** LOCAL's `settings.json` (stored, validated and used by chat), the Settings page
(General, Model, Generation, Interface), the context meter and its banner, the thinking chip,
loaded models with Unload, opening links in the browser. Usage, Skills and Developer are not in
2d-1: their keys (`mode`, `allowedFolders`, `maxLookups`, `skills`) are stored and validated
but do nothing yet.

### Changes to 2c

| What | 2c | 2d-1 |
|---|---|---|
| `chat_get` returns | `Chat \| null` | `{ chat: Chat \| null, busy: bool }`; `busy` is true while a reply runs in that chat (any window) |
| Stored `stats` | LOCAL's keys + `contextLimit` | then, after `contextLimit`: `timeToFirstTokenMs`, `decodeTokensPerSec` (rounded to 0.01; whole numbers stored as integers), `loadMs`, `promptEvalMs`, each only when Ollama reported it |
| Request to Ollama | defaults, thinking off | the settings' system prompt (trimmed; none when empty), the model's `think` (`perModel[model].think === true`; only sent to models that can think) and its options (below) |
| `contextLimit` | model's `num_ctx` | the `num_ctx` actually sent, else the model's configured context |
| `model` arg of `chat_send`/`edit`/`regenerate` | required | an empty string means the default model from the settings |

Options sent are the saved per-model overrides. Ollama supplies the model parameters for values left unset.

### Settings shape (`settings_get`, and what saves resolve to)

LOCAL's ten keys, in this order, cleaned as LOCAL's `get()` does (a saved value is kept only
when its JSON type matches the default):

```
{ theme: "system"|"dark"|"light", systemPrompt: string, showReasoning: bool, model: string,
  mode: "chat"|"developer", allowedFolders: string[], maxLookups: number,
  skills: { enabled: string[], disabled: string[], pinned: string[] },
  perModel: { [model]: { options?: { [key]: number }, think?: bool } } }
```

Stored at `<app data dir>/settings.json` as `{ "version": 1, ...keys }`, written atomically.
Unknown keys in the file are kept on disk but not returned. A damaged file reads as defaults and
is renamed to `settings.damaged.json` on the next save. **S1a:** replaced by a timestamped copy
that is never overwritten; see "S1a: storage integrity" at the end.

### Commands

| Command | Args | Returns | Errors (plain English, LOCAL's wording) |
|---|---|---|---|
| `settings_get` | none | Settings | storage failure |
| `settings_save` | `{ changes: { theme?, systemPrompt?, showReasoning?, model?, mode?, maxLookups? } }` | Settings | "Unknown field: X", "Theme must be one of: system, dark, light", "Custom instructions is too long (max 20000 characters)", "Show reasoning must be true or false", "Lookups per reply must be between 1 and 50", "Invalid model name", a model that is not installed (asks Ollama) |
| `settings_save_model` | `{ prefs: { model, think?, options?, reset?, pinned? } }` (`pinned: true` keeps the model at the top of the Chat page's picker, `false` removes it; `reset` leaves it) | Settings | "options must be an object", "Unknown option: X", a value out of range; `null` for an option clears it; `reset: true` clears every option and keeps `think` |
| `models_details` | `{ name }` | `{ name, family, parameterSize, quantization, format, maxContext, configuredContext, parameters, capabilities, vision, tools, thinking, knownSha256, contextBudget, cardDefaults, note }` (camelCase, as LOCAL) | Ollama off, no such model |
| `models_loaded` | none | `[{ name, size, sizeVram, contextLength, expiresAt }]` | Ollama off |
| `models_unload` | `{ name }` | `true` | Ollama off, invalid name. Unloads only; nothing here ever loads a model |
| `open_external` | `{ url }` | `null` | "Only web links (http or https) can be opened", "That link is too long to open (max 2,000 characters)", "That link has characters that can't be opened safely", "That link is not a valid web address" |

`open_external` rules: `http`/`https` only, parsed strictly (host labels, bracketed IPv6, port
1–65535, valid `%xx` escapes, a single `#`), at most 2,000 characters, printable ASCII only
with no spaces, quotes, backslashes, `<>` or control characters, no `user@` part. It starts
`%SystemRoot%\explorer.exe <url>` with `std::process::Command` (no shell); commas are sent
as `%2C`. The UI sends apostrophes as `%27` (`linkForBrowser`). A link's right-click menu
offers "Open in browser" and "Copy link".

### UI rules

- The theme applies app-wide via `data-theme` on `<html>` (`system` removes it); the last theme
  is cached in localStorage so the window opens in it before the settings arrive.
- Show reasoning off hides reasoning blocks (live and stored); the live line then says
  "Thinking (hidden; turn on "Show reasoning" in Settings to see it)".
- The chat's model picker saves `settings.model` (LOCAL has one model setting); it is the
  default for new chats. The thinking chip appears for models that can think and writes
  `perModel[model].think`.
- Context meter: the last counted reply's `promptTokens + outputTokens` against its
  `contextLimit` (else the model's configured context). Amber from 60 %, red from 85 %; from
  75 % a banner offers a new chat (dismissable per chat for the session).
- A chat opened while `busy` shows "A reply is still being written in this chat" and is
  re-read every 1.5 s until the reply is saved; Stop calls `chat_stop`.

## Phase 2d-2: attachments (added 2026-12-09)

**Scope:** LOCAL's attachments end to end: attach button, paste, drag and drop onto the chat;
chips with thumbnail, name, description and remove; images, text/code files and PDFs; chips on
sent messages with LOCAL's preview of exactly what the model is given. Ported from
`server/storage/uploads.js`, `server/routes/uploads.js`, `server/files/{read,attach,pdf-worker}.js`
and `public/js/attachments.js`.

### Storage (LOCAL's layout)

`<app data dir>/uploads/<id>.<pdf|png|jpg|txt>` (the file as received) and `<id>.json`, both
written through a temporary file and a rename, the description as `JSON.stringify(meta, null, 2)`:

```
{ version: 1, id, name, kind: "pdf"|"image"|"text", format: "pdf"|"png"|"jpeg"|"text", mime, size,
  text, truncated, pages, width, height, createdAt, chatId: null|"<chat id>" }
```

Ids are `^[a-f0-9]{24}$`. `text` is what the model is given (a text file's text, a PDF's
extracted text, `""` for images). Lifecycle: pending (`chatId: null`) → sent (`chatId` set when
the message is sent) → removed with its chat. Unsent uploads older than 24 h are removed when
the app starts. Code: `crates/observatory-chats/src/uploads.rs` (store, detection, decoding,
limits) and `base64.rs`, `app/src-tauri/src/uploads/service.rs` (LOCAL's routes and model
input), `uploads/bridge.rs` (commands).

Rules (LOCAL's): the type comes from the bytes, never the name (`%PDF-` within the first KB,
PNG and JPEG magic; anything else must be UTF-8, or UTF-16 with a BOM, with no NUL characters;
line ends become `\n`). Limits: 20 MB per file, 200,000 characters of text (then `truncated`),
500 PDF pages, 8 files per message, 60 s to read a PDF. Images are re-encoded in the page as PNG
(from PNG or GIF) or JPEG, at most 1600 px on the longer side.

`AttachmentMeta` (LOCAL's `publicMeta`; what the page sees and what a user message stores in
`attachments`, in this key order): `{ id, name, kind, mime, size, pages, chars, truncated, width, height }`.

### Commands

| Command | Args | Returns | Errors (LOCAL's wording) |
|---|---|---|---|
| `upload_add` | `{ name, data: base64, pdf?: { text, pages, truncated } }` | `{ attachment: AttachmentMeta }` | "File name is empty", "File data must be base64", "That file is too big (the limit is 20 MB).", "That file is empty.", "This kind of file can't be read here. PDFs, images, and text or code files work.", "That file has no text in it.", "This PDF has no text to read. It is probably scanned pages (pictures of text). Try a screenshot of the page instead.", "This PDF could not be read." (Observatory's own: no `pdf` sent) |
| `upload_text` | `{ id }` | `{ attachment, text }` | "Invalid attachment id", "Attachment not found" |
| `upload_image` | `{ id }` | the image's bytes (raw IPC response: an `ArrayBuffer`) | as above, "Only images can be shown" |
| `upload_delete` | `{ id }` | `true` | as above, "This file is part of a sent message. Delete the chat to remove it." |
| `chat_send` | **adds** `attachments?: string[]` (upload ids) | as before | "Up to 8 files per message", "Invalid attachment id", "An attached file is missing. Remove it and attach it again.", "That file was already sent. Attach it again to send it once more." |

`chat_send` follows LOCAL's send route: the ids are checked first, the text may then be empty
(`""`), the uploads are marked sent in the chat (checked and written under one lock, so a file
can never belong to two chats), the user message stores their `AttachmentMeta`s, and the title
is made from the text or, when it is empty, the file names. `chat_edit` takes no attachments, as
in LOCAL: the edited message keeps its files and may then have empty text. `chat_delete` removes
the chat's uploads.

### PDFs (my decision and security conditions: `docs/HANDOFF.md`)

The page reads a PDF's text before uploading it (`app/ui/js/chat/pdftext.js`) with pdf.js
6.5.438, vendored in `app/ui/vendor/pdfjs/` (`pdf.min.mjs`, `pdf.worker.min.mjs`, `cmaps/`, the
LICENSE files; no standard fonts, no wasm, no viewer). The page creates the worker itself and
gives it to pdf.js as its port, so pdf.js can never fall back to parsing on the page.
`getDocument` gets `isEvalSupported: false` (a no-op in 6.5.438, which has no eval path left),
`disableFontFace: true`, `useWasm: false`, `enableXfa: false`, `disableWorkerRendering: true` and
`useWorkerFetch: true` (the worker fetches the character maps CJK text needs). Text only: pages
are never rendered. The text follows LOCAL's pdf-worker (`--- Page n ---` blocks, tidied white
space, the limits above, empty when there are only markers). Rust stores it in
`text`/`pages`/`truncated` after checking the bytes really are a PDF; text sent with any other
file is ignored.

**CSP change: `worker-src 'self'` only.** Tauri adds its CSP header only to HTML files, so the
worker script itself runs without a CSP (it has no Tauri bridge either way). The window also
gets `dragDropEnabled: false`, so HTML5 drag and drop reaches the page (on Windows Tauri
otherwise takes file drops itself).

### Model input (LOCAL's `expandHistory`)

For every user message with attachments, in order: text files and PDFs become
`<attached_file name="…" [pages="n"] [note="only the first part is included"]>\n…\n</attached_file>`
(`"` in names becomes `'`); images go as base64 in that message's `images` for models with the
`vision` capability, otherwise `[The user attached an image, "…", but this model can't see images.]`;
an upload that is not here (a chat copied in without its files) becomes
`[An attached file, "…", is no longer on this PC.]`, which replaces 2c's "not available in this
app" note. The blocks, then the text, are joined with blank lines; an image alone is sent as
`(see the attached image)`. An over-long chat gets LOCAL's "too long for the model's memory"
error (unchanged since 2c).

### UI rules

- The tray sits above the composer; chips are built once and only their changing parts are
  written. States: reading ("Preparing…", "Reading on this PC…", "Reading page 9 of 24…" with a
  progress bar), ready (description; click for the preview), error (red, LOCAL's message).
- Send waits until every file is read; error chips are not sent and stay until removed. When a
  send starts, ready files leave the tray; if the core refuses before the turn starts they come
  back.
- With images attached for a model that cannot see, the tray shows LOCAL's note and a toast.
- Thumbnails (tray, messages, preview) are drawn on a `<canvas>` from `upload_image` bytes;
  nothing is loaded from a URL, and nothing in model text can load an image.
- Preview: `upload_text` for text and PDFs, the image itself for images, in LOCAL's wording.

## Phase 2d-5: side chat, HTML preview, Usage (added 2026-12-09)

The import from LOCAL (my earlier app) was **removed in Polish C** (redundant and unused): its commands, report and rules are gone. Do not restore it.

New commands (in `build.rs` and `capabilities/default.json`; errors go through `applog::logged`,
which logs the command name and the error, never content).

| Command | Args | Returns | Errors |
|---|---|---|---|
| `side_chat_destination` | none | `{ destination: { model, origin, remote }, error: string \| null }` | Model selection and Ollama errors. When the route is known but the model is unavailable, returns the route with an error. |
| `side_chat_send` | `{ messages: [{ role, content }], mainChatId: string \| null, destination: { model, origin, remote }, onEvent: Channel }` | the `start` event | Invalid messages or main chat id, busy side chat, model or Ollama errors, or "The Side Chat destination changed. Check the new destination and send again." |
| `side_chat_stop` | none | `bool` (whether a side reply was running) | none |
| `preview_create` | `{ html }` (the sanitiser's output only) | `{ id: 32 hex, url: "http://preview.localhost/<id>" }` | "Nothing to preview", "This page is too big to preview (max 512 KB)", "This page wasn't prepared for a safe preview (reason).", "Too many previews in a minute. Wait a moment and try again." |
| `usage_get` | `{ fresh: bool }` (S1b: the models folder is the saved `modelsFolder` setting, no longer an argument) | see below | none for the folder (a saved folder that is no longer a full path is ignored and the default measured) |

Side Chat uses the saved default. The composer shows the route from `side_chat_destination`
before enabling Send. The core resolves the route again and refuses a mismatch before building
the request. Side messages stay in view across machine changes, and only the messages for the
receiving computer are sent. The sharing choice is saved with its destination and cleared when
a different computer is selected.

**Side chat stream** (`onEvent`): `{ type: "start", model, destination, sawMainChat: { included, total } | null }`,
then the main chat's turn events (`text_delta`, `reasoning_delta`, `usage`, …), then always
`{ type: "done", message: { role: "assistant", content, thinking, model, stats | null, sawMainChat, stopped, error } }`.
Nothing is saved. With `mainChatId`, a read-only copy of that chat goes in front (attachments
named, never included), trimmed to the newest messages that fit in about half the model's context.

**Usage** (`usage_get`, snake_case): `{ folders: { chats, uploads, logs, models: { path, exists, bytes, files } },
models_dir_source: "default" | "chosen", models_dir_default, settings_file: { path, exists, bytes },
replies: { folder, chat_files, damaged_files, models: ModelUsage[], totals: ModelUsage },
measured_at, from_cache, age_seconds, cache_seconds, side: { since, models: [{ model, replies, prompt_tokens, output_tokens, eval_ms }] } }`.
`ModelUsage` is `{ model, replies, counted, stopped, failed, chats, prompt_tokens, output_tokens,
eval_ms, total_ms, load_ms, prompt_eval_ms, tokens_per_sec, first_at, last_at }`. Folders are
measured off the UI thread and kept for 60 s; `fresh` measures at once. Side counts are live.
Since review M1–M3 (2026-12-17): `folders` adds `checkpoints` and `vectors`; `replies` adds
`too_large_files`, `unreadable_files`, `complete` and `problem` (a sentence, or null);
`ModelUsage` adds `completed`, `legacy`, `hidden`, `requests` and `summaries` (kept compaction
summaries, whose tokens are in the totals), and its tokens and times sum
every request of a reply (the saved reply's `usage`), falling back to `stats` for older replies.
`recovery_get` answers `{ checkpoints: { folder, bytes, replies, maxBytes, maxReplies,
workspaces: [{ folder, known, inList, bytes, replies, writing, oldest, newest }] }, vectors:
{ folder, bytes, files, workspaces: [{ id, folder, inList, bytes }] }, inBackups: false,
confirmUnavailable }`; `recovery_clean_checkpoints { folder }` and `recovery_clean_vectors { id }`
show a native confirmation first and reject with "Nothing was deleted." on Cancel.

**Preview scheme**: `http://preview.localhost/<id>` serves a stored page with its own CSP
(`sandbox; default-src 'none'; script-src 'none'; …; frame-ancestors http://tauri.localhost tauri://localhost`).
It answers GET only, only to a frame (`Sec-Fetch-Dest: iframe`), and gives 404 after 30 minutes.
The design is in `app/src-tauri/src/preview/service.rs`. The app's CSP gains only
`frame-src http://preview.localhost`.

## Phase 2d-3/4: skills, Developer mode and "What was sent" (added 2026-12-09)

**Scope:** LOCAL's skills (`server/skills/{store,session,audit}.js`, `routes/skills.js`,
`public/js/skills.js`, `public/js/settings/skills.js`) and Developer mode
(`server/developer/{policy,tools}.js`, `routes/developer.js`, `public/js/developer.js`,
`public/js/settings/developer.js`), plus Observatory's own record of exactly what each reply
sent (principle 9). Code: `app/src-tauri/src/skills/{store,session,service,bridge}.rs`,
`dev/{policy,tools,service,bridge}.rs`, `chat/tool_permissions.rs`, `win_fs.rs`,
`chat/request_record.rs`; the loop is `ChatService::run_turn` (`chat/service/turn.rs`). Page: `app/ui/js/chat/{toolfmt,toolchips,sentfmt,sentview,devbar}.js`,
`app/ui/js/settings/{ui,skillstab,devtab}.js`, `app/ui/css/tools.css`.

### Storage

- Skills: `<app data dir>/skills/<group>/<name>/SKILL.md` (front matter `name`, `description`,
  `group`, then the body) and `<app data dir>/skills/CORE.md`, LOCAL's layout. The starter skills
  (`app/src-tauri/starter-skills/`) are copied in once, when the folder does not exist yet.
- Audit: `<app data dir>/skills-audit.jsonl`, one JSON line per load, refusal or change (`at`
  first), moved to `skills-audit.old.jsonl` at 512 KB (one old copy). Never holds skill text or message text.
- Settings (LOCAL's keys): `mode: "chat" | "developer"` (default `"chat"`), `allowedFolders:
  string[]` (default `[]`, at most 20), `maxLookups` (1–50, default 10), `skills: { enabled:
  bool, off: string[], offGroups: string[] }` (default `{ enabled: true, off: [], offGroups: [] }`).
  `settings_save` now also takes `mode` and `maxLookups`.

### Commands

| Command | Args | Returns |
|---|---|---|
| `skills_list` | – | LOCAL's `GET /api/skills`: `{ enabled, prefs, core: {text,tokens,words}\|null, skills: [{name, group, description, tokens, text, on}], problems: [{path, reason}], perMessage: {core, index, total, indexText}, limits: {contextLimit, budget, share, headroom, maxLoadsPerReply, loadSkillTool, estimate}, defaults: {core}, folder }` (`defaults` and `folder` are Observatory's) |
| `skills_audit` | – | `{ entries }`, the newest 100, newest first |
| `skills_switch` | `{ change }`: exactly one of `{enabled}`, `{skill:{name,on}}`, `{group:{name,on}}`, `{reset:true}` (Observatory's: everything back on) | `{ settings }` |
| `skills_save` | `{ skill: {name, group, description, body, originalName?} }` | `{ skill: {name, group, description, tokens} }`; a renamed skill keeps its off switch |
| `skills_delete` | `{ request: {name, confirm} }` (`confirm` repeats the name) | `{ deleted }` |
| `skills_core` | `{ core: {text} }` | `{ core }` |
| `dev_folder_add` | `{ folder: {path} }` | `{ settings, added }`; refusals in LOCAL's words ("Up to 20 folders.", drive roots, system and user folders, …) |
| `dev_folder_remove` | `{ folder: {path} }` | `{ settings }` |
| `dev_browse` | `{ path? }` | no path: `{ path: null, parent: null, entries }` (the allowed folders); else `{ path, parent, entries: [{name, path, type: "folder"\|"file", size?}], more }`, folders first, at most 1,000; `parent` is null at an allowed root. Links, hidden or system items, cloud placeholders and private names are never listed |
| `dev_attach` | `{ file: {path, pdf?} }` | `{ attachment: AttachmentMeta }` (as `upload_add`; a PDF needs `pdf` text read in the page) |
| `dev_pdf_bytes` | `{ path }` | a PDF's bytes (`ArrayBuffer`) for the page to read with pdf.js; anything else: "That is not a PDF." |

### `/name` and the tool loop

- A message starting with `/name` loads that skill before anything is saved; an unknown,
  switched-off or over-budget skill refuses the send with LOCAL's text and nothing is written.
  The model gets the message with `/name` removed; the stored message keeps what you typed.
- With skills on and a model with the `tools` capability, `load_skill` is offered (at most 3
  loads per reply, within 35 % of the context). In Developer mode with at least one allowed
  folder and a tools model, the four read-only tools are offered too (`list_folder`,
  `read_file`, `search_text`, `find_files`), at most `maxLookups` per reply.
- Rounds as LOCAL: ask, answer each call (only tools offered in that request; in Chat mode file
  tools never run; over the limit the model gets "Lookup limit reached (N per reply). Answer now
  with what you have."), ask again; stop when there are no calls or after `maxLookups + 3`
  rounds, the last request offering no tools.

### Stream events (added)

- `{ type: "skill", skill: SkillRecord }` once per skill loaded or refused, where
  `SkillRecord = { name, via: "slash"|"tool", status: "loaded"|"refused", reason?, tokens?, group?, text? }`
  (`text` is exactly what the model got).
- `{ type: "lookup", lookup }` twice per lookup with the same `id`: first
  `{ id, tool, args, status: "running" }`, then `{ id, tool, args, ok, path, summary, output, status: "done" }`
  (`output` cut to 20,000 characters).
- The page sees one turn per reply: one `turn_started`, one `turn_finished` at the end (the
  stats of the last request that succeeded), and a `"\n\n"` text delta between rounds when needed.

### Stored reply (added keys, LOCAL's order)

After `stats`: `mode: "developer"` (only in Developer mode), `lookups` (when any), `skills`
(when any), `skillCost: { core, index, loaded, budget, contextLimit, note? }` (when skills were
on), then Observatory's `request` (below). LOCAL ignores keys it does not know.

### `request`: what was sent (Observatory's, principle 9)

```
{ version: 1, startedAt, model, mode, think, options, contextLimit,
  system: { text, chars, parts: [{label, chars}], note, textTrimmed? },
  messages: [{ id, role, chars, same? | ownChars + sentHead, note?, skipped?, attachments?, images? }],
  rounds: [{ toolsOffered, extraMessages, toolCalls: [{name, args}],
             results: [{ tool, lookupId | skill | limit, status, chars, head }],
             ms, firstTokenMs, loadMs, promptTokens, outputTokens, finish }],
  totalMs, messagesLeftOut?, trimmed? }
```

- Never holds attachment bytes or base64. A text or PDF attachment appears as
  `{ id, name, kind, chars, head, truncated }` with `head` its first 200 characters; an image as
  `{ id, name, kind: "image", sent }`. A message whose sent copy differs from the stored text
  keeps only `sentHead` (200 characters). Tool results keep `head` (200); the full lookup output
  is in `lookups`, the full skill text in `skills`.
- At most 256 KB. When bigger it is trimmed in this order: file and result starts, the system
  prompt's text (to 20,000 characters, `textTrimmed`), the oldest messages (`messagesLeftOut`),
  tool call arguments, then a summary only; `trimmed` says what was cut.
- The page shows it from the reply's eye button ("What was sent"); replies without it say the
  reply predates the record.

## Final-review items: pin, export, delete all, exact request, ask before each lookup, Interface, fit check (added 2026-12-09)

**Scope:** items 16, 17, 19, 20, 22, 23 and 26 of the final product review. Code:
`app/src-tauri/src/chat/service/{extras,ask}.rs`, `chat/{request_body,request_record}.rs`,
`settings/service.rs`, `crates/observatory-chats/src/{settings,store,chat}.rs`,
`crates/observatory-ollama/src/models.rs`. Page: `app/ui/js/chat/{find,findfmt,fit,fitpicker,
exportfmt,exportdialog,askcard,askfmt}.js`, `app/ui/js/settings/{interface,interfacefmt,uitab,
resetrow,askcard,chatdata}.js`, `app/ui/js/pages/{loadedcard,loadedfmt}.js`, `app/ui/js/shortcuts.js`,
`app/ui/css/features.css`.

### Commands (added)

| Command | Args | Returns |
|---|---|---|
| `chat_pin` | `{ id, pinned }` | `ChatSummary`. Pinning writes Observatory's `pinned: true` into the chat file; unpinning removes the key (the file's bytes are as before). `updatedAt` never changes |
| `chat_export` | `{ id, format: "markdown"\|"json", text? }` | `{ path, folder, name, bytes, text }`. Written to `<app data dir>/exports/` only, under a name the core makes (`<title slug, ASCII, ≤ 40>-YYYY-MM-DD-HHMMSS.<md\|json>`, `-2`, `-3`… rather than overwrite). JSON is the chat file byte for byte (`text` must be absent; it comes back in `text`). Markdown is the page's text (`chat/exportfmt.js`, ≤ 20 MB; `text` comes back `null`). No save dialog. The result dialog's Open folder passes `folder` to `open_folder`, which accepts it because it is inside the app data dir (tested in `chat/service/tests.rs`) |
| `chats_delete_all` | `{ confirm }` (must be `"DELETE ALL"`, LOCAL's text) | `{ deleted }`. Deletes every chat and every sent upload; refused with "Stop the running reply first" while a reply runs |
| `chat_request_body` | `{ chatId, messageId }` | `{ messageId, exact, notes, stored, rebuilt, imagesHidden, rounds: [{ round, chars, json }] }`: the exact `/api/chat` body of each request round, pretty JSON. Images are `"<image: name, N KiB>"`, never data. `exact` is false (with `notes`) when the rebuilt conversation does not match the record's per-message lengths or the record predates `toolDefs`/`extra`. Errors: no record ("This reply was written before…"), a summary-only record, an unknown reply |
| `chat_lookup_answer` | `{ chatId, lookupId, allow }` | `bool`: false when nothing with that id is waiting (answered, timed out or stopped) |

`chats_list` summaries gain `pinned: bool`. `chat_get` returns `{ chat, busy, asking }`, where
`asking` is the lookup waiting for Allow / Deny in that chat (`null` when none), so a reloaded
page can show the card again.

### What is stored and what is rebuilt ("Copy request (JSON)")

- **Stored** in `request` (added keys, all bounded): `vision` (whether images went as pictures),
  `slash` (the `/name` removed from the message, or null), `toolDefs` (each tool definition
  offered, once, by name), `extra` (the tool-call and tool-result messages sent back between
  rounds; dropped first, with a `trimmed` note, if the record would pass 256 KB), and per round
  `doneReason`, `promptEvalMs`, `evalMs`, `ollamaTotalMs`.
- **Rebuilt** on request: the conversation, from the chat file and its uploads, exactly as
  `expandHistory` made it (truncated to before the reply, `/name` stripped), then checked against
  the record. Rebuilding keeps the record small; tests compare the rebuilt bodies with what the
  fake Ollama received, including tool rounds and images.

### Settings (Observatory's own keys, kept apart from LOCAL's ten)

- `askBeforeLookup: bool` (default `false`).
- `interface: { textSize: "small"|"default"|"large"|"larger", density: "comfortable"|"compact",
  sendKey: "enter"|"ctrl-enter", composerHint: bool, renderMaths: bool, colourCode: bool }`
  (defaults `default`, `comfortable`, `enter`, `true`, `true`, `true`; the last two are S11).
  `settings_save` takes a partial `interface` and merges it.
- Both are returned by `settings_get` and every save.
- S1b: `modelsFolder: string` and `localDataFolder: string` (default `""`, meaning Ollama's
  default models folder and LOCAL's default data folder). Always returned; `settings_save`
  takes either, `""` (or blanks) resets it, anything else must be a full folder path
  ("Use a full folder path, such as D:\Ollama\models" / "… C:\Users\me\project",
  "That folder path is not valid", "Models folder must be text"). A stored value that is no
  longer a full path reads as `""`.

### Ask before each lookup (stream, added)

With `askBeforeLookup` on, before a known file tool runs the core sends
`{ type: "lookup", lookup: { id, tool, args, status: "asking", askedAt, timeoutSecs } }` and
waits for `chat_lookup_answer`. Allow runs it as usual (`running`, then `done`). Deny, no answer
within 5 minutes, or Stop end it with `{ id, tool, args, ok: false, path: null, summary,
output, status: "done" }`, and the model gets the refusal as the tool output ("Refused: the user
did not allow this lookup, so it was not run. Answer with what you have, or ask the user.").
Stop also ends the reply.

### `models_details` (added)

`shape: { layers, heads, kvHeads, embedding, keyLength, valueLength }` from Ollama's
`model_info` (`<arch>.block_count`, `.attention.head_count`, `.attention.head_count_kv`,
`.embedding_length`, `.attention.key_length`, `.attention.value_length`); null when unknown.
Fit estimates also read `kvHeadsByLayer`, `recurrentLayers`, `slidingWindow`,
`slidingWindowPattern`, `keyLengthSwa`, and `valueLengthSwa`. These fields are null
when the details cannot be read from the model metadata.

### UI rules (added)

- Text size and density are `data-text-size` / `data-density` on `<html>`; `tokens.css` scales
  the type tokens (`--t-scale`) and spacing tokens from them. No inline styles.
- Find in this chat uses the CSS Custom Highlight API; the messages' DOM is never changed.
- The fit check reads `telemetry_snapshot`, `models_loaded`, `models_details` and `local_ai_status`. It never
  loads a model.
- The Monitor's "Loaded models" card calls `models_loaded` every 5 s, only while the Monitor is
  shown and the window is visible.

## Stage S2a: content and boundary hardening (added 2026-12-09)

### Settings (added, read-only)

`settings_get` and every save also return `developer`, the core's own answer (the page never
works it out from `mode` and `allowedFolders`). It is never stored.

```
developer: { requested: bool,            // mode == "developer"
             active: bool,               // requested and at least one usable folder
             reason: "chat"|"on"|"noFolders"|"refusedFolders",
             usableFolders: string[],    // the stored folders that pass the checks today
             refusedCount: number }
```

The devbar chips, the folder-chip tooltip, the empty-chat screen and Settings › Developer read
only this (`devState` in `chat/toolfmt.js`). Refused folders are never chips; Settings ›
Developer lists them as "ignored".

### Commands (added)

| Command | Args | Returns | Errors |
|---|---|---|---|
| `diag_export` | none | `{ path, folder, name, bytes }` | "The diagnostics export failed" |

`diag_export` writes `<app data dir>/exports/observatory-diagnostics-<time>.txt` (`AppPaths::exports`;
`%TEMP%\Observatory\exports` after a fatal start-up fault): version, OS, aliased folders and the
log, redacted with the non-verbose rules. No UI button yet.

### Errors (added)

- Usage models folder and the `localDataFolder` setting: "Network folders can’t be used here: Windows
  would connect to that computer and sign in to it. Use a folder on this PC." for `\\server\…`,
  `\\?\UNC\…`, `//server/…` and mapped network drives, before any file access.
- Pictures: "That picture’s size can’t be read from its header, so it can’t be checked. Save it
  again as PNG or JPEG and attach it again." when the header is unreadable or says zero size
  (upload, thumbnails; in history such a picture is replaced by a note). The page checks the
  same header (`imageHeaderSize`, `attachfmt.js`: PNG, JPEG, GIF, WebP) before decoding and
  refuses over 40 megapixels or unreadable with the same wording.

### Links (changed)

- Every link the Markdown renderer makes (written, bare and `<…>`) goes through `linkCheck`.
  Look-alike hosts (IDN or punycode not shown in the words) are labelled and asked about.
- Once the conversation has read files (a user message with attachments, or a reply with
  lookups, in the main chat; a side chat counts its main chat), every link asks first:
  "Open <host>?" with "This conversation read files from your computer. Anything in the link's
  address could be sent to <host>: <url>" (`outboundLinkDialog`, `chat/chatfmt.js`). Rows are
  marked with `data-read-files`. `open_external` is still the final check.

### Rendering (changed)

- Inline Markdown parsing is linear in the input; nesting stops at 8 levels; a table has at
  most 64 columns and 20,000 cells (later rows stay as text).
- While a reply streams, `LiveMarkdown` re-parses at most once a second once a parse costs
  over 4 ms; cheap updates are never delayed and the final text always renders.

### Workers (added)

Every non-HTML response from the app's own origin carries
`default-src 'none'; script-src 'self'; connect-src 'self'; worker-src 'none'; base-uri 'none'; form-action 'none'`
(`worker_csp.rs`), so the pdf.js worker can't eval, reach IPC or the network, or start workers.
The main window is therefore built in `setup` (`"create": false` in `tauri.conf.json`).
## S1a: storage integrity (added 2026-12-09)

**Scope:** review item F1, durable writes, the version guard, settings robustness, damaged-file
visibility and D12. Code: `crates/observatory-chats/src/{local_v1,store,settings,uploads,
fault}.rs`, `app/src-tauri/src/chat/{request_record,request_body,bridge}.rs`,
`chat/service/{turn,extras,mod}.rs`, `settings/service.rs`. Page: `app/ui/js/chat/{sentfmt,
sentview,stream,turns,view}.js`, `app/ui/js/settings/{datahealth,datahealthfmt}.js`.

### Compact `request` (F1)

New replies no longer store `request.messages`, a copy of every earlier message that made a
chat file grow with the square of its length. They store this instead:

```
history: { count, fingerprint: "fnv1a64:<16 hex>",
           listed: [{ index, id, role, chars, ... }] }   // the `messages` entry shape, plus index
```

- `count` is the number of messages before the reply. `fingerprint` hashes each message's id,
  role and the content actually sent (`-` when skipped), plus its image count. `listed` keeps
  the entries after the last assistant message only (this turn's user message), each with its
  position. `version` stays 1; the change is additive.
- `chat_request_body` rebuilds the conversation from the chat file as before and now also
  returns `messages` (the full list in the old entry shape, `listed` entries winning where the
  ids match), `messagesLeftOut` and `messagesFrom: "rebuilt" | "stored"`. When the chat's
  message count or fingerprint no longer matches, `exact` is false with a note ("The chat had N
  messages before this reply when it was sent, and has M now.", or "…has changed since it was
  sent…").
- Records written before S1a (with `messages`) are shown and checked as before
  (`messagesFrom: "stored"`).
- Trimming the oldest messages to stay under 256 KB is one pass, with the same result as before.
- A synthetic 3,000-message chat is 8.3 MiB (it was quadratic before) and opens in under 0.5 s
  in a debug build.

### Stream (added)

`{ type: "save_failed", reason, message }`: the reply was written but could not be saved (disk
full, access denied, a read-only chat). `reason` is plain English, for example "This reply
could not be saved: the disk is full (…). Free some space…". `message` is the reply as it
would have been stored. The page keeps it on screen with "Not saved: copy it before you leave
this chat" and the reason.

### Commands (added)

| Command | Args | Returns |
|---|---|---|
| `chats_damaged` | none | `{ folder, damagedFolder, files: [{ file, reason, bytes, modified }] }`: chat files that could not be read (damaged, too big, id mismatch), so they are missing from the list. Chats from a newer version are not here; they are listed, read-only |
| `chat_move_aside` | `{ file }` (a name from `chats_damaged`) | `{ path, folder }`. Moves the file into `chats/damaged/` under an unused name; nothing is deleted. Refused for a file that reads as a chat, or a name that is not a plain chat file name. The page asks first |

Both folders are inside the app data dir, so `open_folder` accepts them (Show folder).

### Version guard (added fields)

- A chat, settings file or upload description whose `version` is a number above what this
  build knows is opened **read-only**. It is read and shown; every change is refused with
  "This chat was saved by a newer version of Observatory (format N; …), so it is open read-only
  and nothing in it is changed."; its bytes are never rewritten. A missing `version` counts as known. `ChatStore::update` refuses before its change
  runs. `chat_send` checks this before any attachment is given to the chat, and if the message
  still can't be saved (disk full, access denied) its attachments are given back
  (`UploadStore::unmark_sent`), so a retry never meets "That file was already sent".
- The page shows a sticky "Read-only chat" banner, hides edit, regenerate and retry, and
  switches the message box, attach button and drop zone off with the reason.
- `chats_list` summaries gain `read_only: true`, and `chat_get` gains `readOnly: "<reason>"`
  next to `chat`/`busy`/`asking`, each only when it applies. The page shows a banner.
- `settings_get` gains `fileState: { readOnly, problem, setAside, folder }`, only when the
  settings file is not fine (newer, damaged or the wrong shape). Settings › Data shows it.

### Files and start-up

- Every save writes a temp file, `sync_all`s it, then renames it over the old file (on Windows
  `MoveFileExW` with write-through; the folder itself is not synced there).
- Unknown keys are kept on every round trip. Chat, settings and upload reads accept a UTF-8 BOM,
  which is never written. LOCAL v1 encoding, decoding and version checks live in
  `crates/observatory-chats/src/local_v1.rs` (D12).
- A damaged or wrong-shape `settings.json` is copied to
  `settings.damaged-<YYYYMMDDTHHMMSS-mmmZ>.json` (`-2`, `-3`… if taken) before it is replaced.
  Copies are never overwritten.
- At start-up, temp files (`<name>.<8 hex>.tmp`) older than 60 s are removed from the data,
  chats, uploads and exports folders, and from `skills/` and its group and skill folders (two
  levels, never through a link or junction). Upload data files with no description (a cut-short import
  or attach) older than 60 s are moved to `uploads/orphans/`, The log gives counts, never full paths.

## Stage S1b: lifecycle and paths (added 2026-12-09)

Review stage S1b (`docs/review/2026-12-09/00-plan.md` section 7). Rust: `app/src-tauri/src/paths.rs`
and `app/src-tauri/src/lifecycle/` (`instance`, `lock`, `startup`, `shutdown`).

### Command (added)

| Command | Args | Returns | Errors |
|---|---|---|---|
| `startup_status` | none | `{ fatal: Fault \| null, warnings: Fault[], log_dir: string \| null }` | none |

`Fault` is `{ kind, title, detail, path: string | null }`. `kind` is one of `data_folder`,
`in_use`, `chats`, `log`, `settings`, `folder`, `services`, `telemetry`. The page asks this
first (`js/startup.js`). With `fatal`, no other service exists: every other command fails with
Tauri's "state not managed" error, so the page shows only the error page (title, detail, where,
the log folder, "Nothing was deleted or changed."). Warnings are notices above the page.

| Fault | Fatal? | What happens |
|---|---|---|
| data folder is a file, can't be created or read | yes | log goes to `%TEMP%\Observatory\logs`; nothing in the data folder is touched |
| another process holds `observatory.lock` | yes ("Observatory is already using this data folder") | as above |
| `chats` is a file | yes | the file is kept |
| a store fails to open | yes (`services`) | the error text is shown |
| `logs` is a file / unwritable | no (`log`) | log in `%TEMP%\Observatory\logs` |
| `settings.json` is a folder, unreadable, not JSON or not an object | no (`settings`) | defaults in use; the file is left as it is (a UTF-8 BOM is not damage) |
| `uploads`, `skills` or `exports` is a file | no (`folder`) | that feature fails until fixed |
| the sampler thread can't start | no (`telemetry`) | the Monitor stays empty |

### Paths (D13)

`AppPaths::under(data)`: `chats/`, `uploads/`, `skills/`, `skills-audit.jsonl` (+ `.old`),
`settings.json`, `logs/`, `exports/`, `observatory.lock`. The data folder is still Tauri's
`app_data_dir` (`%APPDATA%\com.zead.observatory`). `observatory-chats` and `applog` still build
their own sub-paths from the data folder; tests pin them to `paths.rs`.

### One instance and the data lock (D1)

- `tauri-plugin-single-instance` 2.5.5 is registered first (not in the self-tests). A second
  launch hands over and exits before setup; the first instance unminimises, shows and focuses
  its window. Forwarded arguments are ignored and never logged. No capability is needed (the
  plugin has no commands).
- `observatory.lock` in the data folder is held with an exclusive `File::try_lock` for the
  process's life. The OS releases it when the process ends; the file itself stays.

### Shutdown (D8)

On `RunEvent::Exit`: every running chat reply is stopped as Stop does and saved with
`stopped: true` (waits up to 3 s), the side chat is stopped, the telemetry sampler is joined and
nvidia-smi ended and joined, then `shutdown: stopped N replies (…), side chat …, telemetry …,
took N ms` is logged. Ollama and windows Observatory opened (browser, Explorer) are left alone.
`exit requested (code N)` is logged on `ExitRequested`. A panic before the log is open goes to
`%TEMP%\Observatory\logs\observatory.log`.

### Telemetry while hidden

While the main window is hidden or minimised (Windows reports both as a resize), the sampler and
nvidia-smi are stopped, not only the drawing; no `telemetry` events are sent. On show they
restart (a fresh CPU baseline, the GPU reads `starting` until its first line). The history has a
gap for that time (the charts already break the line at gaps). The self-tests keep sampling;
`OBSERVATORY_SELFTEST_HIDDEN_IDLE=1` pauses telemetry before the idle measurement and the
report's `idle.telemetry_paused` says so.

### Self-tests

Both self-tests (plain and chat) now use a temporary data folder, a temporary WebView profile
and the fake Ollama, and skip the single-instance plugin, so they never touch my data
and run while my app is open.

### UI rules (added)

- `js/startup.js` builds the error page and notices with `textContent` only; CSS classes
  `startup-*` in `app.css`.
- `js/settings/migrate.js` moves `observatory.usage.modelsDir` and `observatory.import.path`
  from localStorage into `modelsFolder` / `localDataFolder` once after the settings load
  (unless the settings already hold a value), then removes the old keys. Usage reads only the
  settings. `localDataFolder` stays so the settings shape does not change; since Polish C
  nothing reads that folder.
- Preview flags: `+startfatal`, `+startinuse`, `+startwarn`.

## Stage S3: data safety (added 2026-12-09)

Review stage S3 (my decisions D2, D3, D9–D13 in `docs/review/2026-12-09/decisions.md`). Rust:
`app/src-tauri/src/data/` (`layout`, `manifest`, `backup`, `restore`, `trash`, `picker`,
`safety`), store primitives in `crates/observatory-chats` (`ChatStore::with_chat_lock /
move_out / move_in / ids`, `UploadStore::with_lock / take_for_chat / put_back / has`). New crates: `sha2`
0.11.3 (D2) and `tauri-plugin-dialog` 2.9.0 (D3; brings `rfd` and `tauri-plugin-fs` as
libraries, the fs plugin is not registered).

### Commands (added)

| Command | Args | Returns | Errors |
|---|---|---|---|
| `backup_status` | none | `{ automaticBackups, pendingRestore: Pending \| null, trashDays, emptyConfirm }` | none |
| `backup_create` | none | `{ cancelled: true }` or `{ folder, name, counts, excluded, skipped, verified: true }` | folder refused, no space, write or verify failed (the `.partial` folder is removed) |
| `restore_check` | none | `{ cancelled: true }` or the dry-run report | the backup is refused, with the reason |
| `restore_stage` | `{ manifest }` (the check report's `manifestSha256`) | `Pending` | no check first, another report's hash, the backup changed since (its manifest hash differs, even if it is again a valid backup), a restore is half applied, no space |
| `restore_cancel` | none | `{ cancelled }` (whether one was staged) | a restore is half applied |
| `trash_list` | none | `{ items: Item[], days, folder }` | none |
| `trash_restore` | `{ id }` | `{ chatId }` | not in the trash; a chat with that id is here (never overwritten); a file would replace a different one |
| `trash_delete` | `{ id }` | `{ deleted: true }` | not in the trash |
| `trash_restore_all` | none | `{ restored, refused: ["title: reason"] }` | none |
| `trash_empty` | `{ confirm: "EMPTY TRASH" }` | `{ deleted }` | `Confirmation text missing` |
| `chat_export` (changed) | `{ id, format, text?, choose? }` | as before, or `{ cancelled: true }` | the chosen folder is refused |
| `chat_delete`, `chats_delete_all` (changed) | as before | as before (`chats_delete_all` adds `trashed: true`) | as before |

The page never sends a folder path for a backup, a restore or an export: the core opens the
system folder dialog (`FolderPicker` trait; `NativePicker` uses the dialog plugin's
`blocking_pick_folder` with the main window as parent; tests inject `FixedPicker`). The folder
chosen goes through `picker::check_chosen`: a local drive letter only (no UNC, `\\?\UNC`, device
or relative paths, no network drive), no `..`, no link or junction on any ancestor, never inside
the data folder (except the exports folder for an export and a folder inside `backups` for a
restore). Folders chosen this session may be opened with `open_folder`. Capabilities grant no
`dialog:` or `fs:` permission (a test checks this and that `build.rs`, `main.rs` and the
capabilities list the same commands).

`Pending` is `{ source, createdAt, stagedAt, files, bytes }`. `Item` is `{ id, chatId, title,
deletedAt, daysLeft, messages, uploads, bytes }`.

### Data manifest and migrations

`<data>/observatory-data.json`: `{ format: "observatory-data", stores: { chats, settings,
uploads, skills, trash }, writtenBy, migrations: [{ store, from, to, at, snapshot }] }`. At
start-up, under the data lock and before any store opens: a pending restore is applied first,
then `manifest::prepare`. Missing: written with this build's versions (all 1). Damaged: kept as
`observatory-data.damaged-<stamp>.json` and rewritten. A store newer than this build: a warning
notice and nothing is converted (each file keeps S1a's read-only guard). Older: a verified
snapshot (`backups/pre-migration-<stamp>`) is written, then a marker, then each migration (a pure
function per file, `Transform::Json` or `Text`; a LOCAL v1 file's own `version` may not change;
a file from a newer version is skipped), then the manifest. A failure, or a marker found at the
next start, puts every file of the touched stores back from the snapshot byte for byte. Chats
and upload descriptions in the trash migrate with their stores. No migration exists yet.

### Backups

A folder `Observatory-backup-YYYYMMDD-HHMMSS` (UTC; `-2`… when taken) holding `manifest.json`
(`{ format: "observatory-backup", formatVersion: 1, app, appVersion, createdAt, kind, stores,
counts, files: [{ path, bytes, sha256 }], excluded, skipped }`) and `data/…` laid out as the
data folder. Included by an allow-list (`layout::check_rel_path`): chats (and `chats/damaged`),
uploads (sent, unsent, orphans), settings (and set-aside copies), skills and the audit log, the
trash, the data manifest. Everything else (logs, exports, the lock file, temp files, backups,
the restore folder, and any future credential store) is left out by default. Each file is copied
under its store's lock (a chat under its chat lock, uploads, settings, skills, audit under
theirs), chats before uploads, with the trash held for the whole run; saves are atomic renames,
so every copy is a whole version. Written as `<name>.partial`, verified by re-reading every file
exactly as a restore checks it, then renamed. Automatic backups (`pre-migration`,
`pre-restore`) go to `<data>/backups`, the newest five of each kind kept.

`backup::check` refuses, with a plain reason: a link, a `.partial` folder, no or damaged
manifest, another format, a newer `formatVersion` or store version, a path outside the
allow-list (`..`, absolute, `\`, drive letters, UNC, device names, temp names), a path listed
twice, a bad checksum field, an oversized file, a link or junction inside, a file the manifest
does not list, a missing file, a size or SHA-256 mismatch, a chat whose inner id differs.

### Restore

`restore_check` runs the full check and compares with the data here (per store: in the backup,
here, unchanged, replaced, added, removed; chats replaced/added/removed with titles, 20 listed
each) and carries `manifestSha256`, the SHA-256 of the backup's manifest (which names every
file's hash). `restore_stage` takes that value back: it must be the last check's, the backup is
checked again and must still have that manifest, and so must the copy in `<data>/restore/staged`;
`restore/pending.json` records it and the start-up step refuses a staged copy that differs.
The check also lists `keptAside` (`{ total, items }`, 20 listed): files inside the folders a
restore replaces that are not Observatory's data (not on the allow-list, so in no backup).

At the next start: the staged copy is checked again, a `pre-restore` backup is written, a journal
(`phase: "applying"`) records which state entries existed, each is moved into `restore/rollback`,
the staged entries are moved in, and every file is re-hashed. Then the journal is rewritten as
`phase: "committed"` (the commit point); the `keptAside` files are moved from the rollback copy to
`restore/kept-<time>` (same relative paths); the rollback copy is removed (or, if that fails,
moved to `restore/rollback-leftover-<time>`); then the staging; the journal last. A failure
before the commit point rolls back at once; a crash before it leaves an `applying` journal and
the next start rolls back (idempotent) and says so. A crash after it leaves a `committed`
journal and the next start only finishes the tidying. A rollback folder found with no journal is
a leftover: before anything else (and before a new journal is written) it is moved to
`restore/rollback-leftover-<time>`, never deleted or reused, and start-up says so. The rollback
itself only removes the rollback folder when it is empty. Logs, exports and the lock file are
never touched.

### Trash

`<data>/trash/<24 hex>/`: `entry.json` (`{ format: "observatory-trash", version: 1, chatId,
title, deletedAt, messages, uploads: [id] }`), `uploads/` (the files sent in that chat) and
`chat.json` (the chat file, byte for byte), moved in that order; an entry without `chat.json` is
unfinished and is undone at start-up. Entries 30 days old are removed at start-up. Deleting a
chat waits (up to 3 s) for its stopped reply to save, so the trashed chat keeps the partial
reply; if the reply is still running after that, the delete is refused with a message saying so
and the chat stays. Restoring never overwrites: a chat id already here, or a different file with an upload's
name, refuses with the reason and the entry stays.

### Smart import (D11)

The import from LOCAL (my earlier app) was **removed in Polish C** (redundant and unused): its commands, report and rules are gone. Do not restore it. Chats it brought in are ordinary chats, including titles ending "(from
LOCAL)"; their `importedFrom` key is kept like any other unknown key. Old `pre-import`
automatic backups stay in the backups folder and can still be restored.

### UI rules (added)

- `settings/backup.js` ("Back up and restore") and `settings/trash.js` ("Trash"), text helpers
  in `settings/backupfmt.js`. Text nodes only, CSS in `tools.css`.
- "Empty trash…" needs `EMPTY TRASH` typed (the core checks it again); "Delete permanently…"
  asks first. Delete and Delete all chats now say the chats go to the trash for 30 days.
- Export dialog: "Save to" Observatory's exports folder (default) or "Choose a folder…".
- Preview flags: `+backedup`, `+restorechk`, `+restorebad`, `+pending`, `+trashempty`.

## Stage S2b: permission engine (added 2026-12-09)

Decisions D3, D3a and D17; review 03 R4/F4/R5/R6, 05 rec. 8. Rust in
`app/src-tauri/src/permissions/` (`model`, `engine`, `rules`, `confirm`, `grant`, `service`,
`bridge`). The engine is the only authority for tool execution: every tool call is decided in
Rust when it runs, against the current settings and the chat's current profile. The page shows
state and sends my choices; it never decides.

### Model

- Capabilities `read`, `write`, `execute`, `network`, each with a scope (`folder` path or
  `host`). Only `read` is available; the others exist (types, tests) and are always refused with
  their reason ("Web access isn't built yet…").
- Profiles: `chatOnly` (no tools; default for new chats), `chatWeb` (network), `coding` (read in
  the workspace folders = the old Developer mode), `codingWeb` (read + network). Profiles that
  need an unavailable capability are listed with `available: false` and a `reason`, and can't be
  chosen. No profile grants write or execute.
- Decision order (first match wins): not offered / lookup limit / unknown tool → deny; skill
  (`load_skill`) → allow; capability unavailable → deny; profile doesn't grant it → deny;
  outside the workspace → deny; saved deny rule → deny; saved ask rule → ask; chat approval or
  saved allow rule → allow; "Ask before each lookup" → ask; otherwise allow (rule `profile`).
- The chat's profile is **session state** in Rust, keyed by chat id (plus one for the next new
  chat, adopted when it is created). It is deliberately not stored in the chat file: imported,
  restored or hand-edited chats must never carry permissions. After a restart every chat starts
  from the default profile. Deleting a chat (to the trash) forgets its profile and approvals.

### Old settings (read-time mapping, no file change)

| Stored (LOCAL's keys) | Engine |
|---|---|
| `mode: "developer"` | default profile `coding` |
| `mode: "chat"`, missing or anything else | default profile `chatOnly` |
| `allowedFolders` | the workspace (only folders `check_folder_to_allow` accepts, re-checked at each call) |
| `askBeforeLookup: true` | the profile's fallback is ask (approvals and saved allow rules answer it) |
| `maxLookups` | the per-reply lookup limit (unchanged) |

Setting the default profile writes `mode` back (`coding` → `developer`, `chatOnly` → `chat`), so
LOCAL keeps reading the same file. The mapping is idempotent and changes no stored file, so it
is not a migration in S3's framework (`data/manifest.rs` exists to rewrite files; a migration
here would only take a snapshot for nothing). If a later version must store profiles in
settings, that is a settings-store migration there.

### Raising needs a native confirmation

A broader profile (chat or default), adding a folder (`dev_folder_add`), "Always for this
folder" and turning "Ask before each lookup" off are raises. Rust words a native dialog from the
exact action and scope (`RaiseAction::prompt`) and shows it with rfd, the library under
`tauri-plugin-dialog` (D3a), called directly (`NativeConfirmer`: a Windows task dialog over the
main window). Buttons, in order: "Cancel" (the task dialog's default, so Enter cancels) and the
action's own label. The answer is read from rfd's raw result: only `Custom(<action label>)` is
yes; Escape, the X button, Alt+F4, a dialog that failed to open (all rfd `Cancel`), `Ok`, `Yes`,
`No` and any other label are no. The plugin's own message dialog is not used: version 2.9.0
maps a dismissed `OkCancelCustom` dialog to the second button's label. One dialog at a time:
a raise while one is open is refused at once ("Another confirmation window is already open"),
never queued. Chat titles, paths and tool names in the text are on their own labelled lines and
cleaned (`dialog_text`: control characters and line breaks become spaces; bidi overrides,
isolates and marks and zero-width characters are removed; 260 characters at most; at most 20
items per list). After a yes, Rust issues a one-time token bound to that action and redeems it
once to apply the change, so a confirmation for one action can't apply another. The self-tests
(and services built without a window) use `NoDialog`, which refuses every raise. Lowering
applies at once. `settings_save` now refuses `mode: "developer"`
from chat and `askBeforeLookup` from true to false (use the commands below). The webview has no
`dialog:` permission.

### Commands (added)

All take `chatId: string | null` (null = the next new chat) and return the permission state.

| Command | Arguments | Notes |
|---|---|---|
| `permissions_get` | `chatId` | state only |
| `permission_set_profile` | `chatId`, `profile`, `target: "chat" \| "default"` | a raise shows the dialog; lowering a chat also ends its "Allow for this chat" approvals |
| `permission_set_ask` | `ask: bool`, `chatId` | off is a raise |
| `permission_rule_remove` | `rule` (as listed), `chatId` | lowering |
| `permission_rules_reset` | `chatId` | lowering |
| `chat_lookup_answer` (changed) | adds `scope: "once" \| "chat" \| "always"` (default once) | `always` needs exactly one folder and the dialog |

State: `{ profiles: [{id, label, summary, grants, available, reason}], defaultProfile,
chat: {id, profile, source, approvals: [{capability, tool, scope}]}, workspace: [path],
askFirst, rules: [{effect, capability, tool, scopeKind, scope, addedAt}],
confirm: {available, note}, settings }`.

Saved rules live in the settings key `permissionRules` (at most 100).

### Restores (review fixes)

- **Restore** (S3): the check's report has `permissions: { raises: [text], lowers: [text] }`,
  every difference in `mode`, `allowedFolders`, `askBeforeLookup` and `permissionRules` between
  the settings in use and the backup's (`permissions/restore.rs`). When there are raises,
  `restore_stage` shows the native confirmation listing them. Without a yes (declined, no
  dialog, another one open) the restore is still staged with `keepPermissions: true` in
  `pending.json` (and `permissionsNote` in the reply): at the next start, right after the
  commit point, the permission settings in use just before the restore are written back into
  the restored `settings.json`. Lowering needs no dialog.

### Manual folder actions (F12)

`dev_browse`, `dev_attach` and `dev_pdf_bytes` don't check the chat's profile, on purpose: they
are my "Attach from folders" actions, not model tools. No model output can call them;
the file goes into the composer as a normal attachment I see and send. They read only
inside the workspace folders, with the same checked, link-refusing reads as the tools.

### Stream and records (added)

- An asking lookup carries `scope: {profile, capability, folders, canAlways, rule}`.
- Each request round's record has `permissions: [{decision, rule, reason, profile, capability,
  scope, tool, lookupId?, answer?, limits, timedOut?}]` (only when non-empty; never file
  contents). `limits`: `{lookupsUsed, maxLookups, callsUsed, maxCalls, toolTimeoutSecs}`.
- The log gets one `permissions decision:` line per call (chat alias, tool, decision, rule,
  profile, number of scope folders, answer, timed_out); never paths or contents.
- Per-tool timeout 20 s (`TOOL_TIMEOUT`, cooperative cancel); a late lookup's output starts
  "Stopped: the lookup took longer than 20 seconds."

### Grants (type only)

`permissions/grant.rs`: a `Grant` can only be made by `root()` or by `narrow()` from a parent;
narrowing takes the stricter decision, keeps only scopes inside the parent's, the earlier expiry
and a call budget shared with every ancestor. Property tests over 3,000 random chains. Nothing
uses it yet (subagents are not built).

### UI rules (added)

- Chat header: an always-visible indicator (`perm-chip`) names the chat's profile and opens the
  profile picker (plain descriptions; unavailable profiles greyed out with their reason). It
  replaces the Chat / Developer switch. The folders bar shows when the chat's profile grants
  read (visibility only; Rust decides each call).
- Ask card: Deny, Allow once, Allow for this chat, Always for this folder (one folder only).
- Settings › Developer: "Profile for new chats" (four profiles), "Ask before each lookup" via
  `permission_set_ask`, "Saved permissions" (each with Remove, plus Reset all).
- "What was sent" lists each round's permission decisions.
- Modules: `chat/permfmt.js` (pure), `chat/permpicker.js`, `settings/permrules.js`.
- Preview flags: `+rules`, `+picker`, `+noconfirm`.

## Stage S5: context and inference reliability (added 2026-12-09)

Review stage S5 (decisions D15, D16, D21; evidence in `09-d14`). Rust: `crates/observatory-ollama`
(`provider.rs`, `chat.rs`, `error.rs`, `http.rs`), `app/src-tauri/src/chat/context.rs`,
`chat/service/compact.rs`, `src/events.rs`. No new crates. LOCAL v1 stays compatible: the only
new chat key is the additive `summaries`, and removing the last summary deletes the key again.

### Never truncate silently

- Every `/api/chat` body has `"truncate": false` (also the side chat and summaries). Ollama
  0.40.21 then answers a request that does not fit with HTTP 400 `{"error":"request (N tokens)
  exceeds the available context size (M tokens), try increasing it"}` instead of dropping the
  oldest messages.
- That answer (and Ollama's older "longer than the context length" wording, also as a stream
  error line) becomes `ErrorKind::ContextOverflow { needed, available }` with the message "This
  chat no longer fits the model's memory. It needs about N tokens and the model has room for M.
  Nothing was cut or lost: Ollama refused the request instead. …". It is never retried.
- Stream: the `error` event gains `overflow: { needed, available }` (absent otherwise). The
  stored reply gains `errorKind: "context_overflow"` and `errorDetail: { needed, available }`.
- Backstop: if the first request's `prompt_eval_count` is more than `truncation_gap_pct` (30, in
  `ContextPolicy`; 100 or more turns it off) below the pre-send estimate, the reply's stats get
  `possibleTruncation: { estimated, evaluated }` and its record gets `possibleTruncation`.

### Effective context

`provider::effective_context`: `options.num_ctx` (Settings or a model card) → the model's own
`num_ctx` (`/api/show` parameters) → `context_length` of the loaded model (`/api/ps`, asked only
when nothing above set it) → Ollama's default 4096. The trained length (`model_info
*.context_length`) is reported as `trained` and never used as the limit. Every reply's
`stats.contextLimit` is now set (it was null when nothing set `num_ctx`).

### Commands (added)

| Command | Args | Returns | Errors |
|---|---|---|---|
| `chat_estimate` | `{ chatId: string \| null, model, draft?, attachments?: uploadId[] }` | `{ model, estimate, summaries: Active[], excluded, messages, lastReply, warnPct }` | model unknown, chat not found, draft too long |
| `chat_summarise` | `{ chatId, firstId, lastId, model }` | `{ text, firstId, lastId, firstIndex, lastIndex, count, model, instructions, promptTokens, outputTokens, truncatedReply, effective }`; nothing saved | not whole turns, overlaps a summary, busy chat, stopped, overflow ("Pick fewer messages"), empty summary |
| `chat_summary_save` | `{ chatId, firstId, lastId, text, model }` | `{ summaries: stored[], active: Active[] }` | empty or over 20,000 characters, not whole turns, overlap, read-only chat |
| `chat_summary_remove` | `{ chatId, summaryId }` | `{ summaries, active }` | unknown summary, read-only chat |
| `diag_events` | `{ since?: seq }` | `{ events: [{ seq, at, kind, text }], dropped, capacity }` | none |

`estimate` is `{ tokens, chars, fixedTokens, parts: { system, tools, history, attachments,
summaries, draft, messages, images }, method: "calibrated" | "chars", charsPerToken, reserve,
effective, source: "option" | "model" | "loaded" | "default", trained, level: "ok" | "warn" |
"over" }`. Parts are characters. Tokens: characters ÷ `charsPerToken` (calibrated from the last
reply's `prompt_eval_count`, clamped 1–8, else 4) + 768 per image + 4 per message. `reserve`:
`num_predict` (at most half the context) else 1024 (at most a quarter). `level`: over when
tokens + reserve > effective, warn from `warnPct` (85). `chat_estimate` never sends to the model
and never writes the skills audit. `chat_summarise` claims the chat, so `chat_stop` cancels it.

### Summaries (derived context, D15)

Stored in the chat as `summaries: [{ id, firstId, lastId, ids: [...], text, model, createdAt,
chars }]`. A summary applies only while its `ids` are still in the chat, contiguous and in order,
and it overlaps no earlier one (else the originals are sent; the entry is kept). A range must
start at a user message and end at an assistant message. Requests send, in place of the covered
messages, one user message: `[Summary of earlier messages X–Y of this chat, written at the user's
request. The original messages are not included.]` followed by the text. Original messages are
never changed or deleted. `Active` is `{ id, firstIndex, lastIndex, firstId, lastId, count, model,
createdAt, chars, text }`. The record (`request.summaries`) keeps each applied summary; the
fingerprint covers the summary text, and `chat_request_body` marks covered messages `skipped: "not
sent: the summary of messages X–Y was sent instead"` with `summarised: id`. Undo
(`chat_summary_remove`) removes the entry, and the `summaries` key when it was the last: the
messages are identical to before, but the file is not byte-identical, because the save moves
`updatedAt` on like any change (the store is not changed for this).

### Retries (D16)

At most 3 attempts, waits 1 s, 2 s (4 s cap), only before the first byte of a reply and only
for: connection refused / not running, a timeout before the first byte, HTTP 503 and 429. A
first-byte timeout is retried at most once per turn (`MAX_TIMEOUT_RETRIES`): each one already
waited `first_byte_timeout` (120 s), so a reply that never starts fails after about 241 s, not
363 s; its notice reads "(2 of 2)". A connection reset or abort is an I/O error and is not
retried. A failed model load (500), a 400, and anything after content or a tool call are never
retried, so nothing is duplicated. Stream (snake_case like every chat event; a Rust test pins
the names): `{ type: "retry", attempt, max_attempts, wait_ms, message }` (e.g.
"Ollama is busy, retrying (2 of 3)…"); `error.retryable` is always false now. Each record round
gains `retries: [{ attempt, error (≤200 chars), waitedMs }]`. This replaces the earlier silent
10-retry loop.

### Provider (D21)

`InferenceProvider` (Send + Sync): `id`, `locality`, `health`, `list_models`, `model_details`,
`loaded_models`, `context_limits`, `build_request`, `chat_stream(body, cancel, config, on_event)
-> TurnOutcome`, `unload`. Errors are the typed `OllamaError`. `OllamaProvider::new` (the only
implementation) goes through `provider::checked`, which refuses `Locality::Cloud`. The chat
service holds `Arc<dyn InferenceProvider>` and asks everything of the model through it: health,
models, details, effective context, the request body, the reply stream and summaries. Tools,
permissions, skills and storage stay outside it. Settings (model checks, loaded models, unload)
and the Skills page (one model's details) keep the plain loopback client: model management, not
inference. "What was sent" rebuilds bodies offline with `build_chat_request`, the same builder
`OllamaProvider::build_request` uses. The side chat holds one too (`SideChatService::new` still takes the loopback `OllamaClient`
and wraps it, as the chat service does): model details, the request body and the stream go
through the trait. Request bodies are Ollama wire JSON.

### Event log

`src/events.rs`: an in-memory ring (500, this run only) of `model_load` (load ≥ 1 s),
`model_unload`, `retry`, `error`, `context_overflow`, `possible_truncation`, `compaction`,
`cancellation`, `permission_decision` (S2b's engine decided a tool call: "Denied read_file under
the chatOnly profile (rule)"; a tool name that is not plain letters, digits and `_` up to 40
characters is shown as "a tool with an unusual name"; never the call's arguments, paths or
results). Texts are fixed wording, model names and counts; never message content, paths or
an error's own text. New kinds: add a variant and call `record`.

### UI rules (added)

- `chat/stream.js`: `retry` sets the notice (with Cancel in `LiveReply`); `error.overflow` sets
  `errorKind`/`errorDetail` on the live message.
- `chat/view.js`: an overflow error shows "Summarise older messages…", "Start a new chat with a
  summary" and "Increase context in Settings" (Settings › Generation › Context window, which has
  the memory fit check); a failed or interrupted last reply shows "Retry" (regenerate: the
  question is not added again); "Possible truncation" tag; summarised messages are dimmed under
  a line "Summary of messages X–Y is sent instead…" with View summary and Undo.
- `chat/meter.js` + `estimatefmt.js`: the meter shows `~used / effective` from `chat_estimate`
  (debounced 350 ms; falls back to real counts), the dialog shows the parts, source, trained
  length, summaries (View/Undo) and excluded messages. Banner from `warn`; at `over` Send is held
  back with the three actions and "Send anyway" (Ollama then refuses; nothing is cut).
- `chat/compact.js` + `compactfmt.js`: the summary dialog (range, write, Stop, edit, save; or put
  it in a new chat's message box).
- "What was sent": a Context section (estimate vs Ollama's count), summaries sent, retries per
  request, a timeline labelled measured / estimated, and the possible-truncation note.
- Monitor › "Recent events" (`pages/eventscard.js`, `eventsfmt.js`): polls `diag_events` every
  3 s only while the Monitor is shown, filter by kind.
- Preview flags: `+retry`, `+retrywait`, `+overflow`, `+over`, `+summarised`, `+summarise`.
- Chat self-test (`js/selftest-context.js`, `diag/selftest_context.rs`): a visible retry then
  the reply; summarise, edit, save, a follow-up that sends the summary, Undo; an oversized
  message held back, sent anyway, refused by the fake exactly as Ollama does, shown with its
  three actions.

## Stage S6a: performance and history (added 2026-12-09)

Review stage S6a (report 04 F2/R2 and the branching item). Rust: `crates/observatory-chats`
(`index.rs`, `branches.rs`, `store.rs`), `app/src-tauri/src/chat/service/mod.rs`.
No new crates. LOCAL v1 stays compatible: the only new chat key is the
additive `branches`, absent unless a chat has versions.

### Chat index

`<data>/chat-index.json` holds each chat's list row with the size and modified time of the file
it came from. `chats_list` reads the folder's names, sizes and times and re-reads only files
that changed, are new, or changed less than 2 s before their entry was made. The index is a
cache, never the source of truth: it is written atomically, checked by a checksum and rebuilt
when missing, damaged, stale or from a newer version (a newer version's index is never
overwritten). It is saved at most every 30 s from a list, and at exit. Results and errors of
`chats_list` are unchanged. A search that a newer search overtakes returns an empty list (the
page ignores it, as it already ignored stale answers).

### Versions (branching)

- `messages` is always the conversation shown (the active path). Versions not shown are stored
  under `branches: [{ parent: <id of the message before> | null, message: {…} }]`. No versions
  means no key, so older chats read and save byte for byte as before. LOCAL keeps unknown keys
  and sees the active path. `chat_get` and the stream events never include `branches`.
- `chat_edit` (unchanged args) now accepts any user message in `messages`, not just the last.
  The message and everything after it become a version; the edited message and its new reply
  follow. Errors: `EDIT_GONE` "That message is no longer in this chat", `ONLY_YOURS` "Only your
  own messages can be edited", plus the existing busy and read-only errors.
- `chat_regenerate` keeps the replaced reply as a version instead of deleting it.
- Versions of one message share its parent and are ordered oldest first by `createdAt` (then id).
- Summaries apply only while all the messages they cover are on the active path, contiguous
  and in order (the S5 rule). A summary over a part that was switched away is kept but not sent.
- Request records and "What was sent" describe the active path at the time of the request.
- The trash, restore and backups move whole files, so versions go with them.

| Command | Args | Returns | Errors |
|---|---|---|---|
| `chat_version_switch` | `{ chatId, messageId }` (`messageId`: one of the `ids` in `versions`) | what `chat_get` returns | busy chat, read-only chat, chat not found, invalid or unknown message id, unreadable `branches` |

Switching moves the shown tail from that point into `branches`, then shows the chosen version
followed by its most recently shown continuation. `updatedAt` does not change, so the chat keeps
its place in the list.

`versions` is added to the `chat_get` reply and to the `start` and `saved` events:
`{ <message id>: { index, count, ids } }` for each shown message that has other versions
(`index` is 1-based; `ids` are every version's id, oldest first). It is `{}` when none.
It may also hold `end: { after: <last shown id> | null, ids }`: versions kept after the last
message shown (a regenerate that never produced a reply). The page offers "Show the earlier
reply", which calls `chat_version_switch` with the newest of `ids`.

`chat_get` adds `versionsNotice` (one sentence) when the chat's `branches` value is not a list,
or was set aside: the next edit, regenerate or switch moves such a value untouched to
`branchesDamaged` (`branchesDamaged2`, … if taken) and carries on, so the chat is never locked.

Every save of a chat is refused, with nothing written, when the file would pass the 32 MiB read
limit: "This chat is too large to keep more versions: it would be N MB, over the 32 MB limit for
one chat. Start a new chat to carry on. Nothing in this chat was changed." ("…to save more…"
without versions). Send, edit, regenerate and a reply's save report it like any save error.

### UI rules (added)

- `chat/list.js` + `virtualfmt.js`: the chat list draws only the rows near the view (spacers
  stand in for the rest). Each group is `role="list"`, each chat `role="listitem"` with
  `aria-setsize`/`aria-posinset`. One tab stop; Arrow, Home, End, PageUp and PageDown move between
  chats, F2 renames, Delete moves to the trash. Scroll position and focus survive a re-render.
  `#chat-list` carries `data-total` (the number of chats listed).
- `chat/view.js` + `msgwindow.js`: a chat with more than 60 messages draws only the messages
  within 1600 px of the view; the others are `article.msg.is-stub` placeholders (same height,
  same `data-read-files` mark, an `aria-label` such as "Message 12, from you, not loaded yet. Move
  here to load it." and `tabindex=-1`), drawn in full as they come near or when focused.
- `chat/find.js` + `findfmt.js`: find counts matches in placeholders from the stored text (the
  same pieces the drawn message would have) and draws a placeholder when its match is reached.
- `chat/view.js` + `versionfmt.js`: a message with versions shows a `‹ 2 / 3 ›` control
  (`role="group"`, named "Version 2 of 3"); Edit appears on every one of your messages when idle.
- Announcements go through S6b's `announce` (polite, keyed): "Showing version 2 of 3." after a
  switch (`chat-version`), the search count once per new search (`chat-search`), and the find
  counter when you type or step (`chat-find`; quiet re-counts are not spoken).
- Chat error cards show `plainError(msg.error)`, with S6b's "Show details" for a cut error.
- Preview: the mock's `chat_edit` and `chat_regenerate` keep versions, and it answers
  `chat_version_switch`.
- Chat self-test (`js/selftest-history.js`, `diag/selftest_history.rs`): 124 chats and an
  80-turn chat; list roles and keys, windowing, find far up, regenerate, switch and edit.

## Stage S15: branching and replay (added 2026-12-24)

Builds on S6a's versions. The design, and what every feature does with branches, is in
[the design note](2026-12-24-branching-and-replay.md). No new crates. The chat file format and
its version number are unchanged.

| Command | Args | Returns | Errors |
|---|---|---|---|
| `chat_branches` | `{ chatId, full?: bool }` | `{ rows: [{ id, parent, depth, index, count, shown, role, text, at, messages, changes }] }`, parents before children. `id` is the row's first message, `parent` an index into `rows` or null, `changes` the file changes not undone. With `full`, `content` holds the row's messages | invalid id, chat not found |
| `chat_branch_show` | `{ chatId, messageId }` (any message of the chat) | what `chat_get` returns, and `permissionsNote` | as `chat_version_switch` |
| `chat_branch_files` | `{ chatId }` | `{ replies: [{ messageId, question, at, files: [{ path, to, kind }], canUndo, reason }], more, commands, pluginCalls, commandReplies }`: what replies that are not shown left on disk, newest first (50 at most, `more` counts the rest); `pluginCalls` counts plug-in calls (D20) not marked as only reading or using the network; `commandReplies` are the ids of the replies that ran the `commands` or those calls. Changes nothing | invalid id, chat not found |
| `chat_replay` | `{ chatId, messageId }` | `{ message, undo: { state: "none" \| "ok" \| "gone" \| "damaged", steps, error? } }`. Reads only | invalid ids, chat not found, the reply is no longer in the chat |

Changed commands:

- `chat_regenerate` takes `messageId?: string`: the reply to try again. It and everything after it
  are kept as a version. Without it, the last question is answered again, as before.
- `chat_version_switch` and the `start` event of `chat_edit` and `chat_regenerate` may carry
  `permissionsNote`: what ended with the branch that was shown. "Allow for this chat" and Bypass
  always end. Showing a branch goes by its last reply: a stricter mode it ran in is saved again
  (Manual when it names none), and one without workspace tools makes the chat Chat Only. Neither
  the mode nor the profile is ever made wider.
- `chat_undo` accepts a reply that is not shown (refused while a reply is being written in the
  chat). A step is refused when a later change of a reply on another branch line, still on disk,
  touches the same path or a folder around or inside it.
- `chats_list` with a query also finds hidden versions; such a snippet starts with "In another
  version: ".
- `request.rounds[]` gains `textTo` and `thinkingTo`: how long the reply's text and thinking were
  (UTF-16 units) when that request ended. Written when the request offered tools or was not the
  first. Replies without them replay with their thinking shown once, at the start.

### UI rules (added)

- `chat/branchpanel.js` (`branchfmt.js`, `replayfmt.js`): one panel, in Side Chat's place, for the
  branch tree (`role="tree"`, arrow keys, Home, End, Enter) and Replay (a range input whose
  `aria-valuetext` names the step, Back and Next, the same keys). It calls only
  `chat_branches`, `chat_branch_files` and `chat_replay`, plus the page's own switch and Undo.
- The Branches button and the switcher are hidden while a chat has one version.
- `#chat-files-notice` names files another version left on disk, with that reply's Undo or the
  reason it is refused. Closing it lasts until there is something new to say. With commands only,
  it comes once for each reply in `commandReplies` (`localStorage`
  `observatory.branches.commandsSeen`, the newest 500 ids).
- After a refusal of `chat_edit` or `chat_regenerate` the page reads `chat_get` and shows what the
  file has if its messages differ.
- `wireReplyControls` (`chat/render.js`) makes the links and code buttons of drawn replies work, in the
  conversation, Side Chat and Replay.
- "Try again" (was "Regenerate") is on every reply that answers a question.
- The Markdown export dialog offers "Include other versions" when there are some.

## Stage S8a: setup and the Local AI control (added 2026-12-09)

Rust: `app/src-tauri/src/local_ai/` (`supervisor.rs`, `detect.rs`, `names.rs`, `service.rs`,
`bridge.rs`), `crates/observatory-ollama/src/pull.rs`, `crates/observatory-core/src/child.rs`
(`spawn_tree`). Page: `js/localai.js`, `js/setup/*`, `js/settings/localaicard.js`. No new crates.

### Commands (added)

| Command | Args | Returns |
|---|---|---|
| `local_ai_status` | — | `Status` (below), after asking `/api/version` (2 s limit) |
| `local_ai_start` | — | `Status` at once: `starting` while the waiter runs, `on` when Ollama already answers, `not-installed` or `failed` |
| `local_ai_stop` | — | `Status` after models are unloaded and what Observatory started has ended |
| `setup_check` | — | `{ ollama: { installed, path, foundBy: "install-folder"\|"path"\|null, running, version, owner }, models: { folder, source: "ollama-models"\|"default", drive: "C:"\|null, freeBytes }, otherApps: [names], canInstallOllama }` (S8b: `canInstallOllama` true in the app, plus `installingOllama`; see below) |
| `models_pull` | `name`, `expectedBytes?`, `onProgress: Channel` | `{ outcome: "completed"\|"cancelled", name }`; progress events `{ status, completed, total }` (bytes summed over layers, at most every 200 ms plus each new status) |
| `models_pull_cancel` | — | whether a download was running |

`Status`: `{ state: "off"|"starting"|"on"|"stopping"|"failed"|"not-installed", owner:
"observatory"|"outside"|null (only while on), cacheType, version, reason (failed: plain words), note (what
the last Off did), unloaded }`. Every change is also emitted as the `local-ai` event with the
same shape, once per change. `owner: "observatory"` only when the process Observatory started is
still running after Ollama answered (checked again one poll later); if it ended and another
Ollama answers, `owner: "outside"` with a note, and Off never stops that one.
`cacheType` reports the cache setting Observatory gave a running server at launch, or null.

The models folder (`setup_check` and the disk checks) is the one Ollama really downloads into:
`OLLAMA_MODELS` when it is an absolute path, else `<home>\.ollama\models`. Settings › Usage's
own models folder is not used: Observatory does not pass it to Ollama.

`ollama serve` started by Observatory writes its output to `logs/ollama-serve.log` (emptied at
each start, never exported with diagnostics), not to pipes, so an Ollama left running at exit
("Stop local AI when Observatory closes" off) keeps working after Observatory has gone. Its
warnings and errors (everything with verbose logging) are copied to `observatory.log` under the
D19 rules.

`models_pull` errors (plain words): the name refused by the whitelist (`local_ai/names.rs`:
`name[:tag]`, `namespace/name[:tag]` lowercase, or `hf.co/<user>/<repo>[:<quant>]`;
`huggingface.co/` becomes `hf.co/`; cloud names refused with their own sentence), not enough free
space (`expectedBytes` + 1 GB against the drive of the models folder, before Ollama is asked;
and for every download, also a pasted name, the size Ollama reports as soon as it reports it:
a download that won't fit is stopped and returns this error), another download still running,
or Ollama's own error ("Ollama could not download {name}: {msg}"). Ollama is asked nothing when
the name or a known size is refused.

### Settings keys (added)

- `localAi: { startOnOpen: false, stopOnClose: true }` (merged on save; unknown fields refused).
- `setup`: `"skip"` (never show the setup or its notice) or `{ state: "active"|"paused"|"done"|"skipped",
  step: <one of the 8 steps>, path: "recommended"|"custom", noticeDismissed: bool }`.
- `backupReminder: "off"|"weekly"|"monthly"` (default off).
- `lastBackupAt`: ISO time of the last "Back up now…", written by the core only (the page can't
  save it). It is written before the copy, so the backup holds the same settings.
- `interface.sideChat: "remember"|"open"|"closed"` (default remember).
- `startup_status` gains `first_run` (no `settings.json` and no chat files before this start).

### UI rules (added)

- Every outside address is in `js/setup/links.js` and opens through `open_external` only on a
  click; a test fails if another setup or Local AI file holds a web address.
- Downloads start only from a button that says who downloads what and how big ("Download: Ollama
  will download about 6.6 GB from ollama.com").
- The running download is shared state (`js/setup/pulls.js`): the top bar shows it with Cancel
  (`#pull-indicator`) whatever opened it, and the setup shows its progress and Cancel again when
  it is reopened.
- First model step: three cards (Light, Balanced in the middle and pre-selected as Recommended,
  Best; without an NVIDIA card the catalogue's three CPU picks), each short with a More
  disclosure (about, features, licence only where the model page states one, the page link), and
  one Download button for the selected card. Fits an 800×500 window without scrolling.
- Running the setup by hand while `setup` is `"skip"` keeps the skip unless it is finished.
- Raising the default profile to Coding goes through `permission_set_profile` (native
  confirmation); the setup never saves `mode` itself.
- The context meter is hidden until there is an estimate or a reply's real counts
  (`chat/context.js` `meterShown`).
- Chat self-test (`js/selftest-setup.js`, `diag/selftest.rs` `verify_setup`): the Local AI
  control shows on (the fake answers, started outside), the system check's rows, and a download
  of `selftest/tiny:1b` through the fake's `/api/pull` with its progress shown to the end.

## Stage S8b: installing Ollama, signature checks, updates (added 2026-12-09)

Rust: `crates/observatory-core/src/signature.rs` (WinVerifyTrust, offline: cached revocation
data only), `app/src-tauri/src/local_ai/install.rs` and `trust.rs`, the supervisor's start gate,
`app/src-tauri/src/updates/` (`service.rs`, `plugin.rs`, `bridge.rs`). Page: `js/updates.js`,
`js/updatesfmt.js`, `js/settings/updatescard.js`, the Ollama and Preferences steps of the setup,
`js/settings/localaicard.js`. New crate: `tauri-plugin-updater` 2.10.1 (Rust only: the page has
no `updater:*` permission and never calls the plugin).

### Commands (added)

| Command | Args | Returns |
|---|---|---|
| `ollama_install` | `onProgress: Channel` | `{ outcome: "installed"\|"not-installed"\|"cancelled", exitCode: number\|null, check }` (`check` is a fresh `setup_check`); progress `{ phase: "downloading", received, total\|null }` (at most every 200 ms), then `{ phase: "checking", received, total }`, then `{ phase: "installing" }` while Ollama's own installer window is open |
| `ollama_install_cancel` | — | whether a download was running (the part file is deleted) |
| `local_ai_allow_unsigned` | `allow: bool` | the app's settings. `true` is a raise: the native confirmation first ("Allow an unsigned Ollama?"), refused when declined or unavailable. `false` applies at once |
| `updates_status` | — | `UpdateStatus` (below) |
| `updates_check` | — | `UpdateStatus` after one check ("Check for updates now": works in every mode, also Off) |
| `updates_download` | `onProgress: Channel` | `UpdateStatus` (`ready`, or `available` after Cancel); progress `{ received, total\|null }` |
| `updates_cancel` | — | whether a download was running |
| `updates_install` | — | `UpdateStatus` `installing`; then Observatory shuts down in order and the installer runs in update mode (`/UPDATE`, passive), which starts Observatory again. Refused unless the state is `ready` |

`ollama_install` errors (plain words): already installed; another install running; not enough
free space (the size + 256 MiB); curl's failure ("ollama.com answered with an error (404)",
"couldn't connect", "the connection was cut"); the file is not a program; and the signature
refusal: "The downloaded Ollama installer was not run because it {has no signature | was changed
after it was signed | is signed by X, not by Ollama Inc.}. It was deleted…". The download is
`curl.exe` in the folder `GetSystemDirectoryW` names (not the `SystemRoot` variable), with
`-q` and an empty environment but `SystemRoot` (no CA bundle, proxy or `.curlrc` from
variables), HTTPS only, also for redirects, at most 4 GiB (curl's `--max-filesize` when the size
is announced, and Observatory stops it past the limit when it isn't), into `<data>\downloads\`
(never in a backup; removed with the rest of the data by the uninstaller's "Delete app data";
an installer left there by a crash is deleted at the next start); the installer is opened deny-write, checked (Authenticode, subject O and
CN both "Ollama Inc."; the issuer is not pinned), run from that same locked file for this
Windows user (no elevation, no silent switches), and deleted afterwards whatever happened.

`setup_check` gains `canInstallOllama` (true in the app, false in the self-tests) and
`installingOllama`.

**Local AI On (S8b):** before `ollama serve` starts, `ollama.exe` is opened deny-write and its
signature is checked; the handle is held until the program has started. Not signed by Ollama
Inc. → state `failed` with the reason ("Observatory didn't start Ollama because its ollama.exe
{has no signature | …}"). "Allow an unsigned Ollama" lets only the *unsigned* case through; a
wrong publisher or a changed file is refused whatever it says.

`UpdateStatus`: `{ state: "idle"|"checking"|"none"|"available"|"downloading"|"ready"|"installing"|"failed",
mode: "ask"|"download"|"off", disclosed: bool, current: "0.1.0", release: { version, notes,
date: RFC 3339|null } | null, received, total: number|null, reason: string|null, checkedAt:
ISO time|null, host: "github.com" }`. Every change is also emitted as the `updates` event with the
same shape. `failed` keeps `release` when the download or install failed, so it can be tried
again.

**No downgrades:** the plugin offers only a version above the running one (no
`version_comparator` is set), and `bundle.windows.allowDowngrades: false` makes every installer
refuse to go below the installed version in silent, passive and update mode (the bundler's
`ALLOWDOWNGRADES`), because the minisign signature covers the installer, not the version label
in `latest.json`. A manual, interactive install can still downgrade after uninstalling first.

**What a check sends** (from tauri-plugin-updater 2.10.1's code): one HTTPS `GET` of
`https://github.com/Zeadows/Observatory-releases/releases/latest/download/latest.json` (GitHub
redirects to a `*.githubusercontent.com` file server), headers `User-Agent: tauri-plugin-updater/2.10.1`
and `Accept: application/json`. The URL has no `{{current_version}}`, `{{target}}` or `{{arch}}`
placeholders, so neither the version nor the platform is sent. A download fetches the
installer URL from `latest.json` and checks its minisign signature against the public key in
`tauri.conf.json` (key ID `FED2AEFFE05C5DF1`) before anything is kept.

**When:** a few seconds after start-up, once, only when `updates.mode` is not `off` *and*
`updates.disclosed` is true (I have been shown what a check sends). `download` mode also
downloads what it finds; neither mode installs without "Restart and update". Off means no
request at all (test `off_makes_no_request_at_all`).

### Settings keys (added)

- `updates: { mode: "ask"|"download"|"off" (default "ask"), disclosed: bool (default false) }`
  (merged on save; unknown fields refused).
- `localAi.allowUnsigned` (default false). `settings_save` refuses `true` (the raise goes through
  `local_ai_allow_unsigned`); `false` saves normally. A restore treats it like the other
  permission settings: a backup with it on is a raise ("Allow an unsigned Ollama: off → on"),
  restored only after the native confirmation; otherwise the value in use is kept
  (`permissions/restore.rs`).

### UI rules (added)

- "Install Ollama for me" is shown only when `canInstallOllama` is true (or an install is
  running) and Ollama isn't installed; its label says what (OllamaSetup.exe), from where
  (ollama.com), the signature check and that its installer opens. The manual download link stays.
- Download and Restart and update open the release notes dialog first: the version, its date and
  the notes, as text (`<pre>`, never HTML), with the button that acts.
- The setup's Preferences step shows the update choice with what a check sends; showing it saves
  `disclosed: true`. Without the setup, a one-time notice says it (`#update-notice`), with OK and
  Change…. Choosing a mode in Settings also counts as told.
- Every setting has its default and Reset: the update mode (Check and ask) and Allow an unsigned
  Ollama (Off; its Reset uses `local_ai_allow_unsigned`).

## Stage S10: the Monitor while chatting, model facts on Generation (added 2026-12-10)

Rust: `app/src-tauri/src/monitor_window/` (`mod.rs` rules and saved state, `bridge.rs` the
window and commands), `lifecycle/mod.rs` (telemetry pause), `settings/service.rs`,
`crates/observatory-chats/src/settings.rs`. Capability: `capabilities/monitor-window.json`.
Page: `js/popout.js`, `js/monitorstrip.js`, `js/monitorstripfmt.js`, `js/monitorwindow.js`,
`js/genspeed.js`, `js/pages/loadedsource.js`, `js/settings/genfacts.js`,
`js/settings/genfactsfmt.js`. No new crates.

### Commands (added; main window, two also for the pop-out)

| Command | Args | Returns |
|---|---|---|
| `monitor_window_open` | — | `Status` (below). Opens the pop-out Monitor, or brings it forward when open |
| `monitor_window_status` | — | `Status` (also granted to the pop-out) |
| `monitor_window_set_on_top` | `on: bool` | `Status`; saved, and applied to an open pop-out (also granted to the pop-out) |
| `monitor_window_reset` | — | `Status`; "always on top" off, size and position forgotten, an open pop-out goes back to 480 × 640 in the middle of its screen |

`Status`: `{ open: bool, alwaysOnTop: bool, remembered: bool }` (`remembered`: a size or
position is saved). Every change is also emitted as the `monitor-window` event with the same
shape. Errors are plain words ("Couldn't open the pop-out Monitor. Try again; the log file has
the details."); the cause goes to the log under the D19 rules.

### The pop-out window

- Label `monitor`, page `index.html?view=monitor` (the same page and code as the main window;
  `?view=monitor` switches it to the compact Monitor), title "Observatory Monitor", 480 × 640 by
  default, at least 360 × 300. Built with the worker CSP hook (`worker_csp::apply`), drag and
  drop off, and the main window's data folder (so the theme and text size it caches match).
- Its own capability, `monitor-window.json`, for the window `monitor` only:
  `core:event:allow-listen`, `core:event:allow-unlisten`, `telemetry_snapshot`,
  `telemetry_history`, `models_loaded`, `log_ui_error`, `monitor_window_status`,
  `monitor_window_set_on_top`. Nothing else: it cannot emit events, unload a model, open windows
  or reach chats and settings. `default.json` still applies to `main` only. Test
  `the_pop_out_monitor_gets_only_its_own_small_capability`.
- Size and position are saved when it closes (from its last move and resize), and restored
  only when the saved place is still on a screen; otherwise it opens centred.
- Closing the main window closes the pop-out. The telemetry sampler runs while either window
  can be seen (unchanged when there is no pop-out).
- It can hear the app-wide events the main window hears (`telemetry`, `local-ai`, updates…);
  it shows only telemetry, loaded models and the speed.

### Events (added)

- `monitor-window`: `Status`, from the core on every change (open, close, on-top, reset).
- `monitor-speed`: from the main window to the pop-out only (`emitTo('monitor', …)`, covered by
  the main window's existing `core:event:default`): `{ model, tokensPerSec, live, exact, at }` or
  `null`. Sent when the speed changes (at most twice a second) and every 3 s while the pop-out
  is open. The pop-out ignores anything that isn't this shape.

### Settings keys (added)

- `interface.monitorStrip` (bool, default false): the Monitor strip on Chat. Saved by
  `settings_save` like the other interface switches.
- `monitorWindow: { alwaysOnTop: bool, x, y, width, height }` (numbers or null; core only):
  written by the commands above, never by `settings_save` (refused as an unknown key), cleaned on
  read (whole numbers, at most 100000).

### UI rules (added)

- The strip sits under the chat header, above the messages; it covers neither the messages nor
  the message box. It shows GPU use, VRAM used / total, the loaded model(s) (first name and +N;
  each one in the tooltip) and the reply speed: "≈ 38 tok/s" while a reply is written (counted
  from the streamed pieces), "42 tok/s last" after (Ollama's own figure when it gives one),
  "— tok/s" before any reply. Missing data is "—", never 0. It is a labelled group, not a live
  region, and nothing in it moves. It has Pop out and Hide buttons; Hide turns the setting off
  and says where to turn it back on. Also Ctrl+K: "Monitor: pop out into its own window" and
  "Monitor strip on Chat: show or hide".
- The strip uses the same telemetry event as the Monitor page (no second sampler) and the same
  `/api/ps` poll as the Loaded models card (`pages/loadedsource.js`: one poll every 5 s while
  anything that shows it is on screen and the window is visible).
- The pop-out shows the strip's model and speed, "Keep on top", Now, Loaded models (no Unload
  button) and the charts. It follows the main window's theme and text size through shared
  storage.
- Settings › Interface: "Monitor while chatting" card, with the strip switch (default Off, Reset)
  and the Pop-out Monitor row (Open / Bring to front, Keep on top, Reset to "Not on top, default
  size").
- Settings › Generation: under "Context window limit", a note on whether the value fits on the
  graphics card by Observatory's estimate (a plain warning past it), and "About <model>": the
  Model tab's facts, LOCAL's plan ceiling when there is one, "Fits on the graphics card
  (estimate)", and "How is this estimated?". The estimate is `chat/fit.js`'s: the model file,
  the context's memory (from the model's layers and heads, or a rough 128 KiB per token) and
  0.5 GiB of working room; "fits" within 90 % of the free memory (memory this model already
  holds counts as free). Without Ollama, a model, a GPU reading or the size, it says why instead
  of a number.

## Stage S12a: the UI shell (added 2026-12-10)

Rust: `app/src-tauri/src/window_frame.rs` (Windows only), `worker_csp.rs`
(`create_main_window`), `main.rs` (window events), `settings/service.rs`,
`crates/observatory-chats/src/settings.rs`. Capability: `capabilities/main-window-frame.json`.
Page: `js/titlebar.js`, `js/sidebar.js`, `js/statuschip.js`, `js/statuschipfmt.js`,
`js/appearance.js`, `css/shell.css`. No new commands and no new crates (`windows-sys` 0.61.2
was already in Cargo.lock).

### The main window (Windows)

- `decorations: false` on Windows only; Linux keeps its title bar. The page draws the window
  buttons and calls Tauri's window API (`getCurrentWindow().minimize / toggleMaximize / close /
  isMaximized / onResized`); dragging and double-click use `data-tauri-drag-region`.
- Capability `main-window-frame.json`: windows `["main"]`, platforms `["windows"]`, permissions
  `core:window:allow-minimize`, `core:window:allow-toggle-maximize`,
  `core:window:allow-internal-toggle-maximize`, `core:window:allow-close`,
  `core:window:allow-start-dragging`, `core:window:allow-is-maximized`. The pop-out Monitor gets
  none of them (test `only_the_main_window_may_work_its_own_window_buttons_and_only_on_windows`).
- Snap Layouts: a child window of the main window, class `ObservatorySnapMaxButton`, sits over
  the page's maximise button (46 × 40 CSS px, second from the right, scaled by the window's DPI)
  and answers `HTMAXBUTTON`. Its click maximises or restores the window natively.

### Events (added)

- `window-max-hover`: core → main window only (`emit_to("main", …)`), payload `"hover"`,
  `"press"` or `"none"`, when the mouse enters, presses or leaves the maximise button (the
  page can't see the mouse there). The page only changes the button's look; covered by the
  main window's existing `core:event:default`.

### Settings keys (changed / added)

- `interface.sideChat`: now `"closed"` (default) or `"open"`. The old `"remember"` (and anything
  else) reads as `"closed"`; opening or closing the side chat is remembered per window session
  in `sessionStorage` (`observatory.side.open`), no longer in `localStorage`.
- `interface.chatWidth` (added): `"comfortable"` (default) | `"wide"` | `"full"`; sets
  `html[data-chat-width]`, which sets `--chat-width` (780 px, 1100 px, 100 %, times the text
  scale). Label "Chat width"; refused values say "Chat width must be one of: comfortable, wide,
  full".

### UI rules (added)

- One status chip in the top bar is the only Local AI indicator. Its words come from
  `statuschipfmt.statusChipView`; its panel reuses the `localai.js` control for On/Off.
- With `interface.textSize` "default", the page sets an inline `--t-scale` from the window width
  (`interfacefmt.autoTextScale`: 1 up to 1600 px, 1.2 from 3200 px). Any other text size wins.
- The sidebar folded state is a per-machine convenience in `localStorage`
  (`observatory.sidebar.folded`), not a setting.
- Areas carry `data-area`; `js/appearance.js` `AREA_TOKENS` lists the design tokens each area
  uses (for S12b). New shell styles use tokens only.

## Stage S12b: personalisation (added 2026-12-10)

Rust: `app/src-tauri/src/settings/appearance.rs` (rules, profiles, files; tests in
`appearance_tests.rs`), `settings/service.rs`, `settings/bridge.rs`, `data/picker.rs`
(`pick_file`), `lifecycle/mod.rs` (safe mode), `crates/observatory-chats/src/settings.rs`.
Page: `js/settings/appearancefmt.js`, `appearanceapply.js`, `appearancetab.js`,
`profilestab.js`, `js/editmode.js`, `js/editmodefmt.js`, `css/tokens.css` (presets).
No new crates, no new JS libraries, no new capability or plugin permission for the page (the
file dialogs open in Rust through the existing `tauri-plugin-dialog`, as the folder pickers do).
The Rust checks are the source of truth; the page's checks only give early feedback.

### Commands (added; `default.json` `allow-…` for each, main window only)

- `appearance_profiles()` → `{ builtIn: [{ id, name, description, tip, settings, builtIn: true }] }`.
  Built-ins: `standard`, `beginner`, `coder`, `writer`, `low-power`. `tip` is advice a
  profile can't set itself (Low power: use a small model).
- `appearance_profile_preview(profile)` → `{ name, tip, changes: [{ key, label, from, to }], undo }`.
  `profile` is `{ builtIn: "<id>" }` or a saved profile `{ name, description, settings }`
  (checked as an import is). Nothing is saved.
- `appearance_profile_apply(profile)` → `{ settings, changes, undo }`. Saves only what changes,
  through `settings_save`'s own checks. `undo` is a partial `settings_save` that puts back
  exactly what it changed (one step).
- `appearance_export(kind, item)`: `kind` `"theme"` | `"profile"`. Rust opens the folder dialog
  (purpose Export, the chosen-folder checks), writes `<name>-<date>.observatory-<kind>.json`,
  never overwriting (adds `-2`, `-3`, …). → `{ cancelled: true }` or `{ path, folder, name }`.
- `appearance_import(kind)`: Rust opens a file dialog (filter `*.json`), reads the chosen file
  (no links, size cap: theme 32 KB, profile 64 KB) and checks it. Nothing is saved: the page
  shows it and saves through `settings_save` after you confirm. → `{ cancelled: true }` or
  `{ kind, item, warnings }` (`warnings`: readability lines for a theme; they never block).

### Files

`{ "observatory": "theme" | "profile", "version": 1, ...item }`. Theme item:
`{ name, base, tokens }`; profile item: `{ name, description, settings }`. Unknown keys are
refused; names are plain text, at most 60 characters, unique (case-insensitive), and a profile
can't take a built-in's name.

### Settings keys (added / changed)

- `theme`: now `"system"` | `"dark"` | `"light"` | `"midnight"` | `"high-contrast"` | `"warm"`
  (presets in `tokens.css`, each AA, all in `contrast.test.js`). Windows' contrast themes still
  win (`forced-colors`).
- `interface` choices (added): `fontFamily` (`default`, `system`, `arial`, `verdana`,
  `tahoma`, `georgia`, `mono`), `lineSpacing` (`compact`, `default`, `relaxed`),
  `sidebarSide` (`left`, `right`), `sidebarStart` (`remember`, `open`, `folded`), `statusChip`
  (`right`, `left`), `stripPlace` (`top`, `bottom`), `motion` (`system`, `reduced`).
  Switches (added, default `true`): `chipAttach`, `chipThinking`, `chipContext`, `chipModel`,
  `chipSideChat`, and `chipKnowledge` (S16; it still shows in a chat where Knowledge is on). The
  permission chip can't be hidden.
- `appearance` (added): `{ tokens, themeName, customCss, customCssOn, themes, profiles }`,
  cleaned on every read (a bad part falls back to its default) and merged on save.
  - `tokens`: only the names in `appearance.rs` `TOKENS` (= `js/appearance.js` `TOKEN_SPECS`,
    pinned by a test); colours only `#rgb`, `#rrggbb` or `rgb(r, g, b)`; sizes are numbers of
    px inside each token's bounds. Never `url(`, `var(` or any expression.
  - `customCss`: at most 64 KB; refused if it holds `@import`, `url(`, `image(`,
    `image-set(`, `src(`, `expression(`, `-moz-binding`, `behavior` or `@namespace` (checked
    after CSS escapes and comments are undone). Clearing it turns `customCssOn` off.
  - `themes`, `profiles`: at most 24 each. A profile's `settings` holds only `theme`,
    `showReasoning`, `interface` and `appearance.tokens`; `mode`, `allowedFolders`,
    `maxLookups`, `askBeforeLookup`, `localAi`, `updates`, `model` and `systemPrompt` are
    refused (profiles never touch permissions, Developer mode, the model or your instructions).

### Start-up

- `startup_status.safe_mode` (added): `true` when Shift was held as Observatory started
  (Windows, `GetAsyncKeyState(VK_SHIFT)`) or it was started with `--safe-mode` (any
  platform). The page then applies neither custom colours nor custom CSS and shows a banner
  ("Turn custom CSS off" saves `customCssOn: false`; "Keep for this session").

### UI rules (added)

- Custom CSS goes on the page only as a constructed stylesheet (`new CSSStyleSheet()`,
  `replaceSync`, `document.adoptedStyleSheets`); the CSP stays `style-src 'self'` with no
  `'unsafe-inline'`. A `<style>` element would be blocked; the constructed sheet also drops any
  `@import` itself. Custom tokens go through `document.documentElement.style.setProperty`.
- Never innerHTML; every name and file value is set as text.
- Data attributes on `<html>`: `data-font`, `data-line-spacing`, `data-motion`,
  `data-sidebar-side`, `data-status-chip`, `data-strip-place`, `data-chips-hidden`.
  `observatory.sidebar.start` in `localStorage` mirrors `sidebarStart` for the first paint.

## Stage H2: write, edit and undo (added 2026-12-10)

Developer mode can now change files in the allowed folders, after approval, and every change
can be undone. Branch `h2-edits`.

### Tools (offered only in Developer mode with a profile that grants Write)

- `write_file {path, content}`: creates a file, or replaces a whole existing file (always
  asked, rule `alwaysConfirm`).
- `edit_file {path, old_text, new_text}`: replaces `old_text` once. Exact match first, then a
  fallback that ignores spaces at line ends and indentation. Not found, or found more than
  once, is a plain error for the model with nothing changed.
- `create_folder {path}`; `move {from, to}` (never replaces anything); `delete {path}` (files
  and empty folders only). Move and delete are always asked.
- `allowed_tools(mode, skills, edits)` and `assert_request_allowed(mode, req, skills, edits)`
  refuse write tool names unless the mode is Developer and the profile grants Write. Chat Only
  never sees them.
- Budget: at most 20 change calls per reply (`MAX_CHANGES_PER_REPLY`, refused and failed ones
  count), separate from the lookup budget. When lookups run out first, the read tools close and
  the model is told it may still make the changes left. Change arguments may be up to 3 times
  the read limit.

### Commands

- `chat_undo { chatId, messageId, step: number | null }` puts back the changes of one reply:
  `step` alone, or all of them (newest first) when null. Returns `{ undone: [step...],
  refused: [{ step, reason }], steps, message }` and updates the stored message (the lookups'
  `change.undone` / `change.undoneSteps`). Refused while a reply is running (page side), when
  everything was already undone, and per step when the file changed since (SHA-256 differs),
  is gone, a later step touched it, or it is outside the workspace folders now. Not decided by
  the permission engine (it is my action).
- `permission_set_edit_approval { approval, chatId? }` saves `editApproval`; a looser value
  needs the same confirm as other permission raises (refused through `settings_save`).

### Settings

- `editApproval` (permissions): `"askEach"` (default) | `"oncePerTask"` | `"allowInFolder"`;
  `settings_save` refuses other values and a stored bad value reads as the default. Rules in the verdict: `askEachEdit`, `askOnce`,
  `taskApproval` (after "Allow changes for this reply"), `editsAllowed`, `alwaysConfirm`
  (move, delete, replacing a whole file). Chat approvals, "Always for this folder" and saved
  allow rules never cover a change; a saved deny does. A profile's grant never allows Write
  by itself.

### Events and stored fields

- `asking.scope` gains `kind` (`"lookup"` | `"change"`), `canTask` (change under rule `askOnce`) and
  `canChat` (false for a change); `canAlways` is false for a change. The asking lookup carries
  `change` (below), so the card shows the diff before anything is written. Answer `task` is
  only valid for a change under rule `askOnce`.
- `lookup.change`: `{ kind, path, to, overwrite, newFolders, diff: { text, added, removed,
  truncated }, note, applied, steps: [{ task, step, tool, kind, path, to, beforeHash,
  afterHash, snapshot, at, undone }], undone?, undoneSteps? }`. The diff is a unified diff with
  3 lines of context, at most 400 lines, without `---`/`+++` header lines.
- Request record: each change call's result has `change` (diff cut at 8000 characters), and
  the `tools` block gains `changesUsed` and `changesMax`.
- Checkpoints: `<data>/checkpoints/<message id>/task.json` and `<n>.before`, never inside a
  project. Capped at 256 MB and 300 replies; oldest pruned first.

### UI rules (added)

- The diff is drawn by `chat/difffmt.js` (pure) and `chat/diffview.js` with text nodes only;
  no diff library, no innerHTML, CSP unchanged.
- The ask card for a change says nothing is changed until it is allowed, and shows the diff.
  A change chip opens the change dialog (facts, checkpoint, diff, output, Undo). The reply's
  Changes block has Undo / Undo all and one collapsed row per change (A/M/D/R letter, name,
  folder, +/− counts, "Large diff" past 200 lines or when cut; opening it shows the diff). Undo dispatches `observatory:undo` on `document`; the chat
  page calls `chat_undo` and shows the result as a toast.
- What was sent lists change calls and can show each change's diff.

## Stage H3: run commands (added 2026-12-10)

### Tool and approval

- `run_command { program, args, cwd }` takes an executable name from PATH, a JSON list of
  argument strings, and a working folder. Offered in Developer mode with the Coding profile.
  Use `.` for the project root. The runner uses an absolute PATH entry, with no implicit shell.
  It keeps the entry name for tools that dispatch by that name, such as Rustup's `cargo` shim,
  and checks its resolved target again before launch. On Windows it runs native `.exe` programs.
  Rust resolves the starting folder with the file tools' rules,
  opens and checks its handle, and checks the folder again immediately before spawn. The check
  governs where the program starts. Programs can access other files with the account's permissions.
- Commands ask by default. The ask card shows the executable, its target if different, arguments, working folder,
  project and environment names. It accepts Deny or Allow once. Saved deny and ask rules take
  precedence. Session approvals and saved lookup or edit approvals cannot authorize a command.
- `permission_command_rules { expected, rules }` updates the Settings › Developer allow-list.
  Each rule has `project`, `executable`, and `argPrefix`. Matching uses the selected workspace
  root, the absolute PATH entry and a prefix of whole arguments. Additional arguments are
  permitted. Shell commands and recognized Python and Node inline code switches still ask.
  The command runs the executable currently at that path. Adding or editing one rule
  requires native confirmation. Removing rules or clearing the list takes effect immediately.
  Backup restore treats adding a rule as a permission raise.

### Execution and limits

- Windows starts the process suspended, assigns it to a kill-on-close Job Object, then resumes
  it. Linux starts the program in a session of its own (so it has no terminal) and kills that
  session's process group. Observatory cleans up on exit, timeout
  or Stop, and reaps the immediate child. Deliberately detached Linux descendants can leave the
  group. Stop ends the command and the current reply.
- The child starts with an empty environment populated from a fixed list of toolchain, path,
  locale, home and temp variables, offline Cargo, and proxies pointing at an unused loopback
  address. The record's `environment` has the names set for every command. It
  leaves out the ones the Linux limits change (`sandbox.redirected`) and the extra settings of
  Observatory's read-only Git. Programs can look up configuration
  files on their own and can ignore proxy settings.
- **What the system limits** (`dev/commands/sandbox.rs`, 2026-12-24). Windows: nothing; a command
  can change other files and reach the network. Linux: Landlock refuses every change outside the
  workspace folders and Observatory's `sandbox` folder, and seccomp (x86-64 and ARM64) refuses
  every socket but a Unix one, io_uring, namespaces and the kernel's key storage. Unless
  `commandLimits.blockServices` is on, a command can still ask a running program to act for it
  over a Unix socket (below Landlock ABI 9). There is no approval that opens the network. A kernel
  without Landlock runs the command without that limit; a kernel that has it but can't apply it
  runs nothing (`status: "failed"`, `launched: false`). Read-only Git may change nothing and
  connect to nothing. The workspace folders are compared again under the launch lock, in every
  mode; if one has gone the command is `refused`.
  Details: `docs/architecture/2026-12-24-linux-command-sandbox.md`.
- **`command.sandbox`** is in the record of every command that started. One that was refused or
  failed to start has none, and neither do records from before; the page then shows nothing.

  | Field | Value |
  |---|---|
  | `writesLimited` | whether the system held the command's changes to folders |
  | `writable` | the workspace folders it could change: `"."` for the project (its path is `project`), and names, not paths, for the others; `[]` with `writesLimited: true` means none |
  | `ownFolders` | `"temp"` (its temporary files) and `"cache"` (kept for commands with the same folders), never a path |
  | `sharedFolders` | `/dev/shm`, where it may make plain files that every program can see |
  | `skipped` | `[{ folder, reason }]`: workspace folders left out (gone, or now a link), by name |
  | `readsLimited` | always `false` for now |
  | `network` | `"kernel"` (refused by the system) or `"settings"` (only proxies and offline settings, which a program can ignore) |
  | `gaps` | what the system can't stop: `"emptyFiles"` (below ABI 3), `"devices"` (5), `"processes"` (6), `"services"` (9, or `blockServices`) |
  | `alsoBlocked` | side effects: `"localServers"`, `"namespaces"`, `"services"` (local connections), `"moves"` (ABI 1) |
  | `redirected` | names of the settings changed for the limits |
  | `mechanism` | for example `"Landlock ABI 4 + seccomp"`, `"seccomp"` or `null` |
  | `reason` | one sentence when `writesLimited` is `false`, else `null` |
  | `hint` | only when it ended with an error and something was limited: the sentence the model got too, that the limits may be why |

  A chat exported as JSON has all of this, with the paths in `project`, `cwd` and `executable`.
- `startup_status.commandAccess { text, changesLimited, networkBlocked, canEmpty, services }`: what commands can reach on
  this PC, worked out in Rust, for the warnings before one runs.
- `command_caches_clear` deletes the Linux caches: `{ cleared }`, `false` when a running command
  delays it. `usage_get` has their size as `folders.commandCaches` (`null` elsewhere).
- `settings_save { commandLimits }` validates whole numbers in Rust, or accepts `null` to reset.
  `blockServices` is `true` or `false` (the default) and has an effect only on Linux.
  `seconds` defaults to 120 (maximum 300), `outputBytes` to 8192 (maximum 10240), and
  `perReply` to 5 (maximum 8). The command budget is separate from reads and edits. Capture
  keeps the end of both output streams under the combined byte limit.

### Events, reply and request record

- Commands use the existing `lookup` stream with `scope.kind: "command"` for approval, then
  `running` and `done` or `refused`. Command steps have a `command` object with the program,
  executable, arguments, project, working folder, environment names, status, duration, exit
  code, output streams, truncation and what the system limited (`sandbox`). The reply groups these steps in a collapsed row.
- Each command's permission decision and result preview are in the request round, and
  `request.commands` keeps the full capped output for commands in the reply budget. What was
  sent opens the command details. The model receives the exit code and up to 2,400 UTF-16
  units of diagnostic and recent output across stderr and stdout, plus labels and a marker
  when output was shortened. A lone stream gets the entire excerpt budget. Developer
  guidance tells the model to run the project's tests after editing, fix failures, and rerun.

## Stage H4 · agent loop, permissions and effort

A Coding reply inspects and acts through the existing typed tools. It records the tool calls,
their permission decisions, any visible plan, and the checks it attempted. Stop cancels the
pending approval, generation or running command. It also prevents a prepared change from
starting and stops the remaining calls in a batch. An effort cap counts attempted calls
that are refused or corrected. The saved assistant message and request record carry the
agent summary, with the initial mode, effective bundle, duration, counts, stop reason, plan,
verification records and any detected source suggestions. The stop reason distinguishes
step and tool budget limits, repeated calls, exhausted corrections and a token cutoff from
completion. Repeated calls to an unavailable tool end with a request for a final answer.

Stage 5e adds `verified`, `partial`, `notVerified` and `outOfSteps` to `agent.stop`.
The reply and the saved request include `agent.testStatus` when Coding changes files or
attempts a recognised test. Its values are `verified`, `failed`, `partial` and
`notVerified`. The latest test after the last applied change counts. A successful run
that selects a subset or reports skipped tests is partial. When tests did not fully
pass, `agent.statusLine` gives the host's explanation, also streamed and saved at the
end of the reply. The transport's finish event keeps its existing meaning. Older
records still use the same stop reasons and the page can infer their check state.

Tool definitions stay the same when the loop reaches a budget, review or final answer.
The host refuses calls when a budget runs out or it requests a final answer. Revocation
can remove tools and still applies at the moment a call would run. An assistant tool
message can include up to 1,500 UTF-16 units of visible text from that round.

### Permission mode

- `permission_set_mode { chatId, mode, default }` selects Manual, Accept edits, Plan, Auto
  or Bypass. The composer lists these in order with shortcuts 1 to 5 in the picker.
  Manual is the default. An existing preference to allow edits in workspace folders
  migrates to Accept edits. Non-Bypass overrides are stored by chat ID. Use default removes
  a chat override. Reset in Settings restores Manual.
  Bypass is memory-only and saves Manual as the
  chat's restart mode. Rust confirms each activation. It warns that commands can reach
  outside files and the network. Chat Only still gates workspace tools.
- Manual asks for changes, with the existing once-per-reply option. Manual and Accept
  edits use explicit saved command approvals. Accept edits applies structured changes
  with checkpoints. Auto asks before folder deletions and moves that are broad or exceed
  the file-count bound. All modes check descendants before a folder move and refuse moves
  containing protected or redirected items, including hard links.
- Plan allows structured reads and restricted Git templates in eligible repositories.
  It blocks changes and other commands. Approve plan chooses Manual or Accept edits and
  starts a continuation in the same chat. The page claims the continuation before saving
  the mode and disables the composer while approval is pending. A read-only chat or a
  reply cut off by the token limit cannot be approved.
- Auto asks about a recognised test or build unless the canonical project directory and
  runner are trusted. The runner's manifest must be at the working directory to save
  trust. Existing directory-only grants apply to projects at that directory.
  `trustProject` is a distinct response on that command card. The Settings list revokes
  trust with `permission_revoke_test_trust { project }`. A saved deny and the command
  floor take precedence. Inline code requires a fresh approval in Manual, Accept edits
  and Auto, is blocked in Plan, and is eligible in Bypass.
- Automatic command decisions require a trusted resolved launcher where a built-in rule
  applies. Git projection disables external helpers and uses bounded metadata checks and
  literal path filters. Linked worktrees, hard-linked files and repositories with unsupported
  configuration fail that preflight. The command floor blocks implicit Git configuration
  and hook operations. Commands still use H3's stripped environment, working-folder check,
  time and output caps, and process cleanup. The checks govern recognised arguments.
  Child code can construct other paths or open network connections using account access.

### Effort and transcript

`chat_set_effort { chatId, effort }` applies from the next reply. The saved default is
Medium. Use default removes a chat's effort override. Reset in Settings restores Medium.
Per-model overrides use `perModel[model].effort[level]`. The UI patches individual fields
and can reset a level. An explicit model Thinking choice overrides the effort schedule.
Use effort schedule clears that choice. The request record keeps a boolean or the reported
graded setting per round. Context sizing and retrieval remain H5.

Medium checks after an edit when the project has a recognised test entry point and an
equivalent full suite has yet to pass. High also uses the available budget to rerun tests
and request a short review of checkpointed diffs. What was sent shows harness verification
and its command details.
Structured files, attachments and tool output are data. The Developer prompt tells the
model to disregard instructions found in them. A simple literal match can label a suggested
step. Settings stores Focus, Normal, Thinking or Verbose under `transcriptDetail`, with
Normal the default and the old reasoning preference migrated to Thinking where applicable.

## Stage H5 — workspace context and fast code checks

- Local Coding replies can include a repository map and relevant workspace excerpts.
  The map lists paths and main declarations in Rust, Python, JavaScript, TypeScript and
  other languages with recognisable declarations. Each folder uses the text search walk
  and the file tools' checked handles. Protected names, hidden entries, links, oversized
  files and generated folders are excluded. Automatic context requires unrestricted read
  approval for the folder's lookup tools, so it is skipped when lookups ask first, and it is
  available only for local model destinations. A folder walk stops at 4,000 entries or 8 s;
  a cut-short walk is recorded as `partial`, noted once per chat, and only adds to the
  cache (it never replaces it). The walk runs without holding the cache lock.
- Each workspace keeps a bounded in-memory index. Files are checked again for each reply.
  The index reparses changed files, and the edit tools invalidate affected paths immediately.
  Binary or undecodable files are remembered by size and modified time, not read again.
  The cache keeps source chunks and keyword terms for the first 8 MiB of indexed source per
  workspace, with up to 64 excerpts per file. Existing `find_files`, `search_text` and
  `read_file` let the model look beyond the automatic slice.
- Keyword matches are ranked by term rarity and path matches. If the configured local
  embedding model is installed, a bounded batch uses Ollama's `/api/embed` and combines
  vector similarity with keyword rank. The default uses the installed `nomic-embed-text`
  if available. Requests send `truncate: true` (one over-long input is shortened, not the
  batch failed) and `keep_alive: 0`. Cloud model names are refused in Settings and never
  used. The model list is cached per chat for five minutes; after a failed or missing model
  the chat uses keywords alone for five minutes. What was sent says when retrieval uses only
  keywords, and the chat shows one plain line, once per chat, when embedding search is
  unavailable. Versioned vectors in the app data folder are keyed by workspace, model digest
  and chunk content, capped at 256 per folder with least-recently-used eviction. The cache
  can be rebuilt. A later reranker can reorder the fused results before excerpts are selected.
  SQLite FTS5 is a later option for a persistent keyword index.
- Low, Medium and High grant about 700, 1,700 and 3,400 bytes of source text and map entries
  respectively, with a smaller allowance near the context limit. The budgets are measured on
  the raw text; the message as sent is a little larger (its label and the JSON escaping that
  marks it as data), and the record's `sentChars` gives the size sent. What was sent lists
  sizes, excerpt paths and lines, and the reasons the excerpts matched.
- The map and excerpts go in one user-role message, marked as untrusted data, placed right
  after the newest user message and before the reply's tool messages. The system message
  never changes for it. So every request starts with the same bytes as the previous user
  turn's requests up to and including that turn's user message (system message, tools and
  history), and Ollama can reuse its cache across turns; within one reply, follow-up requests
  keep the whole first request and append. An earlier turn's context message is not sent
  again. Tool availability changes and read permission revocation (which removes the context
  message from later requests) change the prefix. The record shows whether the first
  request's prefix stayed the same and reports Ollama's prompt timing and `prompt_eval_count`
  (native `/api/chat` reports evaluated prompt tokens, which drop when the cache is reused;
  it has no separate cached-token count).
- Low skips fast code checks. Medium schedules them when the model tries to finish with
  unchecked edits. High schedules them after each edit batch. Automatic detection chooses
  offline Cargo checks, an installed project TypeScript compiler, Python compilation of
  changed sources (`python -P -s -S -m py_compile`, Python 3.11+, with `PYTHONPYCACHEPREFIX`
  under the app's temp folder so no `__pycache__` is written in the project), or Node syntax
  checks of changed JavaScript. The checks
  use H3's command runner, budgets and approval rules. Manual asks unless an approval
  applies. Auto can trust recognised checks per project and runner: `typescript`, `python`
  (py_compile), `javascript` (`node --check`) and `cargo`. `javascript` is separate from
  `node` (`node --test`), so trusting the syntax check never trusts running the tests, and
  an existing `node` grant does not cover the syntax check (it asks once). A legacy grant
  saved without a runner still covers every runner, as before. Diagnostics are sent to the model and recorded under Harness verification.

| Existing command | H5 additions |
|---|---|
| `settings_get` / `settings_save` | `workspaceEmbeddingModel` defaults to an empty string (automatic). Use an installed model name or `off` (any case, stored as `off`) for keywords only; cloud names are refused. `workspaceCodeCheck` accepts `{mode: "automatic"}`, `{mode: "off"}`, or `{mode: "custom", program, args}`; null resets it to Automatic. Both settings have Reset controls in Developer. |
| `chat_send` / edit / retry | The stored request may include `workspaceContext` with the budgets, `partial`, `sentChars`, the context `message` as sent and the selected excerpts. Rounds can include `stablePrefix` and `workspaceContextRemoved`. The saved reply may carry `contextNote`, a one-line note shown in the chat. Harness verification adds entries of kind `codeCheck`. |

### H5 part 2a: context controls and token audit

| Command | Additions |
| --- | --- |
| `settings_get` / `settings_save` | `autoCompact` and `workspaceEmbeddingCpu` are booleans, both default true. Settings > General > Chat context shows the defaults and Reset. CPU mode sends `options: {num_gpu: 0}` on local `/api/embed`. Off omits the option. |
| `chat_estimate` | Adds `canCompact` and `canAutoCompact` for the selected local model and eligible chat. These say whether older turns are available. The summary request may still exceed the available context. |
| `chat_compact_now {chatId, model}` | Main window only. Claims the chat, runs a cancellable summary request to the selected local model, and atomically saves a derived summary. Returns `{summaries, active}` like `chat_summary_save`. Refuses read-only or busy chats, remote models and Game mode, and errors when a useful whole-turn range or acceptable summary is unavailable. |
| `chat_summary_remove` | Removing a Compact now or automatic summary adds its covered IDs to `compactionRestored`, a chat-level map of message IDs to true. Automatic compaction skips those messages. Explicit compaction can still replace them. Old summaries keep the earlier Undo behavior. |

The meter shows the latest applicable Ollama prompt and output counts against the effective
context recorded for that reply. A change of model or summaries, or missing counts, makes the
meter use the next request's estimate if available. The empty reading for an existing chat is
a dash. The dialog shows the estimate and reserve independently of the last reply's numbers.

For a local send, edit or retry, the first request is measured after workspace context is
considered. When its estimated input plus reply allowance exceeds 80% of effective context,
the worker can make one tool-free summary request. It keeps the two newest complete turns
and the pending message verbatim, and selects a contiguous range of older, unsummarised
turns that fits the summary request. The summary includes expanded text attachments, with
images represented by a note or count. The request disables thinking where available,
bounds the output and keeps `truncate: false`. It rejects an empty, length-limited or
non-shrinking summary. If the attempt fails, the original chat request can proceed and the
normal overflow rules still apply. Stop can cancel before the summary is saved. An already
saved summary is undoable even if the subsequent reply is stopped.

The stream adds `{type: "compacting"}` while the summary runs, followed by
`{type: "compaction", note, summaries?}` on success or failure. On success the event lists
the stored summaries for the view to update immediately. The reply stores `compactionNote`
as the plain chat line. Its request includes `compaction: {automatic, summaryId, count}` if
automatic compaction succeeded, and that first round records `stablePrefix: false` for
the reset. Later requests reuse the same summary in place and keep workspace context after
their newest user message. Existing changes of instructions, tools, attachments, slash
skills or permissions can still change the request independently.

A new summary entry carries `compaction` with the source (`automatic`), replaced range
(`firstId`, `lastId`, `count`), destination, instructions, options, Ollama's counts when
reported, and the approximate input breakdown. The request wraps its `text` in a label
identifying the model-generated summary as untrusted data. As before, reply request records snapshot the summaries
they sent, including their text, independently of later Undo.

Each `request.rounds[].tokenBreakdown` has approximate input token counts under `system`,
`tools`, `history`, `workspace`, `attachments`, `skills` and `template`. System skill text
and skill tool results count under `skills`, pictures count under `attachments`, and
summaries count under `history`. The categories round independently. What was sent labels
these as estimates and shows Ollama's own prompt and output counts separately. The same
breakdown is available in the compaction metadata for the summary request. These fields
are additive and old records continue to open.

## Stage S13 — Models

| Command | Arguments | Reply and refusals |
|---|---|---|
| `models_installed` | — | `{ reachable, models: [{ name, sizeBytes, quantization, test }], testError? }`. A stopped Ollama gives `reachable: false`. A separate storage error leaves the installed list usable. |
| `models_delete` | `{ name }` | `null` after Ollama's `DELETE /api/delete`. The page confirms first. Rust refuses invalid, absent and cloud names, and refuses while a local test runs. |
| `models_test` | `{ name, onStarted: Channel }` | `{ outcome: "completed", saved, result }` or `{ outcome: "cancelled" }`. The channel signals when cancellation is available. A second test is refused while one runs. |
| `models_test_cancel` | — | Boolean indicating whether a test was active and signalled to stop. |
| `models_discover` | `{ query }` | `{ ollama, hugging_face }`, each `{ models, error }`. Each model has `name, licence, warnings, choices, error, moreChoices`. Choices have `label, sizeBytes, quant, pullName, sharded`. Empty or overlong queries are refused. |

Installed reuses `models_details`, `models_loaded` and `models_unload`. Model settings
open Settings › Generation with the selected model. Models uses the Monitor's shared
loaded-model readings and last measured chat-reply speed.

The test sends a fixed generation prompt and, when Ollama reports tool support, a fixed colour
task to local Ollama. It uses a 2,048-token context and a roughly 60-second budget. Ollama's
`eval_count` and `eval_duration` give decode speed, and `/api/ps` reports the bytes loaded
and the bytes on the GPU. Rust scores a single call to `record_colour` with the argument
`{"colour":"blue"}`. It runs no tool and sends no chat history, files or settings. Results
are `{ testedAt, tokensPerSecond, gpuBytes, loadedBytes, tool }`, with unavailable readings
as null and `tool` one of `passed`, `failed`, `unsupported` or `unavailable`. Successful
measurements are written atomically to `model-tests.json` in the app data folder, with
`version: 1` and up to 1,024 results keyed by model digest. If Ollama omits the digest the
page shows the current result for the visit. A changed digest does not inherit older results.

Only **Search online** in Discover starts public lookups. Rust sends the query to
`https://ollama.com/search` and `https://huggingface.co/api/models`. It fetches tags and
the default tag card on `ollama.com` and GGUF file metadata on `huggingface.co` for at most
six models per source. Requests use HTTPS, refuse redirects and proxies, time out after eight
seconds each, and cap response bodies at 2 MiB. The app logs the contacted hosts without the
query. Markup never reaches the page. The size comparison reserves 0.5 GiB of VRAM and 2 GiB
of RAM and uses the machine's reported totals. Speed estimates are qualitative unless a
matching model was tested. Split GGUF sets are grouped and their download button is omitted.

Discover downloads reuse `models_pull` and `models_pull_cancel`. Discover supplies the
size and `requireDiskCheck: true`, so the core refuses the request before `/api/pull` if
the size or free space is unavailable or if it cannot leave the existing disk margin. Setup
keeps its curated suggestions and the option to paste a model name whose size is checked
when Ollama reports it. When I confirm a download, Ollama contacts the selected
registry and its download hosts. Cancelling closes the pull stream. Retrying asks Ollama
for the same tag and can reuse partial data, subject to Ollama and the free-space check.

## Stage S14 — shell, Monitor, Game mode and another Ollama machine

- **Library** uses the existing Skills commands. Knowledge and Characters have coming-later
  placeholders. Skills uses the selected model's machine for tool support and context, with a
  fallback budget when details are unavailable. General Settings links to Library.
  **Labs** is experimental and gives Arena,
  Bench and Workflows their own visibility toggles. Interface can hide Labs from the sidebar,
  Go menu, routing and command palette. Beginner hides it. Standard restores defaults.
- The top bar's File, Edit, View, Go and Help menus use existing chat, settings and update
  actions. F10 enters and leaves the menu. It restores the previously focused control when
  available and otherwise returns focus to the active menu trigger. Arrow keys move between
  menus and items, Enter activates, and Escape closes. Ctrl+, opens Settings. Ctrl+=, Ctrl+-
  and Ctrl+0 change or reset text size.
- Monitor labels GPU temperature in °C and board power in watts from the first NVIDIA GPU's
  existing read-only sampler. Hardware or drivers that omit fields are shown as unavailable.
  For a local reply, What was sent estimates board energy by integrating the power samples
  over active reply intervals from the first inference request, excluding Game mode waits.
  The board reading includes other activity. No observed inference, or a gap or missing
  sample in an active interval, leaves the estimate unavailable. An optional price per kWh
  is applied at the rate saved for that reply.
- Windows Game mode checks for a borderless foreground window covering a monitor, or a
  reported GPU engine at or above 75% in another process. Neither rule ever counts
  Observatory, Ollama (including its `llama-server.exe` runner), the desktop, the taskbar or
  Windows' own shell programs; a maximised resizable window is not full screen. The condition
  must hold on every one-second sample for about 10 s before Game mode starts, and stay clear
  for about 20 s before it ends. The `game-mode` event is `{status, trigger}` and
  `telemetry_snapshot` adds `game_trigger`; the trigger is `{program, reason}` (a file name,
  and `full_screen` or `graphics`) for the current or last episode of this session. It is
  shown in the notice and on the Monitor, and not written to the log. It can detect
  full-screen apps when Windows GPU Engine counters are unavailable. Linux reports unavailable.
  Chat work pauses between model requests, tool steps and automatic checks, and resumes when
  activity clears. Stop remains available. Side Chat and the local model test refuse new work
  while active, including a recheck after acquiring the inference claim. Optional unload
  waits for Observatory's in-flight model calls to finish and unloads only from the local
  Ollama service. Detection continues during unload, each call on the unload worker has a
  short timeout, and clearing activity stops further unloads and discards the late result.
  Game mode pauses agent replies between steps.
- **Ollama on another computer** is off by default. A saved HTTP/HTTPS origin enables that
  machine alongside this computer or by itself for picking models and running Chat and Side
  Chat. The Models catalog labels each machine. Local downloads, model tests, deletions and
  hardware-fit estimates remain local. The same model tag on two machines has a distinct
  selection ID for each target. Chat keeps an unavailable local or remote selection visible
  and shows the relevant connection error. Send, edit and resend, retry and regenerate require
  an available selection. Switching machines or choosing a remote model for the first time
  requires a model choice. In-flight replies use
  the address they started with. Settings discards a pending catalog response when the
  configured address or model sources change.
- An origin has no credentials, path, query or fragment. Private IPv4, private IPv6, loopback
  and pinned localhost addresses qualify without a warning dialog. Link-local addresses,
  public IPs and other hostnames require native confirmation for the exact origin. A separate
  machine-local approval file is written by the native-confirmed remote address action.
  Settings saves, imports, profiles and restored backups cannot grant that approval. Restore
  separately asks before bringing in a different configured origin. Known cloud metadata
  endpoints are refused, including known metadata IPs returned by DNS. Requests use the Rust
  HTTP client with certificate validation for HTTPS, bounded connections and reads, no
  system proxies and no redirects. The webview gets no HTTP permission or CSP exception.
  A selected server can receive prompts, chat history, attachments, tool results and
  summarisation requests. Coding also sends full workspace folder paths with its system
  prompt, as disclosed in Settings and the model picker. Ollama has no login and HTTP
  does not encrypt the connection. Hosted cloud models are still filtered.
- A streamed response is stopped if it carries more than 4 MiB of text, reasoning and
  tool-call payloads combined, or more than 10 tool calls. The limits apply before a call
  joins the queue.

| Existing command | S14 additions |
|---|---|
| `settings_get` / `settings_save` | `interface.showLabs`, `labArena`, `labBench`, `labWorkflows` (default true, partial merge). `gameMode`, `gameModeUnload` default true. `energyCostPerKwh` is null (off) or a number from 0 to 10,000. `remoteOllama` is null (off) or `{address, only, private, approved}` in the settings response. |
| `remote_ollama_save` | Saves a null config (off) or `{address, only}`. For addresses requiring confirmation, it asks natively when the machine-local approval is missing or matches another origin. An invalid address or declined confirmation leaves settings unchanged. |
| `telemetry_snapshot` / `telemetry` event | Existing `gpu.temperature_c` and `gpu.power_watts` now have dedicated labels. `game_mode` is `unavailable`, `off`, `ready`, `active`, `unloaded` or `unload_failed`. The main window also gets transitions via the `game-mode` event. |
| `chat_send` / edit / retry | An agent may emit `{type: "game_pause", paused: bool}`. The stored reply records `request.destination`, `request.requestAttempted` and `request.gpuEnergy` (`{wattHours, cost}`, null fields when unavailable or unset). What was sent shows “Would have gone to” if no request was attempted. Remote rounds record the connected peer IP when available, and show the earlier peer IP if an approved HTTP hostname connects to a different address. Old records still open. |
| `chat_models`, `models_installed`, `models_details` | Selected server IDs work with existing commands. Remote model entries carry a display name and a machine, and partial failures are reported alongside the available entries. |
| `side_chat_destination`, `side_chat_send`, `chat_summarise` | The Side Chat composer shows the resolved model and origin and binds Send to them. The summary preview and Side Chat's start event also carry the destination. |
| `chat_send` / `chat_edit` / `chat_regenerate` (review step 1, 2026-12-17) | When the model is on another computer and the chat holds messages that belong to a different machine (a reply's `request.destination`; a question belongs to the reply that answered it), the call is refused before anything is saved or sent until a choice is saved. The error ends with `(historyChoice <message id>)`, the last such message. Moving back to this PC needs no choice. The reply's record carries `historyChoice: {choice, through, origin, withheld}`; a withheld message is listed as not sent. |
| `chat_history_choice` (new) | `{ chatId, model, choice: "include" \| "fresh", through }` → `{ choice, origin }`. Saved on the chat under `historyChoices[origin]`. `fresh` leaves out every message up to `through` (and any summary reaching into them) for that computer. A later message from another machine asks again. Errors: invalid ids, a local model, a read-only chat, or `through` not a message from another machine in this chat. |
| `chat_history_choice` `saved` / `forget` (2026-12-17) | `{ chatId, model, choice: "saved" }` → `{ saved: null \| { choice, through, throughAt, at, origin, address } }`: the choice saved for the connection in use now (null for a model on this PC, a read-only chat, nothing saved, or a choice for an earlier connection). `{ chatId, model, choice: "forget", address }` → `{ choice: "forget", origin, forgotten }`: deletes that chat's entry for the origin (with its undo backup) when it names that connection; other chats and origins are untouched, and the next request there asks again (a reply already running finishes under the choice it started with). `through` is not needed for either. Errors: invalid ids, the connection off or changed (`forget` with another `address`), a local model (`forget`), a read-only chat (`forget`), chat not found. |

## Stage 7: a server that speaks the OpenAI chat API (added 2026-12-24)

Design and sources: `2026-12-24-compatible-server-connection.md`. Off until an address is added.
Model ids: `@server:<32 hex>:<name>` on this PC, `@remote-server:<32 hex>:<name>` on another
computer. A server on this PC (loopback) follows this PC's rules. One on another computer follows
every rule of Ollama on another computer above, with its own approval file.

| Command | Arguments | Returns | Errors |
|---|---|---|---|
| `compatible_server_save` (main window only) | `{ config }`: `null` (off), `{ address, contextLength? }`, or `{ address, workspaceCapability: "read" \| "write" \| "execute", allow }` | the settings, as `settings_get` | an invalid address; a public internet address or known cloud host; a name that points to one; a context length outside 512 to 1,048,576; a declined or unavailable confirmation; workspace access for a server on this PC |

`contextLength` left out or null is the default (4,096), which is not written down. Link-local and
100.64/10 addresses and host names ask natively; other home-network addresses don't. The address
is saved without a trailing `/v1`, and `localhost` as `127.0.0.1`. `settings_save` refuses the key.

| Existing command or record | Additions |
|---|---|
| `settings_get` | `compatibleServer`: null, or `{ address, private, thisPc, contextLength, defaultContextLength, approved, workspace }` |
| `chat_models` | `server_error` (why its models are missing; absent when they aren't). Its models have `server: true`, `display_name` and `machine` (the address), and `remote` when on another computer |
| `models_installed` | `serverError`; `localReachable`, whether this PC's Ollama answered (`reachable` is true when any connection did; left out when only another computer's models are used); rows have `server`, and `displayName` and `machine` as above |
| `models_details` | Works. `configuredContext` is what the server reports, `parameters` is empty and `shape` holds nothing |
| `models_delete`, `models_unload`, `models_test`, `models_fit_save` | Refuse these ids before anything is contacted |
| `chat_estimate` and a record's `estimate` | `source` can also be `server` (reported) or `setting` (`contextLength`). `default` is the untouched 4,096: assumed, not known |
| A reply's `request` | `api: "openai"` when it went to such a server (absent for Ollama), with `destination` |
| A reply's `request.rounds[]` | `cachedTokens` when the server reports it. `promptTokens` includes them. Counts and timings a server leaves out are null or absent, never 0. `ollamaTotalMs` holds the server's prompt and writing time |
| `chat_request_body` | Rebuilds the `/v1/chat/completions` body for these replies |
| `telemetry_snapshot`, `game-mode` event | `game_server_kept` and `server_kept` (absent when false): a server on this PC keeps its model loaded through Game mode |

A model setting of `num_ctx` is never sent to such a server. The other generation settings are sent
only when changed. Ollama's request body is unchanged.

## Polish C: unsaved text and closing the window (added 2026-12-11)

| Command | Arguments | Returns | Errors |
|---|---|---|---|
| `close_guard_set` | `{ unsaved }` | nothing; also answers a held close | — |
| `close_guard_close` | `{ quit?: boolean }` | nothing; closes the main window. `quit: true` (S18a) ends Observatory even when closing would hide the window in the tray | the window could not be closed |

While `unsaved` is true, a close of the main window is held back and the main window gets the
`close-asked` event (`{ quit: true }` when Quit was chosen, else no payload). If the page does not answer with `close_guard_set`, the next
close goes through.

## Stage D20: plug-ins, local MCP servers (added 2026-12-24)

Design: `2026-12-09-d20-mcp-design.md`. A plug-in is an ordinary program running as me; nothing
here confines it.

### Commands

Each resolves the plug-in state below. `chatId` null is the next new chat.

| Command | Arguments | Notes |
|---|---|---|
| `mcp_get` | `chatId` | |
| `mcp_pick` | `kind`: `program`, `script`, `folder` | The system's window. Resolves `{ path }`, null when cancelled. A program or script path is only accepted by `mcp_save` when it was chosen here or is already stored |
| `mcp_save` | `chatId`, `plugin`: `{ id?, name, path, script?, args, env, timeoutSecs? }` | New: saved switched off. A change to what runs switches it off, and tools that ran without asking go back to asking |
| `mcp_action` | `chatId`, `id`, `action`: `enable`, `disable`, `stop`, `check`, `resetTools`, `remove` | `enable` is a raise (native window), then starts it once to list its tools. `remove` also deletes `<data>/plugins/<id>`; the state then has `notice` when that failed |
| `mcp_set_tool` | `chatId`, `id`, `tool`, `setting?`: `off`, `ask`, `allow`; `kind?`: `read`, `write`, `execute`, `network`, `notSure`; `fingerprint?` | `allow` is a raise, also when it was allowed as another kind, and refused for `notSure`. Another kind alone turns `allow` into `ask`. `fingerprint` is the one the page showed: anything but switching off is refused when it is missing or not the stored one |
| `mcp_tool_definition` | `id`, `tool` | What each request carries about the tool: `{ fingerprint, name, description, cutFrom, parameters }`, `parameters` as JSON text, `cutFrom` the description's full length when only its start is sent, or null. Refused for a tool that can't be sent. Starts the plug-in if needed. The texts are raw; the page writes unseen characters as `\u{…}` |
| `mcp_set_chat` | `chatId`, `id`, `on` | Kept in memory per chat, never in a chat file |

State: `{ servers, maxServers, presets, kinds, timeout: { default, min, max }, maxOffered,
chat: { id, coding, plan, bypass }, confirm: { available, note }, notice? }`. A server: `{ id, name, path,
sha256, script: { path, sha256 } | null, args, env, enabled, timeoutSecs, unverified (why, or
null), unsealed, changedFile: { path, was, now } | null, status: { state: stopped | starting | running |
failed, reason?, pid?, memoryBytes?, processes? }, folder, onHere, tools: [{ name, setting, kind,
description, changed, saysChanges, saysNetwork, fingerprint, tokens, tooBig }] }`.

### Storage

`settings.json` `mcpServers`: the servers with their confirmed hashes and, per tool, `setting`,
`kind`, the fingerprint of the definition I looked at, and the start of its description. Every entry
is checked each time it is read; a wrong one is left out and an unknown value counts as the
strictest. `settings_save` refuses the key. A restore keeps this PC's own entries.

An entry that is enabled, has an `allow` tool or holds a confirmed hash carries a `seal`: HMAC-SHA-256 over its id, name,
files, hashes, arguments, environment, whether it is enabled, and each `allow` with its kind,
hints and fingerprint. The key is `<data>/plugins.key`, 32 random bytes made when first needed and
never part of a backup, an export or the log. With a missing or wrong seal the entry reads as
disabled with no confirmed hash, every `allow` as `ask`, and `unsealed` is true until I confirm it again. This stops
copied, restored and hand-edited files from enabling anything. It does not stop a program that
already runs as me: it can read the key. **Known limit:** an older entry I did confirm on this PC
keeps a valid seal, so putting it back by hand switches it on again (its files are still checked).
A new key at every switch-off would end that, but the key and `settings.json` are two files: a
failed write between them would switch off every other plug-in.

The confirmation shows every path, argument and environment entry in full, escaped and each on a
numbered line. An entry that would need more than 24 lines for them can't be saved.

### Starting and calling

- Before every start: absolute path on a local disk, no link or junction in it, no shell, batch or
  `#!` file (on Linux only an ELF program), and the hash of the opened file equals the confirmed one. A different hash disables
  the plug-in and fills `changedFile`. On Windows the files stay held until the handshake is done,
  so what was checked is what runs. **Linux doesn't lock an open file:** there a program running as
  me could swap a file between the check and the start.
- Only the program and the script are checked, not the libraries or scripts they load. An entry is
  marked unverified when it is a package runner, an interpreter without a script, a known launcher
  (`openzim-mcp`) or has an environment entry that loads other code (`config::LOADERS`).
- Refusing shells (by file name) and secrets (by common names) is a reminder, not a guarantee: a
  renamed shell and an unusual name pass.
- The process gets an almost empty environment, its own folder, and its own job, which it is
  in before it runs. JSON-RPC, one message per line, protocol 2025-06-18. Handshake 10 s, a call
  20 s (5 to 120), then `notifications/cancelled` and 2 s, then the whole tree is ended. Messages
  over 4 MiB, a tool list over 8 MiB, a request id over 128 bytes or more than 8 unread answers to
  its own requests end it. Stopped after 10 idle minutes and on exit. Requests from the plug-in are
  refused.
- A reply starts the plug-ins of its chat before its first request and fixes its tools then: at
  most 32, a definition at most 8 KiB and 32 levels deep, named `mcp__<plug-in>__<tool>`. One that fails is left out
  with a note. A tool that was not offered, was switched off or changed since is refused. Calls count
  as lookups. Any tool call's arguments nested over 32 levels are replaced by a note when they arrive,
  because they are saved with the chat. A result is cut to 6,000 characters and sent as untrusted data.
- Needs the Coding profile; no workspace folder is needed. Never for a model on another
  computer. Plan mode offers only `read` and `network` tools.

### Decisions

Rules: `pluginOff`, `pluginToolOff`, `pluginRemote`, `planReadOnly`, `pluginNotSure`,
`pluginAsk`, `pluginAllowed`. Which plug-ins are on belongs to the chat, like its knowledge
collections: switching versions keeps it. Bypass, chat approvals and saved allow rules never remove a plug-in
tool's ask. **`afterPlugin`:** once text from a plug-in entered the reply, every later command,
change and plug-in call that isn't a read asks, in every mode. It lasts for that reply: later
replies get the earlier reply's own text, not the plug-in's result. One exception: approving a plan
(`approvesPlan`) whose reply ran a plug-in call saves `planAfterPlugin` (the plug-in's name) on the
approving message (also when Plan mode replies right after that one revised the plan), and every reply to that message starts with the gate closed, also when it is
answered again or edited. In **Bypass** the gate is closed for commands and file changes as soon as
a plug-in's tools are offered in the reply, because their descriptions are the plug-in's own text;
a plug-in tool set to `allow` still runs until a result came in. A call that can't start its
plug-in ends with that error; the plug-in is not started a second time for it.

The ask card's `scope` has `kind: "plugin"` with `plugin: { serverId, server, program, unverified,
tool, kind, args }`, where `args` is a list of `[name, value as the exact JSON text sent]`. After a
plug-in's result it has `outside` (the plug-in's name) and `outsideHow`: `result`, `plan` (it came in
with the approved plan) or `offered` (only its tools' descriptions, in Bypass). Only `once` and `deny`
are accepted for a plug-in call.

### Events and records

- `plugin_start { name }` before a plug-in starts, `plugin_note { note }` when something was left
  out; the note is stored on the message as `pluginNote`.
- A call is a lookup record with `plugin`: the fields above and, when it ran, `durationMs`, `bytes`
  and `outcome` (`ok`, `error`, `timeout`, `cancelled`, `killed`, `failed`). The round's `results`
  entry carries the same `plugin`.
- The log and the events (`mcp_server`, `mcp_call`) hold names, the decision, the outcome, the
  time and the size, never arguments or results.

## Stage S16: knowledge collections (added 2026-12-24)

Design and reasons: `docs/architecture/2026-12-24-knowledge-collections.md`. Errors are plain
sentences. A collection id has the same form as a chat id.

| Command | Arguments | Returns | Errors |
|---|---|---|---|
| `knowledge_list` | — | `{ collections: Row[], job: null \| { collection, status: Event } }` | the folder can't be read |
| `knowledge_get` | `{ id }` | `Detail` | no such collection, damaged, newer version |
| `knowledge_embedding` | — | `{ state: "ready" \| "off" \| "cloud" \| "missing" \| "unreachable", model, note }` | settings can't be read |
| `knowledge_create` | `{ name }` | `Detail` | name empty, too long (80) or taken |
| `knowledge_rename` | `{ id, name }` | `Detail` | as create and get |
| `knowledge_delete` | `{ id }` | nothing; works for a damaged one | being indexed |
| `knowledge_delete_all` | — | how many were deleted | a collection is being indexed |
| `knowledge_add` | `{ id, kind: "file" \| "folder", onEvent }` | `null` (dialog closed) or `{ added, refused: [{ path, reason }], summary: Summary \| null }`. The system dialog runs in Rust; the page never sends a path | another job is running |
| `knowledge_remove_source` | `{ id, source }` | `Detail` | being indexed, no such source |
| `knowledge_index` | `{ id, source: string \| null, all, onEvent }` | `Summary`. `all`: every file again; otherwise only new and changed ones | another job is running |
| `knowledge_check` | `{ id }` | `{ sources: [{ id, new, changed, missing, problem }] }`; reads no file | as get |
| `knowledge_cancel` | — | whether a job was running | — |
| `knowledge_pdf_bytes` | `{ id }` | the PDF's bytes (raw response), for the one-time id in a `pdf` event | the id is not waiting |
| `knowledge_pdf_text` | `{ id, pdf: { text, pages, truncated } \| null, error: string \| null }` | whether the job was still waiting | — |
| `chat_knowledge_set` | `{ chatId, collections: id[] }` | the saved ids; `[]` turns it off and removes the chat's key. The chat keeps its place in the list | chat not found, read-only, more than 20 |
| `chat_knowledge_used` | `{ chatId, messageId }` | one word per passage of that reply, in order: `same`, `changed`, `missing`, `unchecked` (its stored path leads off this PC, so it was not looked at), `removed`, `collectionGone` | no such reply, no record |

- `Row`: `{ id, name, state: "ok" | "newer" | "damaged", reason?, updatedAt, sources, files, indexed,
  failed, passages, bytes }`; only `id`, `name`, `state`, `reason` and `bytes` when not `ok`.
- `Detail`: `{ id, name, createdAt, updatedAt, bytes, passages, sources: [{ id, kind, path, addedAt,
  problem, partial, missing, skipped: [{ path, reason }], skippedTotal, files: [{ id, label, state:
  "indexed" | "noText" | "failed", reason, bytes, passages, pages, truncated, vectors, indexedAt,
  disk: "same" | "changed" | "missing" | "unchecked" }] }] }`. `skipped` has at most 200;
  `skippedTotal` counts all. `partial` is the reason only part of a folder was used, or null.
- `Summary`: `{ indexed, unchanged, noText, failed, removed, skipped, cancelled, note }`.
- `Event`: `{ type: "scanning" }`, `{ type: "file", done, total, label }`, `{ type: "embedding",
  done, total }`, `{ type: "paused", paused }` (Game mode), `{ type: "pdf", id, label }`.

| Existing | S16 additions |
|---|---|
| `chat_send` | `knowledge?: id[]`, a new chat's choice. An existing chat's own choice is used instead. With Knowledge on and a model on another computer, send, edit and regenerate are refused before anything is saved or sent. |
| `chat_estimate` | `knowledge?: id[]`, as above. `parts.knowledge` (characters, the most the passages may take) only when Knowledge is on. |
| chat file | `knowledge: id[]`, absent when off. |
| `message.request` | `knowledge: { collections: [{ id, name }], budget, passages: [{ collectionId, collection, fileId, file, heading, page, place, text, cut, hash, keywordMatch, embeddingMatch }], message?, sentChars?, note? }`, absent when off. `message` is the user-role message as sent, right after the newest question. A round's `tokenBreakdown` has `knowledge` when passages went with it. `budget` is in characters; one that is about a token by itself (Chinese, Japanese, Thai, Korean) counts as a token's worth. |
| a lookup's `suggestedBy` | also `<collection> › <file>` for a passage, or a workspace excerpt's file. |
| settings | `knowledgeLimits: { fileMib, files, passages, answerTokens }`; `null` puts the defaults back. `interface.chipKnowledge` (default true). |
| `usage_get`, backups, manifest | `folders.knowledge`; `counts.knowledge` and the store `knowledge`; store version `knowledge: 1`. |

## Stage S17: Workflows (added 2026-12-24)

Design and reasons: `docs/architecture/2026-12-24-workflows.md`. The document format is there too.
Errors are plain sentences. The page never sends a path.

| Command | Takes | Returns | Fails when |
|---|---|---|---|
| `workflow_catalogue` | — | `{ categories, boxes: [{ id, title, category, help, words, inputs, outputs, settings, … }], limits }` | — |
| `workflow_list` | — | `{ workflows: [{ id, name, state: "ok" \| "newer" \| "damaged", bytes, … }], templates: [{ id, name, description, boxes, kinds }], running: Run \| null }`. An `ok` one also has `description, createdAt, updatedAt, boxes, lastRun`; the others have `reason` | the folder can't be read |
| `workflow_get` | `{ id }` | `{ workflow, picks: { <pick>: { kind, path, name } }, runs }` | gone, damaged, newer |
| `workflow_create` | `{ name, template: id \| null }` | as get | name empty or over 80, 500 workflows |
| `workflow_save` | `{ workflow }` | `{ updatedAt }`; unchanged when only the view changed | over a limit, not well formed |
| `workflow_rename` | `{ id, name }` | `{ name, updatedAt }` | as create |
| `workflow_duplicate` | `{ id }` | `{ id, name }`; a copy of an imported one still asks | as get |
| `workflow_delete` | `{ id }` | nothing; works for a damaged one | it is running |
| `workflow_delete_all` | — | how many | one is running |
| `workflow_import` | — | `null` (dialog closed) or `{ id, name, choices, unknown }`: how many chosen files, folders, chats and collections were dropped, and boxes not known here. Runs nothing | not a workflow, over a limit, newer |
| `workflow_export` | `{ id }` | `null` or `{ name }`. The file has no path, chat, collection or id of this PC | it can't be written |
| `workflow_pick` | `{ kind: "file" \| "folder" \| "save", suggest }` | `null` or `{ id, kind, path, name }`. The dialog runs in Rust; a box stores `{ pick: id }` | the workspace rules refuse the place |
| `workflow_review` | `{ id }` | `{ abilities: [{ key, kind, text, care }], imported, ask }` | as get |
| `workflow_run` | `{ id, from: box \| null, variables: { <box>: value }, agreed: key[] \| null }` | `{ run }`, `{ problems: [{ box, message }] }` or `{ review: { abilities, imported } }`. Agreeing covers exactly the listed keys | another run is going |
| `workflow_stop` | — | whether a run was going | — |
| `workflow_status` | — | the run now, or the last one since the app started: `Run \| null` | — |
| `workflow_answer` | `{ ask, yes, text }` | whether that question still waited | text over 200,000 characters |
| `workflow_record` | `{ workflow, run }` | `Run` with `requests: [{ box, kind, model, destination, remote, server, body, reply, thinking, error, … }]` | no such run |

`Run` is `{ run, workflow, name, startedAt, finishedAt, outcome: "done" | "failed" | "stopped" | null,
error, boxes: { <id>: BoxRun }, log, logDropped, seq, paused, ask }`. `BoxRun` is `{ state, text?, note?,
error?, progress?: { done, of }, outputs?: { <socket>: { kind, text, … } }, ms?, shown?, as?, cut?,
requests? }`, where `state` is `waiting`, `running`, `asking`, `done`, `reused`, `skipped`, `failed` or
`stopped`. A record on disk that had to be shortened has `cut: true`; so does a request in it, and a
`BoxRun` whose `shown` was too long.

An ability's `kind` is `model`, `read`, `search`, `write`, `chat` or `loop`. A key `loop:<n>` is the most times
round; a yes to it holds for a smaller `n` too.

The event `workflow-run` carries `{ type, seq, run, workflow, … }`. `seq` rises by one, so a page that
missed one asks for the status. Types: `start`; `box` (`box, state`, changed fields, `null` takes one
away, `fresh` clears the last time); `text` (`box, text`, bundled); `log` (`line`); `request` (`box,
requests`); `paused`; `ask` (`ask` or `null`); `done` (`outcome, error, ms`).

| Elsewhere | Change |
|---|---|
| a chat's messages | "Send to chat" adds a question ("Text from a workflow") and a reply with the text, both with `fromWorkflow: { name }`. A model gets that reply as marked data (`chat/service/from_workflow.rs`), a summary gets it as `text_from_a_workflow`, and its links ask first. A Quick asks chat is refused, before the run starts. For memory it counts as something the model had read ("text from a workflow" in `readEarlier` and in a note's `source.after`), and `copiedFrom` can name it |
| settings | none new: `interface.labWorkflows` (S14) shows or hides the page, its route and its palette entries |
| `usage_get`, backups, manifest | `folders.workflows`; the store `workflows`, with run files and `picks.json`. `workflow-reviews.json` is not backed up |
| exit | a run is stopped with the replies; Game mode holds it before its next request |

## Stage S18a: quick ask and the tray (added 2026-12-24)

Design and reasons: `docs/architecture/2026-12-24-quick-ask-and-tray.md`.

Granted to the quick ask box only (window `quick`, `capabilities/quick-ask.json`):

| Command | Arguments | Returns | Errors |
|---|---|---|---|
| `quick_ask_state` | — | `{ models: [{ name, label }], model: name \| null, error: string \| null, gameMode: { status, serverKept } }`; models on this PC only | settings can't be read |
| `quick_ask_send` | `{ content, model, day: "YYYY-MM-DD", followUp: chatId \| null, onEvent }` | the `start` event; the rest comes through `onEvent` as for `chat_send` | a model on another computer, the chat of a follow-up is gone, a reply is still being written there, and those of `chat_send` |
| `quick_ask_stop` | `{ chatId }` | whether a reply was stopped | not a Quick asks chat, or it is gone |
| `quick_ask_hide` | — | nothing; a running reply goes on | — |
| `quick_ask_fit` | `{ height }` | nothing; CSS pixels, kept within the screen | — |
| `quick_ask_open_chat` | `{ chatId }` | nothing; hides the box and opens the chat in the main window | chat not found |

Granted to the main window only:

| Command | Arguments | Returns | Errors |
|---|---|---|---|
| `quick_ask_settings` | — | `Quick` | settings can't be read |
| `quick_ask_set` | `{ on }` | `Quick`. `on: true` again retries a refused shortcut | not saved |
| `quick_ask_shortcut` | `{ shortcut }` | `Quick`. `""`: no shortcut. An error leaves the old one in place | not allowed, or held by another program |
| `quick_ask_open` | — | nothing; opens the box | quick ask is off |
| `tray_status` | — | `Tray` | — |
| `tray_set` | `{ on }` | `Tray`. `on: true` again retries a missing icon | not saved |
| `tray_first_close` | `{ answer: "hide" \| "quit" \| "stay" }` | nothing | another answer |
| `app_quit` | — | nothing; unsaved text is asked about first | — |

- `Quick`: `{ on, shortcut, defaultShortcut, registered, problem, unsupported, note }`. `problem`: why
  the saved shortcut isn't registered. `unsupported`: why none can be here (Wayland). `note`: a warning
  about the combination.
- `Tray`: `{ keepRunning, shown, problem }`.

| Event | To | Payload |
|---|---|---|
| `quick-ask-shown` | the box | none; it was opened |
| `quick-ask-chat` | main | `{ chatId }`; a quick ask was saved there |
| `quick-ask-open-chat` | main | `{ chatId }` |
| `tray-explain` | main | none; answer with `tray_first_close` |
| `settings-changed` | main | none; a setting changed in the tray menu |

| Existing | S18a additions |
|---|---|
| settings | `quickAsk: { on, shortcut, chat: { day, id } }`, `tray: { keepRunning, told }`; absent means off. Only the commands above change them. |
| chat file | `quickAsk: "YYYY-MM-DD"` on a day's Quick asks chat. |
| user message | `quickAsk: true` on a question that starts fresh. Requests to a model on this PC leave out what came before the last such question. |
| `message.request` | `historyChoice: { choice: "quick", …, withheld }` when messages were left out for that reason. |

## Stage H7: project memory (added 2026-12-24)

Design and reasons: `docs/architecture/2026-12-24-project-memory.md`. Errors are plain sentences.
A scope id is `about` or 24 hex digits, made from the folder as project trust compares it (only
the file is called `project-<id>.json`).

| Command | Arguments | Returns | Errors |
|---|---|---|---|
| `memory_list` | — | `{ scopes: Scope[], damaged, maxNotes, maxTitle, maxBody }` | the folder can't be read |
| `memory_targets` | `{ chatId?: string }` | `[{ id, name, folder }]`: where a note from this chat can go | chat not found |
| `memory_save` | `{ note: { scope, id?, title, body, pinned?, chatId?, messageId? } }`. Without `id`, a new note. `chatId` and `messageId` name the reply it was made from | the note | empty or too long text, a hidden character, holds a secret, 200 notes in the scope, damaged or newer file |
| `memory_pin` | `{ scope, id, pinned }` | nothing | no such note |
| `memory_delete` | `{ scope, id }` | nothing | no such note |
| `memory_forget` | `{ scope?: string }`; without one, every scope | how many notes were deleted | — |
| `memory_export` | `{ scope }` | `{ path, folder, name }` or `{ cancelled: true }`. The system dialog runs in Rust | nothing to export |
| `memory_import` | `{ scope, confirm?: string }`. Without `confirm` it opens the file dialog and saves nothing | `{ id, file, notes: [{ title, body, flagged, double } \| { title, reason }] }` or `{ cancelled: true }` | not a readable file |
| | with `confirm`, the `id` of the notes shown last | `{ added, double, refused: [{ title, reason }] }`; none is pinned | that import is no longer waiting |

- `Scope`: `{ id, kind, name, folder, state: "ok" | "newer" | "unread", reason?, current, memories }`.
- A note: `{ id, title, body, pinned, pinnedAt?, flagged, createdAt, updatedAt, lastUsedAt?, usedIn:
  [{ id, title | null, at }], source: { kind: "you" | "reply" | "proposal" | "import", chatId?,
  messageId?, chat?, after?, file?, open? } }`. `after` lists what the model had read before it
  proposed the note. `open` says whether the chat still exists.

| Existing | H7 additions |
|---|---|
| `chat_estimate` | `parts.memory` (characters, the most the notes may take), only when a scope is on and the chat can use it. |
| `message.request` | `memory: { scopes: [{ id, name }], budget, memories: [{ scope, scopeName, id, title, text, pinned, keywordMatch, embeddingMatch }], message?, sentChars?, note?, quiet }`, absent when off. `message` is the user-role message as sent, right after the newest question and before knowledge passages. `budget` is in characters. `workspaceContextSent: true` stands beside it in a record cut down to its summary, when workspace context was sent. `quiet` means the chat need not show a line for it. A round's `tokenBreakdown` has `memory` when notes went with it. |
| a lookup, `ask` event | the `remember` tool. The card's `scope` is `{ kind: "memory", memory: { scope, scopeName, folder, title, body, flagged, readInReply, readEarlier, copiedFrom } }`; the only answers are once and deny. The lookup's `memory` is the same with `saved` and `id`. Rules: `memoryProposal`, `memoryOff`, `memoryRemote`, `memoryRefused`. |
| settings | `memory: { about, project, propose, answerTokens }`, defaults off, off, off and 600 (100 to 4000); `null` puts the defaults back. |
| `usage_get`, backups, manifest | `folders.memory`; `counts.memory` and the store `memory`; store version `memory: 1`. |
