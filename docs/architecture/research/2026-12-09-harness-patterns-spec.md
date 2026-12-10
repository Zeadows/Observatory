# Harness patterns: clean-room specifications for Observatory

*2026-12-09 · research sub-agent · status: **reference for phases 2–5***

Specifications derived from behavioural analysis of production agent-harness
systems, cross-referenced against three open-licensed implementations: **Goose**
(Apache-2.0, block/goose, Rust), **Codex** (Apache-2.0, openai/codex, Rust), and
**OpenCode** (MIT, opencode-ai/opencode, Go/archived; sst/opencode,
TypeScript/current). No proprietary source code is reproduced.

---

## 1. Harness design: the turn loop

### State machine

A turn loop is a re-entrant state machine over persisted conversation state. Each
step reads conversation history, selects an operation, applies effects, and
persists before the next step. Operations form an ordered pipeline, each returning
`applied` (made changes), `not_applicable` (skipped), or `yielded` (produced a
terminal or continuation signal).

**States:** `Idle → Preparing → Inferring → ToolExecution → AwaitingApproval →
Completing`.

**Terminal reasons (exhaustive enum):** `Completed`, `Interrupted` (user abort),
`Cancelled` (programmatic), `Failed(String)`, `MaxTurns(u32)`,
`ToolFailureLoop`, `MaxTokenBudget`, `PromptTooLong`, `ModelRefused`.

**Continuation reasons (loop again):** `NextTurn` (tool results to process),
`CompactRetry` (context compacted, re-submit), `ContextOverflowCompactRetry`
(reactive compaction after provider 400).

### Stop conditions

1. Model returns `end_turn` with no pending tool calls.
2. Turn count reaches `max_turns` (default 25, configurable per session).
3. Total token usage exceeds the session budget.
4. Abort signal raised (user cancel or parent cancellation).
5. Three consecutive tool-failure rounds with no model progress.
6. Prompt-too-long after a failed compaction retry.

### Mid-turn steering

A pending-message queue per conversation allows the user to inject messages while
a turn is running. Messages are drained at tool-round boundaries — after tool
results are collected and before the next model call. Each drained message is
prepended as a `user` role message. The queue is never drained during inference or
tool execution.

### Abort hierarchy

Abort controllers form a tree: parent abort propagates to all children, child
abort does not affect the parent. On abort: cancel in-flight inference, resolve
pending approvals as `cancelled`, persist conversation state, report terminal
status. Use `Weak<T>` or `WeakRef` so parents don't retain abandoned children.

**Goose:** `ActiveRunRegistry` (`agents/active_run.rs`) tracks one active run per
session with a `CancellationToken`. `start_prompt_run()` returns
`StartRunError::AgentRunExists` if a run is already active.
**Codex:** `turn/interrupt` signal cancels the current turn.

---

## 2. Context management

### Token budgeting

- **Context limit:** model-specific, read from `/api/show` for Ollama.
- **Output reservation:** `min(max_output_tokens, 20_000)` tokens.
- **Effective context:** `context_limit − output_reservation`.
- **Compaction buffer:** when `current_tokens + 30_000 > effective_context`,
  trigger compaction.

### Compaction

**Trigger:** proactive (before inference, approaching threshold) or reactive
(after a `context_overflow` error). Goose uses a ratio threshold
(`tokens / context_limit > 0.80`) with a 225K-token ceiling
(`capped_compaction_threshold()` in `oi-kit-context-management`).

**What gets summarised:** all messages before a preservation boundary (last 2–3
turns). System prompt and the most recent user message are always preserved. Tool
call/result pairs are summarised together — never split.

**What gets dropped before summarisation:** images, re-injected attachments, tool
results already persisted to disk.

**Circuit breaker:** track consecutive compaction failures. After 3 failures, stop
attempting compaction and warn the user. Reset on success or a new user message.
Goose caps context-error compactions at `MAX_CONTEXT_ERROR_COMPACTIONS = 2`.

### Tool result trimming

Tool outputs exceeding `max_result_size_chars` (200,000 chars — Goose's threshold
in `large_response_handler.rs`) are written to a temp file and replaced with a
reference. The threshold is configurable per tool.

### System and user context assembly

Memoised per session. Components: git status (truncated at 2,000 chars), optional
repo structural map (1,024-token budget, 5-second timeout with cooperative
cancellation), project instructions, current date. A single
`invalidate_context_cache()` call clears all memoised providers. This keeps the
prompt prefix byte-identical across turns for cache efficiency.

---

## 3. Session lifecycle and persistence

### Identity

Session IDs are UUID v4. Session ID and project directory always change together
via a single atomic operation — no separate setters, preventing drift.

### Persistence format

**Append-only JSONL:** one line per message, appended after each assistant
response. The transcript is the source of truth for resume. Metadata (working
directory, description) stored in a sidecar JSON file.

**Locking:** cross-process file locking with 10-second stale threshold, 3 retries,
50ms minimum backoff. Lock held only during the write, not the full turn.

**Flush strategy:** assistant messages fire-and-forget; user messages block on
flush. This ensures user input is persisted before inference begins.

**Alternative (Goose):** Goose uses SQLite (`SessionStorage` backed by
`Pool<Sqlite>`, schema version 18). Each `Session` has id, working_dir, name,
type, timestamps, usage, model_config, conversation. For Observatory, JSONL is
preferred because it aligns with LOCAL's existing JSON-file storage and avoids
adding SQLite as a dependency in Phase 2.

### Resume filtering

When loading for resume, filter in order:
1. **Orphaned tool calls:** assistant messages with tool-use blocks that have no
   matching tool-result.
2. **Orphaned thinking:** assistant messages with only thinking blocks, no
   subsequent text.
3. **Whitespace-only:** empty assistant text blocks.

### Interruption recovery

On interrupt: persist state, print resume hint (before any async cleanup), proceed
to shutdown. The hint survives a forced kill during cleanup.

### Graceful shutdown

Three phases with a failsafe timer:
1. **Failsafe armed** (5 seconds). Guarantees exit.
2. **Flush phase** (2s budget): persist pending messages, flush JSONL, release
   locks.
3. **Cleanup phase** (2s budget): run registered cleanup functions (kill children,
   close connections).
4. **Force exit.** Falls back to process kill if `std::process::exit()` fails.

Goose uses `kill_on_drop(true)` on child processes and `CancellationToken` for
cooperative shutdown.

---

## 4. Tool execution

### Definition shape

Each tool declares: `name`, `description(input)`, `input_schema` (JSON Schema),
`call(input, context)`, `is_read_only(input)` (default: false), 
`is_concurrency_safe(input)` (default: false), `max_result_size_chars` (default:
200,000).

**Fail-closed defaults** are critical: a new tool that forgets to declare
concurrency safety is treated as serial and write-capable.

### Input validation

Validate against JSON schema before execution. On failure, return a structured
error to the model (not a crash). The model can self-correct.

### Concurrency classes

- **Safe parallel:** consecutive `is_concurrency_safe` tool calls, up to a cap
  (default 10).
- **Serial:** any `!is_concurrency_safe` call runs alone.
- **Sibling abort:** within a parallel batch, one failure cancels siblings without
  killing the parent turn.

### Timeouts

Per-tool timeout, default 120 seconds for shell, 10 minutes for hooks. Shell
commands use Windows Job Objects so children die with the parent.

### Output size limits

Output exceeding threshold → persist to file, return reference to model.

### Error-to-model reporting

Tool errors are reported as `is_error: true` tool-result blocks with a concise
message. Stack traces logged internally, not sent to model.

---

## 5. Permissions

### Rule layers and precedence

Three layers, strict order: **deny > ask > allow**. Deny always wins.

### Evaluation pipeline

1. Blanket deny → tool hidden from model entirely.
2. Blanket ask → tool requires approval.
3. Content-specific deny → `Bash(rm -rf *)` blocked.
4. Content-specific allow → `Bash(git *)` auto-approved.
5. Tool's own `check_permissions()` → path validation, etc.
6. Mode-based fallback → based on active mode.

### Modes

- `Default`: allow reads, ask for writes and shell.
- `AcceptEdits`: allow file edits, ask for shell.
- `DontAsk`: deny anything that would prompt (headless safe).
- `FullAccess`: allow everything (not exposed until permission UI exists).

### Rule sources (precedence order)

1. Built-in defaults (reads always allowed).
2. User settings (persisted).
3. Project settings (persisted).
4. Session overrides (temporary).

### Denial tracking

Track consecutive denials per tool. After 3 denials of the same tool in the same
turn, inject a system message telling the model to stop. Reset on success or new
user message.

### Approval requests (future: harness approvals)

Event types: `approval_requested { id, tool_name, description }`,
`approval_resolved { id, decision }` where decision ∈ `{allow_once,
allow_always, deny_once, deny_always, cancelled}`. Exists in the type system from
day one; no UI until Phase 5.

**Goose:** `PermissionLevel { AlwaysAllow, AskBefore, NeverAllow }` in
`config/permission.rs`. `GooseToolApproval` delegates to `ToolInspectionManager`.
**Codex:** `requestApproval` with `accept | acceptForSession | decline | cancel`.

---

## 6. Memory

### What is persisted

Four types as Markdown files with YAML frontmatter: **user** (role, goals,
preferences), **feedback** (approach guidance), **project** (ongoing work, goals),
**reference** (external system pointers).

### How it is recalled

An index file (`MEMORY.md`, max 200 lines / 25KB) is loaded into every
conversation's system prompt. Individual files loaded on demand by keyword match.

**Goose approach:** `chatrecall` platform extension searches past conversations in
SQLite by keyword, grouped by session and ordered by recency. For Observatory v1,
the simpler file-based approach is preferred.

### Size limits

Index: 200 lines, 25KB. Per file: recommend < 2KB. Total: recommend < 50 files.

### What NOT to save

Code patterns, architecture, file paths, git history, debugging solutions — all
derivable from project state.

---

## 7. Subagent orchestration (FUTURE SCOPE)

Observatory does not implement subagents until after Phase 5.

**Spawning:** coordinator spawns workers with own message history, abort
controller (child of parent's), and tool subset. Each worker prompt is
self-contained — "based on your findings" is an anti-pattern.

**Isolation:** each writing worker gets its own git worktree. Read-only workers
share the main worktree.

**Result passing:** structured notifications (task ID, status, summary, usage).

**Cancellation:** parent abort propagates to all children. Child abort does not
affect parent.

**Goose:** 4-phase workflow (Research → Synthesis → Implementation →
Verification). Workers are fire-and-forget.

---

## 8. Recovery

### Crash recovery

The append-only JSONL transcript is the crash-recovery mechanism. On restart: load,
filter (§3 resume filtering), resume from cleaned state.

### Retry and backoff

| Condition | Action |
|---|---|
| HTTP 429 | Retry after `Retry-After` header, or exponential backoff |
| HTTP 5xx | Exponential backoff: 500ms base, 2× multiplier, 60s cap, max 10 |
| HTTP 529 | Foreground only; background tasks fail immediately |
| Network error | Treat as 5xx |
| HTTP 401 | Do not retry; report to user |
| Context overflow | Compact, retry once |

**Goose:** `RetryConfig` with max 3 retries, 1s initial, 2× backoff, 30s max.
`transient_only` flag restricts to `ServerError`, `NetworkError`, `RateLimitExceeded`.

### Partial stream handling

Interrupted mid-token: discard incomplete assistant message. On resume, the
orphaned-message filter removes the partial turn. Incomplete tool-call JSON fails
validation and is reported as an error to the model.

---

## A. Phased implementation priorities

### Phase 2: Chat parity

| Spec | Test cases | Open reference |
|---|---|---|
| Turn loop: 6 states, terminal enum | Normal completion; user interrupt; max turns; network error retry→success; retry exhaustion→failure | Goose `StateMachine` pipeline |
| Event vocabulary: `turn_started`, `text_delta`, `reasoning_delta`, `usage`, `turn_finished{reason}`, `error` | Each type in correct order; `turn_finished` exactly once; usage sums correctly | Observatory D3 |
| Session JSONL with locking | Concurrent writes; resume after clean shutdown; resume after crash; orphaned filtering | Goose `SessionManager` |
| Compaction with circuit breaker | Threshold trigger; circuit breaker after 3 failures; images stripped | Goose `CompactionOperation` |
| Retry/backoff for Ollama | Transient→retry→success; persistent→exhaustion; abort interrupts loop | Goose `RetryConfig` |
| Graceful shutdown: 3 phases + failsafe | Cleanup runs; cleanup hangs→failsafe fires; child processes killed | Goose `kill_on_drop(true)` |

### Phase 3: Models and telemetry

| Spec | Test cases | Open reference |
|---|---|---|
| Capability record from `/api/show` | Parse response; handle missing fields; cache with stale fallback | Goose discovery |
| Per-turn telemetry: tokens, TTFT, tok/s, stop reason | Fields populated from Ollama response; accumulation across turns | Observatory D3 |

### Phase 4: Tools, skills, permissions

| Spec | Test cases | Open reference |
|---|---|---|
| Tool definitions with fail-closed defaults | Missing `is_read_only` defaults write; missing concurrency defaults serial | Goose tool execution |
| Concurrent batching (reads parallel, writes serial) | Two reads parallel; write alone; sibling failure cancels batch; timeout kills child | Goose `ToolDeferralOperation` |
| Three-layer permissions: deny > ask > allow | Deny blocks even with allow; ask prompts; `dont_ask` denies; denial tracking prevents loops | Goose `PermissionLevel` |
| Tool output size limit (200K chars) | Small passes; large spills to file; write failure falls back to truncation | Goose `large_response_handler` |
| Skills: token-budgeted prompt snippets | Loaded within budget; over-budget rejected; audit log | Reference pack |
| Memory: file-based with MEMORY.md index | Write, verify file+index; recall by keyword; index < 200 lines | Reference pack memdir |

### Phase 5: ACP harness (OpenCode)

| Spec | Test cases | Open reference |
|---|---|---|
| Process supervision via Job Object, kill-on-exit | Child dies on parent exit; cancel mid-tool; orphan detection | Goose ACP, `kill_on_drop(true)` |
| ACP v1: session/start, session/prompt, cancel, request_permission | Full cycle; cancel mid-turn; approval→continue; denial→agent sees | Goose `acp/server.rs`, ACP spec |
| Thread badging by source | Direct: `direct:ollama`; harness: `harness:opencode`; UI distinguishes | Observatory D2 |

---

## B. What to defer

| Item | Reason |
|---|---|
| Subagent orchestration | Phase 7+; tool loop must be solid first |
| Cloud providers / OAuth / credential pools | No use case until explicit opt-in |
| Vector search for memory | Keyword search sufficient for v1 |
| Hook system (pre/post tool events) | Add when extensibility requested |
| Tool search / deferred loading | <10 tools; no benefit yet |
| Auto-mode classifier for permissions | Needs training data; manual approval sufficient |
| Smart model routing | No multi-model support in Phase 2–5 |
| Settings migration framework | Low config volume; manual until v2 |

---

## C. What to reject, and why

| Pattern | Reason |
|---|---|
| **Global mutable AppState (~100 fields)** | Keep state structs small and domain-specific in Rust. One god object defeats borrow-checking |
| **Provider registry (5 entity types)** | One provider (Ollama). One `ChatProvider` trait. Add registry when second provider arrives |
| **Event sourcing / CQRS** | Single-user desktop app. Append-only JSONL is sufficient |
| **gRPC bidirectional streaming** | ACP v1 is JSON over stdio. gRPC adds heavy dependency for no benefit |
| **Daemon/supervisor architecture** | Single-process Tauri app. No daemon needed |
| **Cost tracking with USD pricing** | Local inference has no per-token cost. Track token counts and wall-clock time |
| **Terminal UI framework patterns** | Observatory uses a webview, not a terminal |
| **Remote sessions / SSH / WebSocket reconnect** | Local desktop app. Use case doesn't exist |
| **Credential pool with rotation** | Localhost Ollama, no auth. Unnecessary |
| **SDK AsyncLocalStorage isolation** | Node.js pattern. Rust uses owned state per session |
| **PID-file session discovery** | Single-process app; no sibling sessions |

---

## Sources

- **Goose** (Apache-2.0): a local copy of `goose-1.62.0` — `crates/goose/src/agents/state_machine/`, `crates/oi-kit-agent/src/operation.rs`, `crates/oi-kit-agent/src/compaction/`, `crates/goose/src/config/permission.rs`, `crates/goose/src/agents/active_run.rs`, `crates/goose/src/agents/large_response_handler.rs`, `crates/goose/src/session/session_manager.rs`.
- **Codex** (Apache-2.0): `github.com/openai/codex` — Rust agent loop, `turn/interrupt`, `requestApproval`.
- **OpenCode** (MIT): `github.com/opencode-ai/opencode` (Go, archived) — SQLite sessions, 95% context auto-compact, three-option permission dialog.
- **ACP v1:** `agentclientprotocol.com/protocol/v1/`.
- **Observatory:** `2026-12-08-unified-architecture-review.md`, `2026-12-08-providers-and-harnesses.md`.
