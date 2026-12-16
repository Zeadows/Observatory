# Addendum: inference providers and agent harnesses

> **Historical (2026-12-17):** a 2026-12-08 recommendation, settled by the decisions in `2026-12-09-phase0-and-reference-review.md`. The current plan is `docs/ROADMAP.md`.

*2026-12-08 · amends `2026-12-08-unified-architecture-review.md` · status: **recommendation
awaiting my review**. Research only: official repositories and docs were read on the
web; nothing was cloned, downloaded, executed or added as a dependency.*

## 1. Question and short answer

Can the proposed Tauri/Rust architecture accommodate **interchangeable inference providers
and agent harnesses**, as T3 Code does, without over-building the first version?

**Yes. The architecture does not change; three things are added.**

1. **Two distinct capability kinds, not one abstraction.**
   - *Inference providers* stream a model's reply. Ollama is the provider now; cloud
     providers may come later.
   - *Agent harnesses* are external programs that run their own agent loop, tools and
     credentials. OpenCode is first.
   - Both feed **one conversation and event model owned by Observatory**.
2. **The external-harness boundary is the Agent Client Protocol (ACP) v1 over stdio.**
   - This is decided now and implemented after the foundation is working.
   - OpenCode is the first harness; it supports ACP natively (`opencode acp`).
3. **A small normalised event vocabulary is designed into the chat migration from day one.**
   Direct Ollama chat uses it immediately, so adding a harness later adds an adapter, not a
   rewrite.

## 2. Evidence: what the references converge on

| Pattern | T3 Code | OpenCode | ACP | Codex |
|---|---|---|---|---|
| One adapter shape per runtime | `ProviderAdapterV2`: capabilities, open session, start/interrupt turn, respond to request, event stream; 10 drivers | — | One protocol, ~70 agents | Provider config as data (`model_providers`) |
| **Durable thread vs disposable session** | Thread survives process exit; session re-attaches | Sessions in its own SQLite | `session/load` / `resume` | `thread/start` / `resume` / `fork` |
| Turn → items with an **explicit terminal state** | `turn.terminal`: completed, interrupted, cancelled, failed | `session.execution.interrupted`, `session.idle` | `stopReason`: end_turn, max_tokens, refusal, cancelled | Turn ends completed, interrupted or failed; items go started → deltas → completed |
| **Normalised events plus the raw native log** | Both logged per thread | — | 19 `session/update` kinds | `item/*`, `turn/*` notifications |
| Capabilities declared, not assumed | Adapters declare only what works; bundled manifest plus live probes | `/api/provider`, `/api/model` | `initialize` negotiation; omitted means unsupported | `model/list` with efforts and modalities |
| **Approvals are host-presented requests**: an id plus a small decision set, always declinable; the agent enforces | Yes | `permission.asked` / `replied` | `session/request_permission`: allow_once/always, reject_once/always, or cancelled | `requestApproval`: accept, acceptForSession, decline, cancel |
| **Credentials stay with each harness** | "drives the agents you are already signed in to" | Stored in its own SQLite, plaintext | `authenticate` method | `auth.json` / keyring |
| Process lifecycle rules | Cancel waits for turn start; exit settles open requests; passive health checks | One prompt per session; exits when stdin closes | Cancel must end in `cancelled`; transport only | Child over stdio; `turn/interrupt` |
| Usage telemetry | Per-provider usage modules | `session.usage.updated` | Context usage is stable; per-turn tokens are still a draft | `thread/tokenUsage/updated`; OTEL off by default, analytics **on** by default |

Sources: [t3code](https://github.com/pingdotgg/t3code) (`docs/internals/01_architecture.md`,
`03_providers.md`, `packages/provider-core/src/server/ProviderAdapter.ts`);
[OpenCode docs](https://opencode.ai/docs/acp), [server](https://opencode.ai/en/docs/server),
[permissions](https://opencode.ai/docs/permissions);
[ACP overview](https://agentclientprotocol.com/protocol/v1/overview.md),
[prompt turn](https://agentclientprotocol.com/protocol/v1/prompt-turn.md),
[tool calls](https://agentclientprotocol.com/protocol/v1/tool-calls.md),
[agents](https://agentclientprotocol.com/get-started/agents.md),
[Rust SDK](https://github.com/agentclientprotocol/rust-sdk);
[Codex](https://github.com/openai/codex), [app-server](https://learn.chatgpt.com/docs/app-server),
[config](https://learn.chatgpt.com/docs/config-file/config-advanced).

### Why ACP rather than OpenCode's HTTP server

OpenCode offers two integration surfaces.

**`opencode serve`: HTTP with an event stream.**
- 205 operations, many marked experimental.
- A V2 redesign just moved every route.
- The live event stream drops events under load.
- It is a localhost server that needs a password Observatory would have to manage.

**`opencode acp`: stdio.**
- No network port and no password.
- The process lives exactly as long as Observatory's pipe to it.
- It follows a stable, versioned spec governed by Zed and JetBrains (Apache-2.0).
- The same code later drives Gemini CLI natively, and Codex and Claude through maintained
  adapters.

**The cost of choosing ACP:**
- Fewer features: no revert or diff API, one prompt per session, and no replay on resume.
- The usage reporting OpenCode sends over ACP follows a draft spec.

For a single-user, security-conscious workstation, ACP is the better first boundary.
`serve`-only features can be added later as an OpenCode-specific extra if they prove
necessary.

### Why direct chat is not wrapped as an ACP agent

ACP's negotiation, authentication and session machinery mean nothing for an in-process HTTP
call to Ollama. Ollama also reports exact per-reply token counts, which ACP v1 cannot carry
yet.

So direct chat implements Observatory's own small event model. That model is designed so
everything ACP sends maps into it without loss.

## 3. Decisions necessary now

These shape the chat migration (Phase 2), so they must be settled before it starts.

| # | Decision | Why now |
|---|---|---|
| D1 | **Providers and harnesses are separate kinds** behind one conversation model. A provider streams tokens and Observatory runs the tool loop (LOCAL's existing loop). A harness runs its own loop and Observatory presents its output and approvals. | Stops a lowest-common-denominator abstraction from bending either kind |
| D2 | **Observatory owns the durable thread record.** Each thread, turn and message records its source (`direct:ollama` or `harness:opencode`), model and usage. A harness session is an attachment referenced by id and is allowed to be lost. | Cheap now (fields in LOCAL's v1 chat file), expensive to retrofit |
| D3 | **One normalised event vocabulary, sent over a Tauri Channel per turn:** `turn_started`, `text_delta`, `reasoning_delta`, `tool_call` (started/updated/completed/failed), `approval_requested` / `approval_resolved`, `usage`, `turn_finished{completed \| cancelled \| failed \| max_tokens \| refused}`, `error`. LOCAL's current NDJSON events (start, delta{content, thinking}, skill, lookup, done, error) map onto it almost one-to-one. | It is the contract between the Rust core and the UI; changing it later touches both sides |
| D4 | **ACP v1 over stdio is the external-harness boundary**, implemented in the Rust core only. The webview never spawns processes, so Tauri's shell plugin is not enabled for the frontend. | Sets the security boundary before any process code exists |
| D5 | **Observatory never stores or reads third-party credentials.** Harnesses use their own logins. Optional future cloud providers would use the OS keyring with explicit opt-in, decided when that work starts. | Fixes the privacy rule ahead of any provider code |

## 4. Minimal boundaries to build during the migration

Just enough that adding a harness later is additive.

- **`ChatProvider` trait with exactly one implementation, Ollama:** `models()` with
  capabilities, `stream_turn(request, sink, cancel)` → `TurnOutcome`. No registry, no plugin
  loading, no second implementation until one is needed.
- **Per-model capability record** from Ollama's `/api/show`: vision, tools, thinking and
  context length. It replaces LOCAL's hardcoded `KNOWN_MODELS` and drives the UI toggles
  LOCAL already has (think switch, image attach). Capabilities are read, never assumed from
  the name.
- **Per-turn inference telemetry recorded with each reply:** model, prompt and output tokens,
  time to first token, tokens per second, stop reason. LOCAL already stores most of these.
  It feeds Monitor's inference metrics and later history.
- **`protocol` module** (a module, not a separate crate) holding the event and thread types.
  The JS side mirrors them by hand, with a round-trip test. Generated TypeScript types
  (ts-rs/specta) wait until the type count justifies a dependency.
- **The approval request type exists in the event model**, but no approval UI is built until
  the first harness. LOCAL's tools are read-only and need none.
- **Process supervision follows the existing sampler pattern:** an owned handle and a
  joinable shutdown. It is reused for harness processes when they arrive; nothing generic is
  built in advance.

## 5. Later: implement after the consolidated foundation

1. **OpenCode via ACP**, the first harness, after chat parity, models and permissions:
   - Spawn `opencode acp` from Rust with every client capability off, so OpenCode uses its
     own tools.
   - Support prompt, streaming, cancel and permission requests, with threads badged by
     source.
   - Startup check that the expected OpenCode version is installed.
   - Its process appears in Monitor.
   - Needs approval of the `agent-client-protocol` crate (Apache-2.0, 1.0) at that time.
2. Harness session listing and resume (`session/list`, `session/load`), usage updates and
   model and mode selection through ACP config options.
3. Further ACP harnesses: Gemini CLI (native), Codex (`codex-acp` adapter), Claude
   (`claude-agent-acp` adapter). Each is mostly a launch command plus testing.
4. Optional cloud inference providers as a second `ChatProvider`: explicit opt-in, keyring
   credentials, an allow-listed host, clearly badged as leaving the machine.
5. MCP servers passed to harnesses, git worktrees per agent thread, subagent display, ACP
   v2.

## 6. Unnecessary: explicitly out of scope

- **T3-style infrastructure:** event sourcing, orchestrator or outbox, a separate server
  process with WebSocket RPC, reconnect supervision.
- **Over-generalising registration:** multiple instances per harness, plugin or dynamic
  loading, a provider registry or dependency-injection layer.
- **A custom agent framework or orchestration engine.** LOCAL's bounded read-only tool loop is
  migrated; nothing more is built.
- **Fake integrations:** wrapping Ollama as a fake ACP agent; using OpenCode's TypeScript SDK
  (it would bring Node back).
- **Running other tools' machinery:** OTEL exporters, analytics, bundled installers or
  updaters for harnesses; managing harness logins or reading their credential files.
- **Codex's crate split and app-server integration.** Its own docs mark app-server as
  experimental and not for production; Codex can come later through ACP.

## 7. Risks

| Risk | Mitigation |
|---|---|
| **ACP v2 is in preview** and may churn | Target v1; the SDK negotiates the version per connection |
| **OpenCode's defaults are permissive.** Everything is allowed except `.env` reads, including editing outside the project. Under ACP, only "ask" rules reach Observatory | Before enabling it, I need to decide whether to write an OpenCode permission config (ask for edit, shell, outside-directory access). Until then, OpenCode is labelled Experimental and offered only on projects I pick |
| **OpenCode and Codex make outbound calls by default** (model catalogue, update checks, sharing, Codex analytics), which conflicts with offline-first | Observatory starts the harness with documented opt-out switches (to be confirmed for OpenCode V2) and shows the harness as "may use network" |
| **Harness credentials are stored in plaintext** in their own files | Observatory never reads those locations; this is recorded in the permissions page |
| **Orphaned child processes on Windows** after a crash or cancel | Put harness processes in a Windows Job Object so they die with Observatory; test kill-on-exit and cancel during a tool call |
| **Wrong cancel timing** (T3: cancel before "turn started" strands a session) | The state machine only allows cancel after `turn_started`, and settles pending approvals as cancelled |
| **Scope creep** toward an agent platform | §6 boundaries; every harness feature is gated behind the foundation phases |

## 8. Effect on the plan

- **Phase 2 (chat parity)** now explicitly includes D2 and D3 and the §4 boundaries. That is a
  small amount of extra work, because LOCAL's events and stats already map onto them.
- **Phase 3 (models)** includes capability records and per-turn inference telemetry.
- **Phase 4 (tools, skills, permissions)** designs the permission model so that a harness's
  approval requests can later be presented by the same UI.
- **New Phase 5: OpenCode via ACP**, after Phases 1–4 are accepted. The old Phases 5–8 shift
  by one.
- **My remaining decisions for Phase 5:** the ACP crate dependency, writing
  an OpenCode permission config, and the network opt-out policy for harnesses.
