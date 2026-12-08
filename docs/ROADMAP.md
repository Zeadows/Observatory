# Observatory — development roadmap

*Living plan, revised as work lands. Status words match the in-app badges. Last revised
2026-12-08. Direction and principles: `docs/VISION.md`. Day-to-day state: `docs/HANDOFF.md`.*

## Direction change (2026-12-08)

The owner decided Observatory will absorb the LOCAL web chat app and become one all-in-one
workstation. The architecture review
(`docs/architecture/2026-12-08-unified-architecture-review.md`) recommends a unified Tauri 2
app with a Rust core, with its own phased plan. As amended by
`docs/architecture/2026-12-08-providers-and-harnesses.md`, the sequence is: Phase 0 spike →
1 shell and design system → 2 chat parity (on a normalised turn/event model) → 3 models and
inference telemetry → 4 tools/skills/permissions → **5 OpenCode via ACP (first external
harness)** → 6 monitoring+ → 7 agents/traces/experiments → 8 create → 9 introspection. **Until the owner decides, M2 onwards below are paused.** Their content
(processes, service discovery, Ollama, saved history, agent activity, alerts) carries over
into those phases whichever architecture is chosen; the Rust parts carry over unchanged.

## How the sequence was chosen

1. Read-only before actions; local OS reads (L0) before network (L1) before files (L2).
2. Each milestone must make at least one page genuinely useful on its own.
3. Build a shared foundation only when the milestone in hand needs it and the next one
   will reuse it.
4. Anything that widens access, adds a dependency that is not already cached, writes to
   disk, or touches GPU waits for the owner's decision (marked **Decision**).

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

- **GPU / VRAM telemetry** — needs a reviewed approach (NVML, DXGI or PDH GPU counters).
- **Stage 6 licence and third-party notices** — owner decision, deferred.
- **Major architectural changes** — e.g. a plugin system, async runtime, database engine.

## Progress log

| Date | Milestone | Result |
|---|---|---|
| 2026-12-08 | M0 | Stages 4 and 5 committed; 46 tests pass |
| 2026-12-08 | M1 | Session history, Hardware trends, History page (Experimental); 54 tests |
| 2026-12-08 | — | Architecture review and shell mockup; awaiting owner decision |
| 2026-12-08 | — | Providers/harnesses addendum (T3 Code, OpenCode, ACP, Codex); awaiting owner review |
