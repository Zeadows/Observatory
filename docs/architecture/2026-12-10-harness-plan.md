# Observatory's own harness: plan (2026-12-10)

**Goal (owner, 2026-12-10):** Observatory gets its own agent harness that competes with the
frontier tools (Claude Code, Codex, OpenCode) on its own, with local models. Bringing those
tools in as agents is a later stage, not this plan.

**What "harness" means here:** everything around the model: the tools it can use, the loop
that plans, acts and checks, how its context is chosen and kept small, how its changes are
reviewed and undone, and the safety around all of it. The model is a separate question; on a
consumer 10 GB GPU it stays behind the frontier models. The harness is where Observatory can match or
beat them, and where it has the most to gain, because small models are far more sensitive to
harness quality than large ones.

## Where we are

- A tool loop in `app/src-tauri/src/chat/service/turn.rs`: ask, run tools, ask again; at most
  10 tool calls per response; every call decided by the permission engine at the moment it
  runs (deny beats ask beats allow, default deny, native confirmation to raise).
- Four **read-only** tools in Developer mode (`dev/tools.rs`: `list_folder`, `read_file`,
  `search_text`, `find_files`), through checked handles, inside allowed folders only.
- Skills (`load_skill`, `/name`), per-chat permission profiles, request records (what was
  sent and why), compaction by summary on request, context estimates per model.
- Designed, not built: web search (D18), MCP (D20).
- Missing: writing and editing files, running commands, checking work (tests, linters), a plan
  or to-do list, automatic context management for long tasks, project instructions, model
  routing, and any measurement of how good the harness is.

## Principles

1. **Measure everything.** No harness change is "better" until the bench says so (H0). Every
   stage reports bench results before and after.
2. **Same model, better harness.** The fair comparison with Claude Code, Codex and OpenCode is
   the same local model in each harness. That is the number Observatory has to win.
3. **Designed for small models.** Strict output formats, few and sharp tools, short tool
   results, retries on format errors, stable prompt prefixes (so Ollama reuses its cache),
   context chosen, not dumped.
4. **Safety is never traded for capability.** Every new power (write, run, web) goes through
   the permission engine, is shown before it happens, and can be undone. Transparency: the
   user can see every prompt, tool call, result and diff (owner principles 9–10).
5. **Local first.** Nothing leaves the PC unless the user turns on a feature that says it does.

## Stages

Each stage is a normal review stage: worktree agent, review, gate, merge, ledger, tag.

### H0. Observatory Bench (measure first)

- A headless runner that drives the **real** turn loop (no window) against Ollama, in a
  throw-away copy of each task's folder, and records pass or fail, steps, tool-format errors,
  tokens, time and peak VRAM per task. Results are saved as JSON and a readable report, so runs
  can be compared over time.
- Three suites:
  1. **Tool reliability:** synthetic tasks that need exact tool calls (right tool, right
     arguments, right order). Measures format errors directly.
  2. **Coding:** a subset of the Aider "polyglot" benchmark (Apache-2.0; its exercises come from
     Exercism, MIT): small programming problems with unit tests, in Python, JavaScript and Rust
     to start (all three are installed here; Java later).
  3. **Project tasks:** small realistic jobs in synthetic repos (fix a failing test, rename
     across files, add a flag, explain a module), with checks.
- Baselines: `qwen3.5:9b` and Qwen4-35B-A3B in Observatory today (read-only tools, so most
  coding tasks fail; that is the honest starting point).
- Reference harnesses, same models: OpenCode and Codex (installed locally) run with the
  same local model on the same tasks, each with its **own isolated config folder** (real user
  configs are never read or changed).
- Runs only on the owner's say-so, because it loads the real Ollama.

### H1. Reliable tool calls

- Tool calls constrained to each tool's JSON schema where Ollama supports it, validated
  before running; a malformed call gets one short, precise "fix this" reply instead of
  failing the turn.
- Per-model-family profiles (prompt template quirks, whether native tool calling works,
  thinking on or off for tool steps), chosen from the model's metadata, editable.
- Tool results shaped for small models: short, structured, with "more available" markers
  instead of truncation mid-line.

### H2. Write, edit and undo

- Tools: `write_file`, `edit_file` (replace an exact block, with whitespace-tolerant fallback
  and a clear error when the block isn't unique or isn't found), `create_folder`,
  `move`/`delete` (always confirmed).
- Every change goes through the same checked-handle file code as the read tools, only inside
  allowed folders.
- **Checkpoints:** every file the agent touches is snapshotted first, in Observatory's own
  store (works without git). One click undoes a step or the whole task.
- A diff view: what changed, per file, before or after applying, depending on the permission
  profile ("ask before each edit", "ask once per task", "allow in this folder").

### H3. Run commands

- A `run_command` tool: no shell by default (program plus arguments), working folder confined
  to the project, a Job Object (Windows) or process group (Linux) so everything it starts dies
  with it, time and output caps, a minimal environment (no tokens or keys passed through).
- Confirmation per command, with an allow-list the user builds ("always allow `cargo test` in
  this project"). Network for commands is off by default where the platform allows it.
- Output fed back to the model in short form (errors and the last lines first).

### H4. The agent loop

- Plan, act, observe, verify: a visible to-do list the model keeps updated; after edits it
  runs the project's checks (tests, linter, type check) automatically when the project defines
  them, and fixes what fails.
- Budgets the user sets: steps, time, tokens. Clear stop reasons. The user can pause, steer
  ("don't touch that file") or stop at any point, and every step is shown.
- Long tasks: tool outputs are summarised automatically when the context fills; the original
  stays in the record.

### H5. The context engine

- A repository map: files, and the main symbols (functions, types) per file, so the model sees
  the shape of a project without reading it all.
- Retrieval with the local embedding model (`nomic-embed-text` now, `qwen3-embedding` later):
  only the relevant pieces of the project go into the prompt. Hybrid search: keyword matches
  (SQLite FTS5) and embedding matches combined, then an optional small reranker model picks the
  best pieces. Knowledge collections (S16) reuse the same engine.
- Stable prompt prefix and ordered context so Ollama's cache is reused between steps (a large
  speed win on local hardware).
- Code checks while the agent works (added 2026-12-11). After each edit, the agent gets the
  project's own fast check (for example `cargo check` or `tsc --noEmit`), run through H3's safe
  command path, so it sees an error like a misspelled name right away instead of only when the
  tests fail. Small models gain the most. A language server (rust-analyzer, pyright and so on,
  if the user has one installed) can follow for faster checks. It is an external program, not a
  new library, but it is still noted when the stage starts.

### H6. Models working together

- Routing: a fast model (for example `qwen3.5:9b`) for quick steps (summaries, simple edits,
  tool-format repair) and a strong one (Qwen4-35B-A3B) for planning and hard steps, chosen
  automatically or pinned by the user, with VRAM-aware loading so they don't fight.
- Speculative decoding and other speed features as Ollama supports them.

### H7. Project memory and instructions

- `OBSERVATORY.md` in a project (instructions the agent always reads), user-level
  instructions, and agent notes it may write (with permission) for the next session.
- Skills (already built) usable by the agent loop.

### H8. Web and MCP

- Web search (D18 design) and MCP servers (D20 design), both off by default, both through the
  permission engine, both shown in the request record.

### Later stages (owner request 2026-12-11: support whatever local models can do)

Observatory should grow with local models. Each feature below checks what the chosen model can do
(tools, vision, context size) and what the hardware fits. If they fall short, the feature says
plainly what it needs and links to the Models page, instead of being hidden or failing midway.
Each stage gets its own bench suite, so progress can be measured as models improve.

- **H9. Sub-agents.** The main agent hands a bounded job (search the project, write the tests,
  review a change) to a helper with its own clean context and narrower permissions (`grant.rs`
  already narrows them). On one graphics card helpers run one after another or use a small
  model; with more memory they run in parallel. The Workflows tab later builds on this.
- **H10. Browser use.** The agent drives a separate browser that keeps nothing between sessions,
  never the user's own browser or logins. It reads pages as text (the page structure, not
  screenshots), so models without vision can use it; screenshots are added for models that have
  vision. It can click and fill forms, but each site asks first. Sending forms, downloading
  and logging in always ask. Builds on H8's web search.
- **H11. Computer use.** The agent sees the screen and uses the mouse and keyboard. It is the
  riskiest stage, so it comes last. By default it runs inside an isolated sandbox (such as
  Windows Sandbox or a virtual machine), never on the user's real desktop. Using the real
  desktop needs separate permission for each session, and a Stop button and a log of each
  action are always shown. It needs a vision model that is good with screens.
- Hosting Claude Code, Codex and OpenCode as agents through ACP (Phase 5).

New libraries (for example a browser driver) need owner approval when each stage starts.

## Related owner requests (not harness, already planned)

- **App profiles:** whole-app presets across every setting (for example "Beginner", "Coder",
  "Writer", "Low power"), switchable in one click, savable and exportable, each with reset.
  Part of the settings and UI work.

## Owner reference screenshots (2026-12-10)

The owner shared screenshots of another desktop agent app as inspiration. They are patterns to
learn from, built in Observatory's own look and words, not copied. Where each one fits:

- **Changes list (H2):**
  - one collapsed row per changed file, with a status letter and +/- line counts
  - expand a row to see its diff
  - a "large diff" badge
  - Sent to the H2 agent.
- **Grouped tool steps (H2–H4):**
  - "Ran 3 commands" as one collapsible line
  - each step gets a plain one-line summary, expanding to the exact call and output
- **Run summary (H4):** a line at the end of an agent run with what it did and how long it took.
- **Context meter (H5):**
  - a bar showing how full the context window is, broken down by part (messages, system
    prompt, tool definitions, skills, memory files, free space, the reserve kept for
    compaction)
  - how much is left before automatic compaction, the threshold it compacts at, and a
    "compact now" button
  - This is the transparency principle applied to context.
- **Side panel (H4–H5):**
  - a toggleable right panel that opens Changes, Files, Terminal, background tasks or a side
    chat
  - a list of files the agent produced
  - a workspace section showing the project folders in use
- **Footer status:** the model, the reasoning effort, the permission mode and a busy indicator,
  together in one place next to the message box.
- **Limit or error card:** a card in the chat that says plainly what stopped and offers
  "Try again".
- **Threads under projects:** the sidebar groups chats by project and shows sub-tasks nested
  under their parent (useful once H4 agents spawn sub-tasks).

Second set (app menu and settings), checked against what Observatory already has (settings
search, a shortcuts list and Ctrl+K exist; an app menu and transcript detail levels don't):

- **App menu (a UI stage after S12b):** a menu button in the top bar, with these menus. Each
  item shows its shortcut, and items that can't be used right now are greyed out. It is the
  discoverable twin of Ctrl+K.

  | Menu | Items |
  |---|---|
  | File | New chat, New window, Open file or folder, Reopen closed chat, Settings, Close |
  | Edit | Undo, Cut and paste, Find, Find next and previous |
  | View | Command palette, Sidebar, Side panel, Monitor, Zoom, Full screen, Reload |
  | Go | Back and forward, Previous and next chat, Search chats |
  | Help | Keyboard shortcuts, What's new (CHANGELOG), Troubleshooting (logs, safe mode), Check for updates, About |

- **Transcript detail levels (H4):** one setting with four levels:

  | Level | What it shows |
  |---|---|
  | Normal | Answers and short step summaries |
  | Focus | Answers only |
  | Thinking | Adds the model's reasoning |
  | Verbose | Every tool call and result in full |

  It is a direct, user-facing form of the transparency principle.

- **"Local only" badges in Settings:** mark the settings that never leave this PC. Observatory
  is local-first, so nearly all of them qualify; the badge matters most once H8 adds web and
  MCP settings that do leave the PC.
- **Cross-links between settings:** for example, a code-theme row under Developer that opens
  Appearance, so related settings aren't duplicated.
- **Settings grouped with dividers:** a "Your setup" group (custom instructions, memory, the
  settings file) above the feature groups.

Third set: effort and permission modes. **Superseded by the owner's decision.** Effort is Low,
Medium and High, and permissions get all five Claude Code modes. The design is in
`2026-12-10-effort-and-permissions.md`. The text below is the earlier proposal, kept for
history.

- **Effort (with H4, tuned in H6).** One control with four levels: Low, Medium (recommended),
  High and Max. Each level is a bundle of harness settings shown in plain words, because local
  models have no hidden "effort" setting of their own. A level sets:
  - **Thinking:** off, plan (on for the first request of a reply) or on.
  - **The lookup and change budgets.**
  - **The maximum number of agent steps.**
  - **The context size (`num_ctx`),** with an estimate of the extra VRAM and time.
  - **Whether the agent checks its own work before finishing,** for example re-running the
    tests.

  Where a model supports graded thinking (Ollama's `think` set to low, medium or high), the
  level maps straight onto it. The control lives in the model chip next to the message box,
  with number keys for the models.
- **One permission-mode chip (with H4).** It replaces today's separate controls: the chat
  profile, H2's Approving changes setting and H3's command approvals. Each mode has a one-line
  plain description and a number key.

  | Mode | What it does |
  |---|---|
  | Chat only | No tools |
  | Ask (the default) | Asks before every change and command |
  | Accept edits | Changes in the workspace without asking (always undoable); commands still ask unless allow-listed |
  | Plan | Read-only. Explores, then shows a plan; approving it switches to Ask and starts. Needs H4's agent loop. |

  Not proposed:
  - **"Auto",** where the model judges the risk itself. A small local model is not a reliable
    judge of its own risk. A rule-based version (allow-listed commands, plus edits that can be
    undone) can come later.
  - **"Bypass permissions",** because the owner's rule is that safety is never weakened.
- **Ultracode-style big runs: later.** These would become a Workflows tab where multi-step agent
  runs are built and saved as graphs, like ComfyUI. They come after H4 (the agent loop) and after
  sub-agents.

## Order

1. S10 (Monitor, Generation facts) and S11 (maths, code colouring): in progress.
2. **H0 can start now, in parallel:** it is mostly a new runner and task files, away from the UI.
3. The UI stage (title bar, sidebar, composer, personalisation, app profiles).
4. H1 → H2 → H3 → H4, each measured on the bench; then H5–H8.

## Owner decisions (2026-12-10)

1. H0 starts now, in parallel with the UI work.
2. The Aider polyglot exercises (Apache-2.0; Exercism, MIT) may be downloaded for the coding
   suite.
3. Reference harnesses, each with its own isolated, throw-away config and never a real user
   config: OpenCode (v2.4.5), Codex (codex-cli 0.174.0) and Claude Code (2.1.337), pointed at
   the local Ollama with a dummy key and a temporary config folder (no network beyond
   127.0.0.1).
4. Bench runs may run whenever a stage needs a score.
5. **Reference harnesses** (OpenCode, Claude Code, Codex) are run locally with their own
   isolated, temporary configs. Captures stay local and are never committed. Observatory's
   prompts are its own writing.
