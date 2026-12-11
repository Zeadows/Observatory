# Roadmap and where new features live (2026-12-10)

The owner approved the feature list on 2026-12-10 and left placement and order to the lead. This
document records where each feature lives in the app and when it gets built.

## Owner decisions (2026-12-10)

- **Release 0.3.0 right after H3 merges.** The owner doesn't need to test it first. The owner
  will check 0.3.0 and later builds as they come.
- **Model library inside the app:** wanted ("so easy to find and choose models for your system").
- **First-start guide:** only what isn't already covered. S8a's setup already handles Ollama, the
  background switch, model suggestions and updates. The model library upgrades its "pick a model"
  step.
- **Content safety:** what the model reads (files, command output, later web pages) is data,
  never instructions (see "Content the model reads" below).
- **Features approved for the list:** Arena, chat branching, knowledge collections, quick-ask
  hotkey, agent replay, voice, the ComfyUI link, power and heat in the Monitor, and characters.
  The lead decides placement and order.

## Where things live

The rule: **everyday things live in the chat**. Things you set up once and reuse live in
**Library**. Finding and managing models lives in **Models**. Experiments and comparisons live in
**Labs**. Live machine status lives in **Monitor**.

### Sidebar pages

| Page | What it holds | New? |
|---|---|---|
| **Chat** | Conversations, the agent, the message box with its chips (model and effort, permission mode, knowledge, character) | exists |
| **Models** | The model library: installed models, Discover, downloads, disk space, each model's settings | new |
| **Library** | Things you make and reuse: Skills (moved here from Settings), Knowledge collections, Characters, and later saved prompts | new |
| **Labs** | Experimental and comparison tools, each marked "experimental" with its own off switch: Arena, Bench, later Workflows, plus the experimental switches (draft models, helper models, cache compression) | new |
| **Monitor** | Live GPU, VRAM, loaded models, and now power, heat and energy per reply | exists |
| Settings | Preferences only; it links to pages instead of holding tools | exists |

Pages that are off or empty stay out of the way. Labs can be hidden entirely in Settings, and
the Beginner profile hides it.

### Each feature

| Feature | Where | How it looks |
|---|---|---|
| **Model library** | Models page | See below. The setup guide's model step opens a simple version of it. |
| **Chat branching** | Chat | Edit an earlier message, or press "Try again", to start a branch. A "‹ 2 / 3 ›" switcher sits on the message. A small branch tree shows in the side panel. Each branch keeps its own file changes and undo. |
| **Knowledge collections** | Made in Library, used in Chat | A "Knowledge" chip on the message box picks which collections a chat may search. Every answer shows which passages it used (transparency). Indexing is local, with `nomic-embed-text`. |
| **Characters** | Made in Library, used in Chat | Picked when starting a chat or from the chat header. Each holds a name, an avatar, instructions, and optionally a default model, effort and voice. They're built on the profiles system. |
| **Agent replay** | Chat (side panel) | A "Replay" button on an agent reply opens a timeline of every step (thinking, tool calls, diffs, commands, outputs) that you can scrub through. It reads the request record and checkpoints that already exist. |
| **Quick-ask hotkey** | Outside the window (tray) | A global shortcut opens a small floating box. Answers are saved to a "Quick asks" chat so nothing is lost. Built together with the tray Monitor (already on the backlog). |
| **Arena** | Labs | Ask once and two models answer side by side, with names hidden until you vote. Votes are kept locally and later help choose which model handles which job (H6). A scoreboard shows wins per task type. |
| **Bench in the app** | Labs | Run the Observatory Bench from the window and see the results as charts. Later. |
| **Workflows** | Labs | Big multi-step jobs as connected boxes, like ComfyUI. After H4 and sub-agents. |
| **Power, heat, energy** | Monitor | GPU temperature and watts, plus a rough energy (and optional cost) per reply. |
| **Voice** | Chat (microphone in the message box, speaker on replies) | Offline speech in and out. Needs new libraries (Whisper and Piper families), so the owner must approve them after a licence check. Later. |
| **ComfyUI link** | Chat (as a tool) and Labs (setup) | "Make an image of…" sends the request to the user's local ComfyUI and shows the result in the chat. Works only when the user turns it on and points it at their ComfyUI. Later, next to H8. |
| **App menu** | Top bar | File, Edit, View, Go and Help (from the earlier screenshots). |
| **Quick test on this PC** | Models page | A "Test on this PC" button on an installed model. It measures speed, whether the model fits on the graphics card, and whether tool calls work, in about a minute. The results are stored and shown on the model's card and in Discover's estimates. The full bench in Labs comes later. Nothing leaves the PC. |
| **Models on another computer** | Settings › Model, shown on the Models page | Point Observatory at Ollama on another PC or home server, as well as or instead of this one, for example a small model here and a big one there. Off by default. Each model shows which machine it runs on, and the request record shows where each request went. Observatory warns if the address isn't on the home network, because Ollama has no login of its own. |
| **Game mode** | Monitor (with power and heat), with a setting in Settings | Observatory notices a full-screen game or heavy graphics use by another program. It pauses any agent run at a safe point, can unload models to free graphics memory (a setting, on by default), and resumes when the game closes. It shows a notice and never cancels work silently. |
| **Background jobs** | Tray, with S18 | An agent task can keep running after the window closes. A tray notice appears when it finishes or needs a permission answer. Interrupted runs offer to continue after a restart. The permission mode still applies; background never means Bypass. |
| **"Look at this"** | Quick-ask box (S18) | Capture a window or an area of the screen and ask about it. Needs a model with vision; without one, it says so. The capture is shown before sending and saved with the quick ask, nowhere else. A screen-capture library would need the owner's approval. |
| **Voice for the agent** | Chat, with voice | Talk to the agent while it works and hear short spoken updates ("tests passed, 2 files changed"). Comes with voice. |

### The model library (Models page)

- **Installed:**
  - each model's size on disk
  - what it can do (tools, thinking, vision), from `/api/show`
  - its measured speed on this PC, from the bench and the Monitor
  - its tool profile and effort defaults (H1 and H4)
  - Delete, with a confirmation
- **Discover:**
  - Search Hugging Face GGUF models and Ollama's library.
  - Filter by "fits my PC": the file size is compared with VRAM and RAM, and the result is one
    of three labels: fits on the GPU, fits with spill-over into RAM (slower), or won't fit.
  - Each result gets a plain speed estimate.
  - Quant choices are explained in one line each (Q4_K_M and so on). Fine-tuned and distilled variants are explained the same way.
  - Licence and content-warning labels come from the model card.
  - Sharded files that Ollama can't pull are marked, with the single-file alternative suggested
    where one exists.
- **Downloads:** progress, pause and cancel, disk space checked before starting.
- **Network:** Discover is the only place the Models page goes online, and only when you open it
  and search. It says so on the page. Nothing is fetched in the background.

### Content the model reads

From H4 onwards, text that comes from files, command output, knowledge collections or (later) the
web is marked as data in the prompt. The guidance tells the model never to follow instructions
found in it. A step that was suggested by such text is labelled on the reply, for example
"suggested by text in README.md". Permission modes and the never-allowed list are the real
protection; this labelling makes it visible.

## Order

| # | Stage | Notes |
|---|---|---|
| 1 | **H3** run commands | done |
| 2 | **Release 0.3.0** | done |
| 3 | **H4** (done) agent loop, five permission modes, effort levels, content-is-data labelling | Built in parallel with **S13**, the Models page and model library (a separate part of the app), including the quick test on this PC. Done; released in 0.4.0 |
| 4 | **S14** small stage (done, in 0.4.0) | App menu, power and heat in the Monitor, game mode, models on another computer, and the Labs, Library and Models sidebar shell (Skills move to Library) |
| 5 | **H5** context engine, plus code checks while the agent works | Done: repo map, hybrid search, stable prompt start, code checks |
| 5b | **H5 part 2: lean pass**, built as **2a** (meter, Compact now, automatic compaction, token audit, embedding on the CPU; started 2026-12-11) then **2b** (Fit to this PC, cache settings, context fitting, bench efficiency score) context meter, "Compact now", automatic compaction; memory-saving defaults when Observatory starts Ollama (flash attention, 8-bit context cache, measured first); context length fitted to the graphics card; embedding model on the CPU so search never pushes the chat model out of memory; a token audit of the agent prompt and tool list per effort level, with a size breakdown in "What was sent"; a bench efficiency score (success per 1,000 tokens and per second) ; **"Fit to this PC"**: one place that reads the graphics card, memory, processor and Ollama version, then suggests context length, cache settings, where the search model runs and which model sizes fit, each with the reason, a one-click apply and a reset, and re-checks when the hardware or Ollama changes (owner favourite). Two layers: PC-wide Ollama server settings, then per-model fits (context, full or partial graphics-card fit, effort sizing) stored in the existing per-model settings; hand-set values stay unless a suggestion is accepted; remote machines are fitted to their own hardware; game mode gets a smaller "while gaming" fit | Principle 11. Done; released in 0.5.0 |
| 5c | **Polish A–C and release 0.5.1** | Fixes from the owner's first use of 0.5.0 (game mode, instructions, loaded models, pickers, model list, Fit panel, LOCAL import removed). The owner runs a 10-minute checklist before publishing |
| 5d | **Harness check (bench v2)** | Measure before changing anything. Add about 30 Aider Polyglot exercises (Python, JavaScript, Rust; seeded sample) to the 48 private tasks; 3 repetitions; pass rate with Wilson intervals and pass^3; tokens and time per pass (failures counted); tool-call errors kept apart from permission denials; time to first token; cache reuse from Ollama's `prompt_eval_cached_count` (shown as "unavailable", never 0). A run manifest (model digest, Ollama version, commit, task IDs). Paired, interleaved A/B comparison instead of "within 2 tasks is noise". Docker-based suites (SWE-bench-Live, Terminal-Bench) deferred. Settles the "faster follow-up replies" claim |
| 5e | **Harness hardening** | Only what 5d shows matters, each switched on and off on the bench. Candidates, in order: a hard completion gate with explicit end states (finished and verified, blocked, out of steps); stall recovery (repeated failing runs and no progress, not just identical calls); mechanical trimming of old tool output before summary compaction; one repair retry per malformed tool call; a whole-file fallback when edits keep failing. Also, from the owner's own Coding session (2026-12-12): commands run offline by design (`CARGO_NET_OFFLINE`, dead proxies), so a task that adds a dependency can never succeed. Add an explicit, separately approved "download dependencies" step (for example `cargo fetch`, `npm ci`; the approval says it goes online and to which registry), tell the model plainly what it can and can't run (it wrongly told the owner it had no compiler), and allow an approved release build (`cargo build --release`) so "make me an .exe" can finish. Runs that end with a failing check must not report "completed". Sources: the 2026-12-11 research (private notes), checked against primary sources |
| 5f | **Everyday tasks and starter skills** | The north star (owner, 2026-12-12): someone with a typical gaming PC downloads Observatory, asks for an everyday thing ("a simple Rust desktop calculator I can build to an .exe", "a Python script that renames my photos by date", "a small web page") and gets a working result in one go, without configuring anything. **Measure it:** an "everyday" bench suite of 10–15 such requests, graded end to end (it builds, it runs, the artifact exists), run on the owner's PC as the reference gaming PC. **Raise it:** a curated pack of starter skills (Rust GUI with eframe, Rust CLI, Python script, web page, and others the suite shows are needed), each with a known-good template and pinned versions and each proven on the suite; skills chosen automatically from the request (shown in What was sent, never hidden); the default model and effort for coding picked from the bench results for the user's hardware. Builds on 5e (approved downloads, release builds, the finished check) |
| 6 | **S15** chat branching and agent replay | Both build on H4's run records and H2's checkpoints |
| 7 | **S16** knowledge collections | Reuses H5's embeddings and retrieval |
| 7b | **MCP plug-ins** (the D20 half of H8, moved up 2026-12-11) | Off by default, switched on per chat or agent; ready-made presets such as the offline ZIM library (OpenZIM MCP). Tools load only when switched on (principle 11). Includes the untrusted-content approval gate (see "Lessons from Odysseus") |
| 8 | **H6** models working together | Built together with **S17 Arena**, since Arena votes feed routing. Includes per-request tool sets and the model quirks table |
| 9 | **S18** tray mode and the quick-ask hotkey | Plus background jobs (with durable job records that report back into the chat) and "Look at this" |
| 10 | **H7** project memory, **H8** web search | MCP moved up to 7b. The ComfyUI link comes alongside H8. H7 includes the corrupt-store guard; H8 uses the approval gate from 7b |
| 11 | **H9** sub-agents | Workflows build on it. Includes the sandbox report for commands |
| 12 | Characters, voice (with voice for the agent), Workflows | Voice and its libraries need the owner's approval first |
| 13 | **H10** browser use, then **H11** computer use | Measured on the bench first; they ship when local models handle them well |

Further out (backlog): teaching a small model the user's style (local fine-tuning), and using
Observatory from a phone on the home network (off by default, with a login).

**Why this order (2026-12-11):** the cheapest big wins come first. The quick test and models on
another computer make "which model, where" easy for every user. Code checks help small models
the most. Game mode protects the PC the app runs on. Things that need strong vision models
(computer use) come last, because models are still catching up there.

## Model, memory and engine notes (2026-12-12)

- **Record the Ollama server setup in every bench run:** working-memory (KV cache) type, flash
  attention and parallel slots, next to the Ollama version. Runs under different settings are
  not comparable.
- **Compression is a variable.** Heavier-compressed larger models (for example 3-bit 27B files)
  against lighter-compressed smaller ones, judged on the long agent and coding tasks and on
  seconds per pass, once Ollama can load them. Recommend specific bench-tested files, not just
  model names. Test 8-bit against full-size working memory once on long tasks. Add a few tasks
  that run past 24k tokens of context.
- **Engines: integrate, don't fork.** After 5e, check which llama.cpp abilities Ollama 0.40
  exposes (speculative decoding with a draft model, grammar-constrained tool calls, saving and
  restoring the cache) and whether an optional, unmodified llama.cpp server engine is worth
  adding. Send engine fixes upstream. Reconsider a kept patch only if the bench shows a large
  cost, upstream will not take the fix, and the change is small.

## Lessons from Odysseus (2026-12-11)

Odysseus (`pewdiepie-archdaemon/odysseus`, about 96,000 stars) is a self-hosted AI workspace that
faced many of the same problems. It is **AGPL-3.0**: these are ideas only. Never copy its code,
tables or text. The owner approved adding them on 2026-12-11.

| Idea | Stage | What it means for Observatory |
|---|---|---|
| **Approval gate after untrusted content** | 7b MCP, then H8 web search | Once a web page, MCP result or other outside text enters a run, steps that run commands or change things need the user's approval, whatever the permission mode (Bypass included, with the reason shown). Builds on "Content the model reads" above. |
| **Honest sandbox report** | H9 (and any later sandbox work) | Each command's record says whether it ran sandboxed and what was actually enforced. Today the answer is "not sandboxed", and it says so. When sandboxing arrives it never falls back silently. |
| **Only the tools a request needs** | H6, and 7b | The tool set for a turn is chosen up front and stays fixed for that turn. A tool the model asks for that isn't offered is refused, never swapped for another. Fewer tools means fewer tokens and fewer mistakes (principle 11). |
| **Corrupt-store guard** | H7 project memory, S16 collections | A memory or collection file that can't be read is moved aside and reported, never overwritten with an empty one (the same rule as the model-tests store). |
| **Model quirks table** | H6, feeds Fit to this PC | Known model quirks (tool-call format, thinking tags, context limits) kept as data with the source of each entry, instead of rules scattered in code. |
| **Blind comparison** | S17 Arena | Already planned: names stay hidden until the user votes. Odysseus confirms it is worth doing. |
| **Background jobs that report back** | S18 | Each job has a durable record. Its result arrives in the chat marked as untrusted data, with what it did and why it stopped. |

Considered and **not** planned: a stronger "teacher" model (often a cloud one) that repairs a
local model's failed turn. It conflicts with local-first. If it ever comes back, it is opt-in,
local-only by default, and shows exactly what was sent.

Avoided on purpose: a global "turn all safety off" switch, a localhost bypass of approvals,
sprawling extra apps (email, calendar), Docker as a requirement, and a hand-kept table of graphics
cards that goes stale (Fit to this PC reads the real hardware instead).

Each stage stays a normal review stage: build, review (two for security-sensitive work), gate,
merge, CHANGELOG, tag. Releases go out at natural points, for example after H4 and S13 (0.4.0).
