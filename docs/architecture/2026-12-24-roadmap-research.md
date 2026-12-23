# Roadmap research and proposed order (2026-12-24)

**Status: I approved this order on 2026-12-24**, with one change: Workflows is built inside
Observatory as its own node graph that looks and works like ComfyUI's, not as a bridge to a
separate ComfyUI (see "Workflows, in the app" below). It replaces the "Order" table in
`2026-12-10-roadmap-and-placement.md`; where features live is unchanged. This note also records
the three pieces of research behind it.

## 1. What similar apps ship today

Checked against each project's own site, docs, README or releases: LM Studio, Jan, Open WebUI,
Msty, AnythingLLM, GPT4All, Cherry Studio, LibreChat and Odysseus (AGPL, ideas only).

- **Expected as basics now:** MCP, chat with documents, and web search are in every app except
  GPT4All. Branching is in five of nine. Memory and personas or presets are in most. Voice is in
  four. Scheduled background jobs and sub-agents are spreading.
- **Still rare, and Observatory has or plans them:** game mode (none of the nine), a record of
  exactly what was sent, energy per reply, model picks backed by a bench, and permission modes
  with approval cards and undo inside a chat app.
- **No longer unique:** hardware fit labels (Jan, LM Studio) and blind comparison (Open WebUI,
  Odysseus).
- **Common elsewhere, not planned here** (ranked for a gamer who is not a programmer): asking
  about the window on screen, phone access to the home PC, image generation inside chat, search
  across chats with export and backup, deep research reports, live preview of HTML and charts, a
  shareable preset library, Discord or Telegram bridges.
- **Likely low value for the effort:** model routing (a 12–24 GB card holds about one model, so
  each switch costs a reload; routers elsewhere serve teams and many providers), a full Arena
  for one person, a node editor for Workflows before a thin ComfyUI bridge exists, computer use
  (still beta elsewhere). No usage data was found, so this is judgement.

Sources: lmstudio.ai/changelog, lmstudio.ai/docs/app, github.com/janhq/jan, jan.ai/changelog,
docs.openwebui.com/features, docs.openwebui.com/features/analytics/evaluation, msty.ai/pricing,
docs.msty.ai/studio, github.com/Mintplex-Labs/anything-llm,
docs.anythingllm.com/desktop-assistant/features, github.com/nomic-ai/gpt4all,
github.com/CherryHQ/cherry-studio, github.com/danny-avila/LibreChat,
github.com/pewdiepie-archdaemon/odysseus.

## 2. Engines: Ollama and llama.cpp

- Since Ollama 0.30 (May 2026), Ollama runs GGUF models by starting llama.cpp's `llama-server`
  as its own process, with a pinned llama.cpp and its own patches. Many llama.cpp abilities reach
  Ollama users, but only those Ollama passes through.
- **Ollama has:** JSON-schema output, streaming and parallel tool calls, `think` levels,
  `prompt_eval_cached_count`, one global KV cache type, `draft_num_predict` for models that ship
  with a draft model or prediction heads.
- **Only llama-server has:** mixture-of-experts placement (`--n-cpu-moe`, likely the biggest
  gain on 8–16 GB cards), a draft model of your choice and n-gram speculation, saving and
  restoring a conversation's cache to disk, KV cache type per launch, reranking, a thinking
  budget, tool calls held to the schema (documented), router mode with load and unload endpoints.
- **Watch:** Ollama's built-in web search and fetch go through Ollama's cloud;
  `OLLAMA_NO_CLOUD=1` turns them off. llama.cpp warns that a 4-bit KV cache can substantially
  degrade tool calling. Ollama 0.40.2 upgrades older downloaded models; going back below 0.40
  means downloading again.
- **Licences:** Ollama and llama.cpp MIT; ExLlamaV3 MIT; vLLM Apache-2.0; KoboldCpp and TabbyAPI
  AGPL-3.0 (connect over HTTP only, never bundle).
- **Suggested path:** first a plain "OpenAI-compatible server" connection (address, optional
  key, model list), which covers a llama-server the user runs themselves, then detect
  llama-server through `/props` and use its extras. Manage llama-server ourselves only when users
  hit Ollama's limits.
- **Not confirmed:** whether Ollama holds tool calls to the schema, a user-chosen draft model in
  Ollama, any speed-up measured on a gaming card, whether llama-server can load Ollama's stored
  model files.

Sources: github.com/ollama/ollama/releases (v0.30.0 and later), ollama `docs/` (structured
outputs, tool calling, thinking, context length, OpenAI compatibility, FAQ), ggml-org/llama.cpp
`tools/server/README.md`, `docs/speculative.md`, `docs/function-calling.md`, pull requests 9639,
12379 and 22673.

## 3. Sandboxing the commands the agent runs

Today commands run with the account's access; protection is by policy (modes, approvals, lists).

- **What others do:** Codex CLI (Apache-2.0) uses bubblewrap plus seccomp on Linux and three
  Windows backends (Microsoft's MXC, a separate user with firewall rules after one admin prompt,
  or a restricted token). Claude Code's sandbox is off by default and its Windows side is alpha.
  Gemini CLI's is opt-in. Cursor runs its Linux sandbox inside WSL2 on Windows. Goose, OpenCode
  and Cline have no OS sandbox.
- **Step 1 (about 45–60 agent-hours with one security review):**
  - Linux: the app re-launches itself as a small helper that turns on Landlock (writes only to
    the project, the app's temp folder and approved cache folders) and a seccomp filter (no
    internet sockets unless network was approved), then starts the command. Crates: `landlock`
    (MIT/Apache), `seccompiler` (Apache/BSD). No admin, no user namespaces.
  - Windows: start commands with a write-restricted token tied to an app-specific security ID
    that has write access only to the project and an app temp folder, on a private desktop inside
    the existing Job Object. No admin. Package caches are pointed into the granted folders.
  - Each command's record says what was enforced and what wasn't. No silent fallback.
- **Step 1 doesn't stop:** reading the user's files, network use on Windows (still blocked only
  by environment settings), kernel exploits. Tests that need a localhost server fail while
  network is off.
- **Step 2 (about 40–60 agent-hours, second security review):** on Windows, MXC on supported
  Windows 11 builds or an AppContainer trial; on Linux, bubblewrap where user namespaces work,
  and Landlock read rules to hide `~/.ssh` and browser profiles.
- **Flags:** MXC (MIT) sends required telemetry to Microsoft on Windows with no off setting
  unless built from source: my decision before step 2. birdcage is GPL-3.0: avoid. bubblewrap is
  LGPL-2.0+: call the system's copy, don't ship one. Ubuntu 24.04 restricts unprivileged user
  namespaces, which breaks bubblewrap until a profile is loaded.
- **Dead ends for this app:** Docker or WSL2 as a requirement, Windows Sandbox, WDAC, Win32 app
  isolation, firewall rules or a separate user (admin), low-integrity relabelling, proxy
  variables as a "block".

Sources: github.com/openai/codex (`codex-rs/linux-sandbox`), learn.chatgpt.com/docs/sandboxing,
code.claude.com/docs/en/sandboxing, github.com/anthropic-experimental/sandbox-runtime,
github.com/google-gemini/gemini-cli (`docs/cli/sandbox.md`), cursor.com/blog/agent-sandboxing,
opencode.ai/docs/permissions, docs.kernel.org/userspace-api/landlock.html,
learn.microsoft.com (AppContainer, CreateRestrictedToken), github.com/microsoft/mxc.

## Order (approved 2026-12-24)

| # | Stage | Why here |
|---|---|---|
| 1 | **Testers' fixes** and the real-window checks of 0.6.0 | Friends are testing now |
| 2 | **5f: first everyday run, starter skills, bench-backed default model** | The north star, and bench-backed picks are something no other app has |
| 3 | **Ready for strangers:** sandbox step 1, the honest sandbox report, code signing, the README's first screen, the waiting backlog decisions; then a release | Agents that run commands need real limits before strangers use them |
| 4 | **MCP plug-ins** with the untrusted-content approval gate; web search and the offline library as presets | Expected as a basic; one stage unlocks three features |
| 5 | **Chat branching and agent replay; quick-ask hotkey with "Look at this"; search across chats and export** | Small, visible, expected |
| 6 | **Knowledge collections** | Expected as a basic |
| 7 | **OpenAI-compatible engine connection**, with llama-server extras | Opens mixture-of-experts placement and faster replies without managing an engine |
| 8 | **Project memory; Workflows part 1** (the node graph in the app, with AI boxes and image generation) | Memory is expected; images are the top missing everyday feature |
| 9 | **Tray, background jobs, sub-agents** | Heavier and security-sensitive |
| 10 | **Arena**, characters, voice | |
| 11 | **Workflows part 2** (templates gallery, more boxes), phone access, brain view (Labs), a managed llama-server, sandbox step 2 | |
| 12 | Browser use, computer use; model routing only if the bench shows it helps | |

Each stage that opens a new door (MCP, web, background jobs, phone access) includes its own
security review time.

## Workflows, in the app (2026-12-24)

I want Workflows inside Observatory, as my own software with full control: a node graph that
looks, works and feels like ComfyUI's, with templates, not a link to a separate program. This
replaces the 2026-12-11 "conductor, not a rebuild" direction for Workflows.

Licences checked on GitHub on 2026-12-24:

| Project | Licence | Use |
|---|---|---|
| ComfyUI (`comfyanonymous/ComfyUI`) and its frontend (`Comfy-Org/ComfyUI_frontend`) | GPL-3.0 | Copying code from either would make all of Observatory GPL-3.0. Not copied unless I decide to change Observatory's licence |
| litegraph.js (`jagenjo/litegraph.js`, and the `Comfy-Org/litegraph.js` fork) | MIT | The canvas library ComfyUI's graph was built on. Gives the same look and handling |
| ComfyUI workflow templates (`Comfy-Org/workflow_templates`) | MIT | Usable as templates; each names ComfyUI node types, so each needs matching boxes here |
| stable-diffusion.cpp (`leejet/stable-diffusion.cpp`) | MIT | Image generation in the app without Python, the way llama.cpp runs chat models |

**Decided 2026-12-24: Observatory stays MIT/Apache.** Workflows is built on litegraph.js and
stable-diffusion.cpp, with the MIT templates. ComfyUI and other GPL or closed programs are
studied for how they solve problems (behaviour, design, performance ideas) so my own code gets
better, the same rule as for Odysseus: ideas only, never their code, tables or text.

## Decisions

1. Arena stays as approved (Labs), placed at stage 10.
2. Model routing stays planned and is built only if the bench shows it helps on one graphics card.
3. Workflows: in the app, as above.
4. Sandbox step 1 comes before sharing more widely.
5. Brain view (watch which features of a small model light up while it answers) is a later Labs
   experiment.
