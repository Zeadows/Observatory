# Effort levels and permission modes: design (2026-12-10)

## My decisions

- Effort has three levels: **Low, Medium, High**.
- Permissions offer **the same five modes as Claude Code**: Manual, Accept edits, Plan, Auto, Bypass
  permissions.
- The lead designs how the harness manages both: context, draft models and helper models.

This document is that design. It is built across H4 to H6 (see the harness plan). Every number
here is a starting point that the bench must confirm or change, following plan principle 1,
"measure everything".

## What we checked first (2026-12-10)

- **Thinking levels:** Ollama's `think` setting takes `true`/`false` for most models. Some models
  take `"low"`/`"medium"`/`"high"` instead (gpt-oss requires them). Qwen 3.x is on/off only.
  `/api/show` reports what each model supports. ([Ollama docs: thinking](https://docs.ollama.com/capabilities/thinking))
- **H1 found that thinking on every request breaks the 9B.** It put its whole answer into its
  thinking and the reply came out empty, scoring 4/40. "Plan" (thinking on the first request
  only) scored best. So "more thinking" is not automatically "better".
- **Draft models (speculative decoding):** Ollama added a `DRAFT` Modelfile command and MTP for
  the gemma4 family as experimental. ([PR #15980](https://github.com/ollama/ollama/pull/15980),
  [issue #5800](https://github.com/ollama/ollama/issues/5800)). Blogs claim automatic MTP for Qwen
  in later versions, but their versions and dates disagree. The bench must check what the
  installed Ollama really does before we rely on it. Speculative decoding changes **speed only,
  never quality**, and it can backfire when a model is already partly in system RAM (as Qwen4
  is on a mid-range graphics card).
- **Context costs memory and speed:**
  - The KV cache (the model's working memory) grows with context size, and generation slows
    as it grows: a large model that only partly fits on the GPU is clearly slower at 32k of
    context than at 8k.
  - `OLLAMA_KV_CACHE_TYPE=q8_0` about halves the cache with a small loss. It needs flash
    attention and is server-wide.
- **The target is a desktop with a mid-range graphics card.** Two big models can't share it, so a
  helper model must be small (a model the size of Gemma 4 E4B, or the embedding model) or must
  be the main model itself.

## Effort: what each level changes

Effort is one control, in the model chip next to the message box, set per chat with a default in
Settings. Each level is a bundle of harness settings. Settings › Generation shows exactly what the
current level changes, and every part can be overridden per model (VISION principles 9 and 10).

| | Low | Medium (default) | High |
|---|---|---|---|
| **Thinking** | off | plan: the first request, plus after a failure | plan, plus before finishing (the check step) |
| Graded models | `"low"` | `"medium"` | `"high"` |
| **Context size** (`num_ctx`) | 8k | 16k | 32k (as VRAM allows) |
| **Lookups per reply** | 4 | profile default (8 to 10) | 2× profile, capped |
| **Changes and commands per reply** | 5 / 3 | 20 / 10 | 40 / 20 |
| **Agent steps per reply** | 6 | 20 | 50 |
| **Context brought in** (H5) | the open file and the question | plus project memory and the top related files (embeddings) | plus a repo map and the test layout |
| **Checking its own work** | none | run the project's tests once after changes, if there are any | plan, act, verify: re-run the tests, then a review pass over its own diff, before saying "done" |
| **Helper models** (H6) | none | small helper for summaries and step titles | helper also writes the review pass's checklist |
| **Draft or MTP speed-up** | where the bench says it helps, at every level (speed only) | same | same |

Rules:

- **Thinking is never on for every request,** because the H1 bench showed it hurts small models.
  "On" only ever means extra planned thinking points. A per-model override can still force it
  for models that cope.
- **A level never lowers safety.** Effort changes how hard the model works, not what it may do.
  Permissions are separate.
- **Show the cost.** The chip shows each level's expected speed and VRAM for the chosen model,
  taken from the bench and the Monitor, for example "High: slower, about 2× the time, 32k
  context".
- **The levels must rank in order on the bench:** High ≥ Medium ≥ Low on quality, and Low the
  fastest. If they don't, the bundles get retuned.

## Context handling (H5), shared by all levels

1. **A stable fixed beginning** (system prompt and tool definitions), so Ollama reuses its
   cache. It is never rewritten in the middle of a reply.
2. **Project memory** (`OBSERVATORY.md`, H7) and the user's instructions.
3. **Retrieved context:**
   - Embeddings from `nomic-embed-text` (tiny; it fits next to any model) rank files and
     snippets.
   - Medium adds the top hits.
   - High adds a repo map (folders, key files, test commands).
4. **Recent turns,** in full.
5. **Old turns and long tool results,** compacted:
   - Results are shortened first, keeping errors and the last lines.
   - Old turns are then summarised, when the context reaches about 80% of `num_ctx`.
   - The summariser is the helper model if one is loaded, otherwise the main model.
   - The full text always stays in the chat and the request record; only what is *sent* is
     shortened.
6. **The context meter** (my screenshot):
   - a bar split into fixed prompt, tools, memory, retrieved, messages and free space
   - how much room is left before compaction
   - a "Compact now" button

**KV cache compression:** when Observatory starts Ollama itself (Settings › Local AI), it can set
`OLLAMA_KV_CACHE_TYPE=q8_0`. That would let High's 32k context fit with less VRAM. It is off by
default, with a note that it affects every app using that Ollama, and it is benched before it
is recommended. Observatory never changes an Ollama server it didn't start.

## Helper models (H6)

- **Helpers are small and optional.** The default is no helper; the main model does everything.
  A helper is enabled per level only if the bench shows a win.
- **Candidates for a mid-range graphics card:**
  - A small model such as Gemma 4 E4B (about 3 to 4 GB) as a summariser and step-title writer
    next to the 9B.
  - `nomic-embed-text` for retrieval.
  - Two large models are never kept loaded together.
- **Model routing** (a later, opt-in part of H6): quick questions go to the 9B and hard coding to
  Qwen4. It is shown on the reply ("answered by …") and can be turned off.
- **Draft or MTP:** one bench probe in H4 checks, per model, whether the installed Ollama supports it and
  whether it speeds up or slows down. Where it is supported and faster, it is turned on and
  shown in the Monitor and the request record.

## Permission modes

### The hard floor, in every mode including Bypass

These never change, whatever the mode:

- Files are read and changed only inside allowed folders. Private files (keys, `.env`, passwords),
  links and system folders stay out of reach.
- Every change is snapshotted and can be undone.
- Commands run with:
  - no shell by default
  - the working folder confined
  - a Job Object, or a process group on Linux
  - a stripped environment with no tokens
  - time and output caps
  - a Stop button
- No admin rights are ever requested, and nothing is installed system-wide by Observatory itself.
- A **never-allowed list** still blocks commands that can wreck the PC whatever the mode:
  - disk and partition tools, formatting, boot configuration
  - registry and service changes, shutdown
  - recursive deletes aimed at a drive root or the user folder
  - any command whose arguments point outside the allowed folders, when that can be detected
- Saved deny rules still apply.
- Everything is shown: each automatic decision is recorded with its reason ("Auto allowed:
  `cargo test` is on the safe list").

### The five modes

Picked from one chip by the message box, with number keys 1 to 5 and a one-line description each.
The mode is set per chat; the default is in Settings.

| # | Mode | Reads | File changes | Commands | Notes |
|---|---|---|---|---|---|
| 1 | **Manual** (default) | yes | ask each | ask each, except allow-listed | Today's H2 and H3 behaviour |
| 2 | **Accept edits** | yes | no asking (undoable), including delete and move | ask, except allow-listed | |
| 3 | **Plan** | yes | none | read-only safe list only (`git status`, `git diff`, listing) | Ends with a plan; **Approve plan** switches to Manual or Accept edits and starts |
| 4 | **Auto** | yes | no asking (undoable) | rules decide (below); asks when unsure | Recommended badge only once the bench and a real-use trial back it |
| 5 | **Bypass permissions** | yes | no asking | no asking, except the never-allowed list | Guardrails below |

**How Auto decides.** Rules come first; a model can only make things stricter.

1. **Allowed:**
   - reads
   - changes that can be undone, inside the workspace
   - commands on the user's allow-list
   - commands on a built-in safe list: tests and builds (`cargo test`, `cargo build`, `npm test`,
     `pytest`, `go test`), and read-only git
2. **Asks:**
   - anything that installs or downloads (`pip install`, `npm install`, `curl`, `winget` and the
     like)
   - unknown programs
   - deleting folders
   - anything that touches more than 20 files at once
3. **Blocked:** the never-allowed list.
4. **An optional helper-model check** (H6) can turn an "allow" into an "ask", never the
   reverse. The decision and its reason show on the step.

**Bypass guardrails.** I chose to offer this mode. These limits keep the hard floor:

- Turning it on needs a confirmation from Rust, each time, per chat.
- It is never the default, and no profile, imported settings file or model can turn it on.
- A clear red chip and banner show while it is on.
- It ends when the app restarts; the chat goes back to Manual.
- The hard floor and the never-allowed list still apply.
- **Honest limit:** without an OS sandbox, a command can still reach files outside the allowed
  folders, and the network, in ways we can't always detect. The confirmation says so plainly.
  (2026-12-24: Linux with Landlock now holds a command's changes to the workspace folders and
  blocks the network, in Bypass too. Reading outside is still open, and Windows is unchanged.)

### How the modes fit with what exists

- **H2's three "Approving changes" choices become the file-changes column.** Ask each is
  Manual; Allow in this folder is Accept edits. "Ask once per task" stays an option of Manual.
- **H3's command allow-list** is used by Manual, Accept edits and Auto.
- **The chat profile** (Chat only or Coding): Chat only stays as "no tools" and sits above the
  five modes.
- **One chip replaces the three controls.** Settings keeps the detail.

## Build order

| Stage | What it builds |
|---|---|
| **H4** (agent loop) | The mode chip with all five modes (Plan needs the loop), Auto's rules and safe list, the Bypass guardrails, and the never-allowed list. The Effort control with thinking, budgets, steps and the check step. The draft/MTP bench probe. The bench gets an `--effort` flag and scores each level. |
| **H5** (context engine) | Per-level context sizes, retrieval with embeddings, compaction, the context meter, and KV cache compression for an Ollama that Observatory started itself. |
| **H6** (models working together) | Helper models where the bench shows a win, Auto's optional helper-model check, routing, and draft-model use. |

## My approval (2026-12-10)

- I approved this design as written.
- **Manual is the default mode.**
- **The Bypass guardrails are accepted:** confirm on each switch, it ends on restart, the
  never-allowed list applies.
- **Tests and builds in Auto (decided after the command-safety research,
  `2026-12-10-command-safety-lists.md`):** these commands run the project's own code.
  - The first time in a project, Auto asks once: "Trust this project to run its tests and
    builds?"
  - After a yes, Auto runs them without asking in that project.
  - The trust is per project, shown in Settings, and can be revoked.
- **Inline code** (`python -c`, `powershell -Command`, `node -e`, `cmd /c`, `bash -c`):
  - Plan blocks it.
  - Manual, Accept edits and Auto always ask, and it can never be allow-listed.
  - Bypass runs it, but the never-allowed list still applies to the program itself.
  - This replaces the research doc's "block in every mode" proposal.
- **Workflows tab approved for later:** big multi-step jobs ("Ultracode"-style), built and saved
  as connected boxes like ComfyUI, after H4 and sub-agents.
