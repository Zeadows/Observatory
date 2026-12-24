# Backlog

Things deliberately left for later, so nothing lives only in an agent's memory. Each item says
where it came from. Move an item out when a stage takes it on; delete it when it is done.

## Waiting for my decision

- **GitHub Actions stopped running jobs (2026-12-11):** "recent account payments have failed or your
  spending limit needs to be increased" (Billing & plans). Until it's fixed, every push shows as
  a failed run and Linux can't be checked. Notes-only pushes no longer start CI (ci.yml
  paths-ignore).

- **Real-window checks of the test builds:** Snap Layouts and the title bar (S12a), the
  Appearance editor, Shift-at-start-up safe mode and the theme import/export dialogs (S12b),
  the Tool use card (H1).
- **Esc in "Edit appearance":** it keeps the edits today; Cancel discards. The S12b review
  thought most people expect Esc to cancel. I still need to choose.
- **Thinking switch vs the 9B's "plan" profile (H1):** with Thinking off, the 9B still thinks on
  the first request in Developer mode, because its profile can only turn thinking on. I still need to confirm that behaviour.
- **AppImage:** withheld from 0.2.0 because it bundles GPL libraries (libjbig0, Dazzle-1.0).
  Decide whether to ship it with source offers, rebuild without them, or stay `.deb` only.

- **Should backups include the undo checkpoints folder? (H2)** Not decided.
- **H2 Coding profile:** existing Coding chats now offer write tools (asking before each edit).
  I still need to confirm.

## Planned features

- **Brain view (Labs, later, 2026-12-24):** run a small model that has published feature sets
  through a separate local engine and show which features light up for each word, with plain
  labels marked as guesses. Works only for supported small models; says so otherwise.
- **Search across chats, export and backup of chats (2026-12-24):** check what exists, fill the gaps.

Engine picks per area (models, images, voice, documents, search, browser) are in
`docs/architecture/2026-12-11-engine-choices.md`. Each stage re-checks its pick when it starts.

- **Monitor in the tray:** the "keep running" mode is built (S18a, 2026-12-24) and its menu has a line on what is loaded. Still open: live readings in the tray, starting with Windows, and a quick ask shortcut on Wayland through the desktop portal.
- **Mermaid diagrams:** deferred (12.4.1 is about 131 MB unpacked). Revisit for a lighter
  option or a lazy, sandboxed load.
- **Web search (D18) and MCP (D20):** open questions in `docs/review/2026-12-09/decisions.md`;
  they become harness stage H8.
- **Offline library (ZIM archives such as Wikipedia, Stack Overflow, iFixit), 2026-12-11:** let agents search and cite a folder of Kiwix `.zim` files.
  - **Off by default.** It is switched on per chat or per agent, so small models don't carry extra
    tools.
  - **Easy to set up.** The user picks a folder in Settings.
  - **Transparent.** Results show the archive, article and snapshot date, and "What was sent"
    shows the passages.
  - **Built on H8 (D20 MCP), with a ready-made preset for the MIT-licensed OpenZIM MCP server**,
    or on kiwix-serve over local HTTP. It is not built into Observatory, because the ZIM reader
    libzim is GPL-2.0 and Observatory is MIT/Apache.
  - S16 knowledge collections can list ZIM folders beside local documents.
- **Faster replies (after H6, 2026-12-11):** speculative decoding with a small draft model (e.g. a 0.8B of the same
  family) or a model's own MTP files, often 1.5–2.5x faster with the same output. Ollama's support is limited, so
  this likely means an optional llama.cpp (`llama-server`, MIT) backend beside Ollama. Measure on the bench first.
  - **Build it generally:** support any local engine that speaks the OpenAI API, so other engines come for free.
  - **Engine roles (2026-12-11):**
    - **Ollama:** stays the default.
    - **llama.cpp:** the power option. Its draft models help, and so does keeping a mixture-of-experts model's
      experts in system RAM while its core stays on the GPU, which often beats an automatic split on
      10-16 GB cards.
    - **vLLM:** only when many requests run at once (H9 sub-agents, several users), and on Linux or WSL with the
      model fitting on the GPU.
    - "Fit to this PC" could suggest the engine per model.
  - **Low priority: Basalt** (jesdga95/basalt, MIT, about 5.8k stars, since October 2026). A fast engine for
    mixture-of-experts models, but NVIDIA Blackwell only (RTX 50-series, DGX Spark); check the card generation before relying on it.
    Revisit if Blackwell users appear.
- **Fewer broken tool calls (with H6):** check each tool call against its schema and, when it fails, give the model
  one shown repair try with the exact error. Small models gain the most.
- **Workflows tab (approved, after H4 and sub-agents):** build and save big multi-step agent
  jobs as connected boxes, like ComfyUI (the Ultracode idea).
  - **Design direction (changed 2026-12-24): built into Observatory.** My own node graph that
    looks and works like ComfyUI's, with templates and image generation in the app. Licences and
    the open GPL question are in `docs/architecture/2026-12-24-roadmap-research.md`. Other
    programs (TiXL, MCP tools) can still be driven from boxes.
  - **Part 1 is built** (S17, `docs/architecture/2026-12-24-workflows.md`): the editor, the engine,
    28 text boxes and five starters. Still to do: images (part 2), the coding agent as a
    box, the engine boxes below, PDFs in File and Folder, pinch on touch screens.
  - **AI boxes:** prompt a model, run an agent, search knowledge, check with a vision model, loop,
    branch, ask the user to approve.
  - **Engine boxes:**
    - run a ComfyUI workflow
    - send OSC (to TiXL, or anything else that listens)
    - call an MCP tool
    - run a script (with approvals)
  - **Templates:** a template gallery (for example "image series from a brief", "live visuals from
    music", "research report"). Users can build their own and save or share them as files.
- **ComfyUI link (alongside H8):** use ComfyUI's local server (`/prompt`, progress over
  websocket, `/view`).
  - Load the user's saved ComfyUI workflows (API format) as templates with named inputs
    (prompt, seed, image).
  - Show progress and bring results back to the chat or workflow.
  - Optional chat tool, off by default.
- **Built-in OSC output:** a tiny send-only OSC tool (UDP, no new dependency), with a local
  address by default. Used to drive TiXL and other live-visual or audio tools. No reputable
  OSC MCP server was found (2026-12-11).
- **TiXL skill:** a short skill on TiXL operator and shader conventions (C#, HLSL), so agents can
  build in TiXL (tixl3d/tixl, MIT, 5.2k stars).
- **Agents from other tools (Claude Code, Codex, OpenCode as agents, ACP hosting):** after the
  harness plan (H0–H8).
- **Community results and model picks (later, after Arena and the Models page, well after the
  harness):** pool bench and Labs results so the Models page can suggest models that did well on
  similar hardware. Opt-in only, anonymous, the minimum needed, shown in full before anything is
  sent, and deletable afterwards.
- **Export and import models (Models page):** back up chosen models with their details and
  licence texts to a folder or drive, checked with checksums, and restore them on this or
  another PC without going online. Grows into a model registry: each model's source (repo and
  revision), licence, checksum, the files it needs to run correctly (chat template, vision
  projector) and whether it passed an offline check.
- **OCR for knowledge collections:** read scanned PDFs and images with a dedicated OCR engine
  (for example Tesseract, Apache-2.0) instead of relying on a vision model.
- **Further out:** local fine-tuning so a small model matches the user's style. I decided on 2026-12-11 that training, distilling and abliterating stay with existing open-source tools outside
  Observatory for now; revisit later. Also further out: using Observatory from a phone on the home network (off by
  default, with a login). Placed in `docs/architecture/2026-12-10-roadmap-and-placement.md`,
  along with the nearer ideas from 2026-12-11.
- **H1 follow-up:** when a reply is empty, use the answer the model left in its thinking. It
  would fix the 9B's collapse with thinking on for every request.

## Known gaps

- **Flaky tests (2026-12-24):** `command_cleans_up_descendants_after_stop_timeout_and_normal_exit`
  gives its helper one second to start and fails on a busy PC (its timing can't simply be
  raised: the helper's own delays depend on it). `a_linked_checkpoints_folder_keeps_undo_working_but_is_never_cleaned_up`
  failed once on Linux CI at "the oldest was pruned" and passed on rerun, which points at two
  Undo records getting the same timestamp. Both need a fix that removes the dependence on time.

- **Release script:** `publish-release.ps1 -Publish -LinuxDir` stops unless the signing key is set again, although `-Build` already signed everything. 0.4.0 was published with the `gh release create` line the dry run prints. Make `-Publish` reuse the existing `.sig` files without the key.

- **Network drives:** the Linux network-folder check (`statvfs`, mount-table file system type)
  was never tried on real NFS or SMB mounts (HANDOFF, S9 not-tested list). A Windows
  network-drive gap was also noted during the S9 work; its details still need writing down here.
- **Bench:** the gemma4 and llama tool profiles are unit-tested only; there is no Qwen4 coding run
  with H1.
- **Workspace embeddings cache (H5 review):** `<data>/workspace-embeddings` holds vectors of
  workspace text (up to 256 per folder, 16 MB each). No "clear app data" or forget action exists
  to include it in; Delete all chats leaves it. Add a Settings › Data button to clear it (it is
  rebuilt on demand), and clear a folder's file when the folder is removed from the workspace.

## Review lows (not fixed, low risk)

- **S10 pop-out Monitor:**
  - it can listen to all events
  - it makes its own second `/api/ps` poll
  - Reset re-saves the window geometry
  - a double-click can open it twice
- **S11:** a very heavy formula can block for about 45 ms; maths isn't found by Find.
- **S12a Snap Layouts overlay:**
  - it may cover the top resize edge
  - it is placed by constants
  - hover can stick
  - it has no accessible name
- **S12b:**
  - edit mode shows nothing while safe mode is on, though edits still save
  - my custom CSS can hide the permission chip (files can't carry CSS)
  - the pop-out Monitor follows the theme preset only
- **H1:**
  - correction slots are counted before the permission engine's verdict
  - the repeat message says "its result is above" even when the first call failed
- **H2:** files that tools run automatically (`.vscode/tasks.json`, `.bat`) aren't specially guarded
  (the ask card shows their content); restored files get new timestamps; a crash before the reply
  is saved leaves a checkpoint with no Undo button.
- **H4:** granting project trust and removing "ask" or "deny" rules are confirmed only in the
  app window, not with a native dialog like Bypass. It matters only if the window's own scripts
  were compromised; the review found no route from model text to that. Arbitrary project code
  (tests, builds) still runs with the account's access, so OS-level sandboxing is the real
  answer. Linux has it for changes and the network
  (`docs/architecture/2026-12-24-linux-command-sandbox.md`); Windows doesn't yet.
