# Observatory — development roadmap

*Living plan, revised as work lands. Status words match the in-app badges. Last revised
2026-12-24. Direction and principles: `docs/VISION.md`. Day-to-day state: `docs/HANDOFF.md`.
Where new features live: `docs/architecture/2026-12-10-roadmap-and-placement.md`. The order of
what comes next: `docs/architecture/2026-12-24-roadmap-research.md`.
Deferred items: `docs/BACKLOG.md`. What changed: `CHANGELOG.md`.*

## Direction change (2026-12-08)

I decided Observatory will absorb the LOCAL web chat app and become one all-in-one
workstation. The architecture review
(`docs/architecture/2026-12-08-unified-architecture-review.md`) recommends a unified Tauri 2
app with a Rust core, with its own phased plan. As amended by
`docs/architecture/2026-12-08-providers-and-harnesses.md`, the sequence is: Phase 0 spike →
1 shell and design system → 2 chat parity (on a normalised turn/event model) → 3 models and
inference telemetry → 4 tools/skills/permissions → **5 OpenCode via ACP (first external
harness)** → 6 monitoring+ → 7 agents/traces/experiments → 8 create → 9 introspection.

**Approved 2026-12-09** (Tauri, vanilla JS, Rust backend, localhost Ollama, read-only GPU).
Phase 0 is done and verified; see `docs/architecture/2026-12-09-phase0-and-reference-review.md`
for measurements and the reference-review findings that shape phases 2–5. The M-milestones
below are superseded as a sequence; their content (processes, service discovery, Ollama,
saved history, agent activity, alerts) is folded into the phases.

### Unified phases: status

| Phase | Scope | Status |
|---|---|---|
| 0 | Tauri spike: Monitor page over observatory-core, self-test, measurements | **done** (tag `milestone/phase0-tauri`) |
| 1 | Shell and design system (rail, routes, status badges), Monitor parity with egui Hardware/History, GPU via nvidia-smi, pause when minimised | **built** (tags `milestone/phase1-gpu`, `milestone/phase1-shell`); awaiting my visual acceptance. Egui parity **closed**: the egui app was retired in S7a (2026-12-09; tag `rollback/pre-egui-removal`) |
| 2 | Chat parity with LOCAL: frontend migrated, Rust Ollama client (native `/api/chat`, retry, stall timeout, cancel), atomic JSON thread storage, normalised events | **built**: 2a Ollama client, 2b storage, 2c chat, 2d-1 settings, 2d-2 attachments, 2d-3/4 skills + Developer mode + "What was sent", 2d-5 side chat / HTML preview / usage / import (tags `milestone/phase2*`). The LOCAL import was removed again in Polish C (2026-12-11): its settings key stays so old files keep their shape, and nothing reads the old folder; awaiting my real-window check, a security break-it review and the final product review |
| 3 | Models and inference telemetry (`/api/show` capabilities, TTFT, tok/s, p50/p95) | **built** in parts: the Models page (S13: installed models, fit, speed and tool tests, Discover), per-reply time to first token and tokens per second, reply versions with ‹ 1/2 › arrows (S6a), GPU temperature and power in the Monitor. Not built: p50/p95 summaries, saved history and CSV export |
| 4 | Tools, skills, permissions (fail-closed, deny > ask > allow) | **built**: skills (2d-3), the permission engine and profiles (S2b), file changes with Undo (H2), commands with approvals and permission modes (H3), another computer's separate workspace approval. Web access (D18) and MCP (D20) are designed, not built |
| 5 | OpenCode via ACP (Job Object supervision) | planned, not started. The Agents page is listed as planned |

## Earlier plan (historical)

*This section and the milestones below are the 2026-12-08 plan for the retired egui app. The
unified phases above replaced them. Kept for the record; the statuses here are not current.*

### How the sequence was chosen

1. Read-only before actions; local OS reads (L0) before network (L1) before files (L2).
2. Each milestone must make at least one page genuinely useful on its own.
3. Build a shared foundation only when the milestone in hand needs it and the next one
   will reuse it.
4. Anything that widens access, adds a dependency that is not already cached, writes to
   disk, or touches GPU waits for my decision (marked **Decision**).

## Milestones

### M0 — Foundations · *done*
Audit stages 0–5: owned background sampler, live CPU/RAM with stale marking, honest
placeholders, typed page ids with Implemented/Experimental/Planned/Unavailable status,
headless render and accessibility tests.

### M1 — In-session metric history · *done*
- A bounded ring buffer recorded by the sampler thread (about 15 minutes at 2 Hz, ~60 KB).
- A lightweight line-chart widget drawn with egui's painter (no new dependency): gaps for
  missing data, fixed 0–100 % scale, hover read-out.
- Hardware: CPU and RAM trend for the last 5 minutes.
- History page becomes *Experimental*: this session's CPU/RAM with min / average / max.
  Saved history stays *Planned* (see M5).
- Reused by: M2 (per-process trends), M4 (Ollama memory), M7 (alerts).

### M2 — Processes and AI workload detection · *no decision needed (L0)*
- Extract the sampler's thread / stop / join machinery into a reusable background worker.
- Process monitor on its own worker every 2 s: name, PID, CPU share, memory. Never reads
  command lines or environment (they can hold secrets).
- Recognise known AI and monitoring tools by executable name (Ollama, LM Studio, llama.cpp
  server, koboldcpp, Prometheus, Telegraf, Perses, agent CLIs), labelled "detected by process
  name".
- Hardware → Process memory section; Workbench → Process Inspector (*Experimental*);
  Mission Control → Active workloads.

### M3 — Local service discovery without connecting · *small decision*
- Listening TCP ports and the owning process (Windows `GetExtendedTcpTable`), so the app can
  say "Ollama appears to be listening on 11434" without opening a connection.
- Workbench → Port Inspector, Systems → Services.
- **Decision:** adds `windows-sys` as a direct dependency (already in the lockfile via eframe,
  so no download is needed).

### M4 — Ollama, read-only · *Decision required (L1)*
- `GET /api/version`, `/api/tags` (installed models), `/api/ps` (loaded models and the memory
  each uses) on `127.0.0.1:11434` only, from a background worker, every few seconds.
- Observe → Models, Integrations → Ollama card, Mission Control → loaded models. `/api/ps`
  also gives per-model VRAM use without needing GPU telemetry.
- **Decisions:** (a) allow loopback-only, read-only HTTP (first network code in the app);
  (b) dependencies: `serde_json` and a small HTTP client need one online `cargo fetch`, or a
  ~150-line hand-written loopback HTTP/1.1 GET plus a minimal JSON reader with no new crates.
  Recommendation: (a) yes, loopback only, fixed allow-list of ports; (b) `serde_json` plus a
  hand-written GET (no HTTP client crate, no TLS, nothing that could reach the internet).

### M5 — Saved history · *Decision required (disk writes)*
- Persist downsampled metrics (and later events) to a local file with retention limits.
- Enables History (*Implemented*), Timeline, Recent Activity, Alerts over time.
- **Decisions:** storage location (e.g. `%LOCALAPPDATA%\Observatory`), format (simple
  append-only files vs SQLite, which adds a C library), default retention.

### M6 — Agent activity · *Decision required (L2, privacy)*
- Read session metadata from local agent tools (Claude Code, Codex, OpenCode / T3): which
  sessions ran, when, in which project, how many tool calls and tokens.
- **Decision:** which sources, and metadata only vs message content.

### M7 — Evidence-based alerts and System Doctor
Threshold and change detection over history (RAM pressure, sustained CPU, service went
down, stale sampler), each alert linking to its evidence. Needs M1, better with M5.

### M8+ — Further read-only integrations
Prometheus (the stack in the parent `Observatory` folder), ComfyUI queue, then Library
catalogues. Then, much later and one at a time: L3 actions and the Laboratory.

## On hold

- ~~GPU / VRAM telemetry~~: approved 2026-12-09 as read-only (`nvidia-smi`), Phase 1.
- ~~Stage 6 licence and third-party notices~~: decided. Observatory is MIT or Apache-2.0, and
  the third-party notices ship with it.
- **Major architectural changes** — e.g. a plugin system, async runtime, database engine.

## Progress log

*This log stops at 2026-12-09. Later progress is in `CHANGELOG.md` and `docs/HANDOFF.md`.*

| Date | Milestone | Result |
|---|---|---|
| 2026-12-08 | M0 | Stages 4 and 5 committed; 46 tests pass |
| 2026-12-08 | M1 | Session history, Hardware trends, History page (Experimental); 54 tests |
| 2026-12-08 | — | Architecture review and shell mockup; awaiting my decision |
| 2026-12-08 | — | Providers/harnesses addendum (T3 Code, OpenCode, ACP, Codex); awaiting my review |
| 2026-12-09 | — | I approved the unified architecture; goose, oi-kit and reference-pack reviews; clean-room harness spec |
| 2026-12-09 | Phase 0 | Tauri Monitor page live; 195 MiB private, 6–7 % of one core idle, data in 2.4 s; core crate split |
| 2026-12-09 | Phase 1 (part) | GPU + VRAM live via supervised nvidia-smi loop (job object, no orphans on crash); 63 Rust + 15 UI tests; ~224 MiB, 6.8–7.9 % of one core idle |
| 2026-12-09 | Phase 1 | Shell: rail from area registry, Roadmap page, Ctrl+K palette, 1/5/15-min Monitor window; 21 UI + 63 Rust tests; idle unchanged |
| 2026-12-09 | Phase 1 charts | hover crosshair shared by four charts, tooltips, bucketing with min–max band, Fit zoom, session-start marker; idle 7.4 % of one core |
| 2026-12-09 | Phase 2b | observatory-chats: LOCAL v1 chat files byte-for-byte (own JSON writer matching `JSON.stringify(v,null,2)`), lossless unknown fields, atomic writes, per-chat locks, search, copy-only import; 20 tests; 112 Rust tests total |
| 2026-12-09 | Phase 2d | settings, attachments (pdf.js text-only), skills, Developer mode, "What was sent", side chat, sandboxed HTML preview, usage, import from LOCAL; e2e chat self-test; local log; NSIS installer; 279 Rust + 92 UI tests; idle 6.9 % of one core |
| 2026-12-09 | Phase 2c | Chat page ported from LOCAL (Markdown without innerHTML, streaming at most one redraw per frame, stop/edit/regenerate, grouped list, search, rename, delete, model picker) + ChatService/Tauri bridge streaming over a Channel; 129 Rust + 44 UI tests; idle 6.6 % of one core |
| 2026-12-09 | Phase 2a | observatory-ollama: loopback-only client, normalised events, cancel/timeouts/retry; 29 tests; live read-only check lists 25 models; 92 Rust tests total |
