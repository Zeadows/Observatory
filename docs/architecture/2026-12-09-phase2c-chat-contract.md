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
| `chat_get` | `{ id }` | `Chat` or `null` | bad id, damaged file |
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
