# Observatory — vision

*A living document. It records the intended direction; the design is expected to change as
features are built and tried. Last revised 2026-12-08.*

## Purpose

Observatory is a single native desktop application through which the owner can **observe,
understand, configure, manage and eventually operate** their whole local AI ecosystem:
the workstation's hardware, the model runtimes, the agents and harnesses doing work, the
supporting services, and the history of all of it.

It should be a genuinely useful daily tool, not a dashboard that looks busy. A page earns
its place by answering a real question ("what is using my RAM right now?", "which models
are loaded?", "what did my agents do this afternoon?") faster and more honestly than the
alternatives (Task Manager, terminal commands, scattered web UIs).

## Principles

1. **Local-first and offline.** Everything runs on the workstation. No cloud services, no
   accounts, no external telemetry. The app must build and run with no internet connection.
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
5. **Private by default.** Read the minimum needed. Never read credentials, environment
   variables or process command lines. Content that may be sensitive (agent transcripts,
   prompts) is only read after the owner opts in to that source.
6. **Modular, not over-built.** Shared foundations (background workers, freshness rules,
   formatting, status badges, charts) are built when a second user of them is in sight, not
   for hypothetical futures. Few dependencies, all permissively licensed.
7. **Verified, not claimed.** A feature is done when tests pass *and* its real behaviour has
   been checked. Reports say what was verified and what was not.

## Access levels

Each step up widens what the app touches, so each new step needs the owner's approval.

| Level | What the app may do | Examples | Status |
|---|---|---|---|
| L0 | Read local OS information | CPU, RAM, processes, listening ports | **In use** (CPU/RAM) |
| L1 | Read-only HTTP to known services on `127.0.0.1` only | Ollama, Prometheus, ComfyUI APIs | Proposed, needs approval |
| L2 | Read local files the owner points it at | agent session logs, model folders | Future, per-source opt-in |
| L3 | Perform actions with explicit confirmation | start/stop a service, load a model | Future |
| L4 | Talk to other machines | remote hosts on the Machines page | Future |

## What the workspaces become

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

GPU/VRAM telemetry (held for review), any write or control action, remote machines, cloud
model providers, plugin systems, and a licence choice (deferred). These are not rejected; they
wait until the read-only core is useful.
