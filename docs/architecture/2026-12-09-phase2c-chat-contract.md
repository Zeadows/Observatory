# Phase 2c contract: chat between the webview and Rust

The Rust side (`app/src-tauri`) and the Chat page (`app/ui`) are built separately and meet
only here. Change this file first if either side needs something different.

**Scope of 2c:** text chat with LOCAL's behaviour: send, stop, edit the last message,
regenerate, reasoning ("thinking") shown when the model sends it, per-reply stats, plus the chat
list with new, rename, delete and search, and a model picker.

**Not in 2c (2d):** attachments, skills, developer tools, side chat, HTML preview, settings and
generation options, and import from LOCAL in the UI. Commands for these do not exist yet; the UI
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

Ollama `stats` keys as LOCAL stores them (read `S:\AI\LOCAL\app\server\routes\chat-stream.js`;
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

Options sent are LOCAL's `{...cardDefaults, ...perModel[model].options}`: card values (the
known-model list) fill only keys the model's own parameters leave unset, then the user's
choices win. They are filtered fail-closed by `observatory_ollama`'s `OPTION_LIMITS`
(unknown keys, wrong types and out-of-range values are dropped, not sent).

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
is renamed to `settings.damaged.json` on the next save.

### Commands

| Command | Args | Returns | Errors (plain English, LOCAL's wording) |
|---|---|---|---|
| `settings_get` | none | Settings | storage failure |
| `settings_save` | `{ changes: { theme?, systemPrompt?, showReasoning?, model?, mode?, maxLookups? } }` | Settings | "Unknown field: X", "Theme must be one of: system, dark, light", "Custom instructions is too long (max 20000 characters)", "Show reasoning must be true or false", "Lookups per reply must be between 1 and 50", "Invalid model name", a model that is not installed (asks Ollama) |
| `settings_save_model` | `{ prefs: { model, think?, options?, reset? } }` | Settings | "options must be an object", "Unknown option: X", a value out of range; `null` for an option clears it; `reset: true` clears every option and keeps `think` |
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
