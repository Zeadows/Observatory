# Observatory — vision

**Your local AI, fully in view.**

*A living document. It records the intended direction; the design is expected to change as
features are built and tried. Last revised 2026-12-17 (principles marked as goals; principles 1, 5 and 6 and the access
levels match what is built; decisions already made are recorded).*

## Purpose

Observatory is my **single, all-in-one local AI workstation**: one cohesive desktop
application through which I can converse with local models, and **observe, understand,
configure, manage and eventually operate** my whole local AI ecosystem: the workstation's
hardware, the model runtimes, the agents and harnesses doing work, creative tools, the
supporting services, and the history of all of it.

On 2026-12-08 it absorbed my separate web chat dashboard (LOCAL, "My Local AI"):
its accepted chat experience, safety rules and design work are now part of Observatory rather
than a second product. LOCAL itself is retired, and the import from it was removed on
2026-12-11. The finished app provides: a
complete conversational interface; local model discovery, configuration and management;
hardware and inference monitoring; agents, subagents, tools and workflows; image, video,
audio and other creative capabilities; session history, memory, prompts and context
management; experiments, benchmarks, traces and diagnostics; model introspection and
activation visualisation where technically possible; and unified settings, permissions,
storage and state.

Direct conversational inference (local models, on this PC or another computer I run) and
external agent harnesses (OpenCode first, others later) are distinct but complementary
capabilities. Both appear in one conversation history that Observatory owns. Observatory
integrates agent harnesses; it does not become an agent framework itself.

How it will be built is set out in
`docs/architecture/2026-12-08-unified-architecture-review.md`: one Tauri 2 app with a Rust
core, which I approved on 2026-12-09.

It should be a genuinely useful daily tool, not a dashboard that looks busy. A page earns
its place by answering a real question ("what is using my RAM right now?", "which models
are loaded?", "what did my agents do this afternoon?") faster and more honestly than the
alternatives (Task Manager, terminal commands, scattered web UIs).

## Principles

These are the goals I build towards, not guarantees that every part already meets. What the
app does today, and what it promises, is in the README.

1. **Local-first, offline-capable.** By default everything runs on the workstation: no cloud
   services, no accounts, no telemetry. The app builds and runs with no internet connection
   once it is prepared. It reaches beyond this PC only in cases it has explained first: Ollama
   on another computer I add, a model search I start, a model download I start (Ollama fetches
   it), the Ollama installer when I click Install, programs a Coding chat runs (they can reach
   the network like any program I start), and the update check, which starts only after it has
   been explained and can be turned off. The README lists every case.
2. **Observe before operate.** Read-only features come first. Actions (starting services,
   pulling models, running experiments) come later, one at a time, each behind explicit
   approval and a clear undo or confirmation.
3. **Honest by construction.** Every page and feature carries a status — *Implemented*,
   *Experimental*, *Planned* or *Unavailable* — and the screen agrees with it. Missing data
   shows a dash, never a zero. Old data is marked stale. Every number says where it came
   from. No enabled control without a working action behind it.
4. **Lightweight and responsive.** Never query hardware, files or services on the UI thread.
   Sample at modest rates, repaint only when something changes, keep memory bounded. The
   app should be something you can leave open all day without noticing its cost.
5. **Private by default.** Read the minimum needed. Never read credentials or process command
   lines. Read environment variables only where a feature needs them: folder locations, and
   the short allow-list passed on to programs Coding runs (`dev/commands.rs`). Content that may be sensitive (agent transcripts,
   prompts) is only read after I opt in to that source.
6. **Modular, not over-built.** Shared foundations (background workers, freshness rules,
   formatting, status badges, charts) are built when a second user of them is in sight, not
   for hypothetical futures. Few dependencies, permissively licensed where possible: the few MPL-2.0 crates are used
   unmodified and listed in `THIRD-PARTY-NOTICES.md`.
7. **Looks and feels good.** Visual quality is a requirement, not polish for later: a token-
   based design system, considered typography, designed empty/loading/error states, and every
   screen reviewed from real renders at small and large window sizes.
8. **Verified, not claimed.** A feature is done when tests pass *and* its real behaviour has
   been checked. Reports say what was verified and what was not.
9. **Transparent first** (2026-12-09). Nothing happens behind my back. The app
   can always show what it did and why:
   - exactly what was sent to a model (system prompt, history, options, attachment text,
     skills, lookups) and what came back, including timings and token counts
   - where every file it writes lives, with the log one click away
   - which setting caused a behaviour
   Defaults are explained where they are chosen. No hidden prompts, no silent retries or
   fallbacks: a retry, a trimmed history or a skipped file is shown.
10. **Fully customisable, within reason** (2026-12-09). I can shape the app:
    theme and density, which pages and panels show, prompts, per-model options, keyboard
    shortcuts, and the defaults for new chats. Every setting has a visible default and a
    reset. "Within reason" means:
    - no setting may break the other principles (no turning off the CSP or the safety checks,
      and nothing reaches another computer or the internet without first saying what is
      sent)
    - no option without a real use behind it
    - settings stay grouped and searchable rather than sprawling
11. **Get the most out of local models, with no waste** (2026-12-11). Observatory aims
    to make whatever model a user runs as capable as it can be: tools, knowledge, context and
    checks that empower it, each offered as an option rather than forced on.
    - Every token sent must earn its place. Keep prompts, tool lists and context lean: load
      skills, tools and knowledge only when the task needs them, and keep the prompt start
      stable so the model's cache is reused.
    - Measure, don't assume. A feature that adds tokens or time shows its cost, and the bench
      checks that it improves results rather than only adding bulk.
    - The app itself stays light (principle 4).
    - Efficiency means tokens, time to first word and memory together. Extras must not crowd
      the chat model out of graphics memory (for example a second model loaded for search).
    - Defaults do the most work: fit them to the user's hardware and model size automatically,
      so options are for those who want them.
    - Fit the model: smaller models get shorter prompts, fewer tools and less context. Effort
      levels scale with model size and the model's tool format.
    - Degrade gracefully: if an extra can't run, the chat still works and one plain line says
      what was skipped (principle 9).

## Access levels

Each step up widens what the app touches, so each new step needs my approval.

| Level | What the app may do | Examples | Status |
|---|---|---|---|
| L0 | Read local OS information | CPU, RAM, GPU and VRAM, disk space | **In use** |
| L1 | HTTP to known services on `127.0.0.1` | Ollama | **In use** (Ollama). Prometheus and ComfyUI are future |
| L2 | Read local files I point it at | Coding's workspace folders, files I attach | **In use** (per folder) |
| L3 | Perform actions with explicit confirmation | change files, run commands, start Ollama, download a model | **In use**, each behind an approval or a mode I confirmed |
| L4 | Talk to other machines | Ollama on another computer, model search, model downloads (through Ollama), the Ollama installer, the update check; programs Coding runs can also reach the network | **In use**, each explained first; the update check can be turned off. A Machines page is future |

## What the workspaces become

*The proposed unified layout regroups these into task-centred areas (Chat, Models, Monitor,
Agents, Create, Lab, Library, Settings); see the architecture review §6.*

- **Overview** — Mission Control: one glance at machine health, running AI workloads, loaded
  models, active agents and anything that needs attention. Alerts and Recent Activity are
  derived from evidence the other pages collect.
- **Observe** — the core. Hardware, Models, Agents, Creative (ComfyUI), Timeline, Traces and
  History: live and historical views of everything running on the workstation.
- **Laboratory** — reproducible experiments: benchmarks for inference speed, model quality,
  agent reliability and prompts. Depends on L3 (running things) and persistent history.
- **Workbench** — focused inspection tools: processes, ports, logs, JSON, tokens, git,
  configuration. Read-only versions first.
- **Library** — the catalogue of models, prompts, skills, profiles, datasets and results the
  workstation accumulates.
- **Systems** — integrations, services, machines, permissions, storage and settings: how
  Observatory connects to things and what it is allowed to do.

## Not now

Plugin systems, web access for the model (designed in D18), MCP servers on another computer
(local ones are the plug-ins of D20) and external agent harnesses. These are not rejected;
they wait their turn in the roadmap. Paid cloud model services are out of scope: Observatory stays local and open source. Already
decided and built: read-only GPU/VRAM telemetry, file changes and
commands behind approvals, Ollama on another computer, and the licence (MIT or Apache-2.0).
