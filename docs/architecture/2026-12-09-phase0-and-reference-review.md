# Phase 0 result and reference review

> **Historical (2026-12-17):** the decision record for Phase 0. What was built since is in `docs/ARCHITECTURE.md` and `CHANGELOG.md`.

*2026-12-09 · status: **decision record**. Builds on
`2026-12-08-unified-architecture-review.md` and `2026-12-08-providers-and-harnesses.md`.
Detailed clean-room specs for phases 2–5: `research/2026-12-09-harness-patterns-spec.md`.*

## 1. My decisions (2026-12-09)

Approved: the unified architecture and migration roadmap; **Tauri 2, vanilla JavaScript (no
build step), Rust backend, localhost-only Ollama, read-only GPU telemetry**, subject to the
existing safety rules and prototype verification. Both original apps stay preserved
(`master` for the egui app; LOCAL's folder is never modified), every milestone gets a
rollback tag, and every milestone is verified.

## 2. Phase 0 spike: verified

Branch `phase0-tauri-spike`, tag `milestone/phase0-tauri` (rollback: `rollback/pre-tauri`).

| Check | Result |
|---|---|
| Build | Tauri 2.13.0 / tauri-build 2.8.0 builds offline from the cached lockfile; release exe 9.2 MB |
| Licences (362-package Windows graph) | No GPL/AGPL. Five MPL-2.0 crates (cssparser, cssparser-macros, dtoa-short, option-ext, selectors) used unmodified, which MPL allows. Record in Stage 6 notices |
| Security shape | Strict CSP (no inline script or style, `connect-src` IPC only), prototype freeze, explicit 3-command allow-list, no shell/fs/http plugins, no open port |
| Real data on screen | Hidden self-test: the page renders live CPU and RAM values and chart points 2.4 s after launch |
| Memory (release) | 7 processes, ~195 MiB private / ~366 MiB working set. egui equivalent ~158 MiB private, so the web shell costs ~40 MiB |
| Idle CPU (release) | 6–7 % of one core (~0.4 % of this 16-thread machine). WebView2 with an empty page: 0.9 %. The Rust core: ~0.2 % |

**Lesson kept as a rule:** the first version rebuilt both SVG charts every second and
animated bar `width`; that cost 9–12.5 % of a core. Live views now build their DOM once and
update attributes or text only when the value changed, and animate with `transform` or
`opacity` only. The self-test's `OBSERVATORY_SELFTEST_IDLE_SECS` measures this; re-run it
when adding a live page. Pausing updates while the window is minimised is a Phase 1 item.

Conclusion: the Tauri route meets "lightweight" and is confirmed for Phase 1 onwards.

## 3. Reference review findings

Three sources were reviewed for patterns. None of their code is built, run or copied.

- **goose 1.62.0** (Apache-2.0, Rust): the most directly useful.
- **oi-kit-inference 0.1.0** (MIT/Apache-2.0, ~975k lines, native MLX/CUDA build).
- **`final` reference pack**: analysis docs plus TypeScript excerpts derived from a
  proprietary agent CLI. It ships with no licence file. The licence has been reported as lost. Until it is produced, it is used **for behavioural analysis only**: Opus 4.6
  subagents read it, and their output is prose specifications. No verbatim code enters this
  repository, and every adopted pattern is cross-checked against an open-licensed
  implementation (goose, Codex, OpenCode).

### Adopted, by phase

**Phase 2: chat parity (direct Ollama)**

- Native `/api/chat` streaming, not the OpenAI-compatible endpoint.
- Read `/api/show` for context length and capabilities, and set `num_ctx` explicitly.
- Load-aware retry: up to 10 attempts, 2 s initial delay, ×1.5, capped at 15 s, abortable.
- Stall timeout armed only after the first chunk, so model load time is not a stall.
- One cancellation token per turn. Cancel produces `turn_finished{cancelled}` exactly once.
- Report time-to-first-token separately from decode tokens/s. Unknown is `None`, never 0.
- Thread storage: one JSON file per thread, written atomically (temp file then rename). This
  keeps LOCAL's format and migration simple. JSONL plus lock is reserved for long agent
  sessions if they appear, and SQLite only if search needs it.
- Graceful shutdown: one cleanup registry, failsafe exit after 5 s.

**Phase 3: models and inference telemetry**

- Capability record per model, cached with a TTL and a stale fallback when Ollama is down.
- Per-turn metrics (tokens in/out, TTFT, tok/s, stop reason). Rolling p50/p95 from a bounded
  reservoir.
- Read-only GPU via `nvidia-smi` as an `observatory-core` Collector. Missing tool or GPU shows
  "Unavailable", never zero.

**Phase 4: tools, skills, permissions**

- Tools fail closed: an undeclared tool is treated as write-capable and serial.
- Reads may run in parallel (cap 10) and writes run serially. A sibling failure cancels the batch.
- Permission precedence is deny > ask > allow, each rule recording its source. Repeated
  denials stop the loop instead of re-asking.
- Large tool output (>200k chars) spills to a file with a truncated preview.
- Cancelled tool calls get a synthetic "interrupted" result so history stays valid.
- Approval requests and answers are stored in the thread.

**Phase 5: OpenCode via ACP**

- goose's ACP client is the template: no client capabilities advertised, PATH fix-up for npm
  shims, a dropped channel means Cancelled, permission options mapped to the nearest choice,
  and `kill_on_drop`.
- Added for Windows: a Job Object with kill-on-close, so the harness and its children die with
  Observatory (goose lacks this).

### Deferred or rejected

- **Deferred:** subagents, cloud providers and credentials, hooks, vector memory, tool
  search, automatic permission classifiers, model routing.
- **Rejected:** god-object app state, multi-entity provider registry, event sourcing, gRPC,
  daemon/supervisor, USD cost tracking, remote sessions (reasons in the spec, §C).
- **oi-kit-inference** is too heavy for the core. It is the best candidate for an *optional
  separate engine* in Phase 9 (introspection: block outputs, logits, MoE routing). It cannot
  read Ollama's blob store directly; it needs a named `.gguf`. Its patterns are adopted now:
  capabilities fail closed, `None` never 0, one shared cancellation token, TTFT separate
  from decode rate.

## 4. My remaining decisions (unchanged from the addendum)

Phase 5 only: which ACP crate (or a small hand-written client), OpenCode's permission config,
and its network opt-outs. Stage 6 licence choice for this repository.
