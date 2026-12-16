# Observatory: final product review (2026-12-09)

> **Historical (2026-12-17):** a review of the app as it was on 2026-12-09. The latest review is `docs/review/ASTRA_FULL_REVIEW_2026-12-17.md`.

Branch `phase0-tauri-spike` at `1f1c1d3`. This was a read-only review: I changed nothing in the repo. Screens come from the preview bundler with mock data, not the real window.

**Tags:** [D] = a competitor's documentation says so. [A] = anecdotal source. [I] = my own inference.

## (a) Verdict

Observatory is already ahead of every local-model app I compared on honesty and transparency. No competitor shows a per-request breakdown of the system prompt, history, skills and lookups the way "What was sent" does. Few explain each setting in plain English with its default. And it is several times lighter than Electron flagships like Claude desktop. In polish and breadth it sits roughly at the Ollama desktop app's level, below Jan, LM Studio and Open WebUI. The gaps are mostly small things that make it feel unfinished:

- a header that overflows
- stale or false text on three screens
- an Interface tab with only one setting
- no axis scale on resting charts
- cramped behaviour at 800 px
- no "open folder" buttons

There are also some missing staples:

- find in chat
- shortcut list
- export
- branching
- a "will this model fit" check

The code is careful and well tested at the logic level. Its organisation still shows the joins between agents: phase-named CSS, copied helpers and a flat Rust folder of 45 files. Most importantly, the handoff says phases 2c to 2d have not yet been tried against the real Ollama or in the real window. Fix that before any of this counts as done (principle 8).

## (b) Prioritised fix list

Cheap, high-impact polish comes first.

1. **[must] S. Chat header overflows.** At 1280 px with a long chat title, the model picker runs over the side-panel button (`chat_error.html`, light). At 800 px the title shrinks to "Explain…" and the controls go icon-only. **Fix:** give the title `flex:1; min-width:0`, make the control group `flex:none`, and below about 1100 px show only the model name in the picker (drop size and quant). Re-render with the longest title in the mock.

2. **[must] S. Screens that disagree with the app (principle 3).**
   - `settings/prefs.js:226`: "Can use tools: Yes, but this chat never gives it any" has been false since Developer mode shipped. Say "Yes, used in Developer mode".
   - `areas.js:15`: the Roadmap's Chat entry still says "Attachments come next". The Settings entry omits Skills, Developer, Usage and Data. "Library: Skills, prompts and tools" is still marked Planned although Skills exist.

3. **[must] S. An unearned claim.** `pages/settings.js:589` tells *every* thinking model "in testing on 8 Dec 2026 it was also as accurate for this model". Only qwen3:8b was tested. Show that sentence only for qwen3:8b, or drop it.

4. **[must] S. The global "● Updated 0.1 s ago" is misleading.** It is the telemetry freshness indicator, but it sits on Chat, Settings and Roadmap too, where a green dot reads as "connected". It stays green while Ollama is down (`chat_offline.html`). **Fix:** show it on Monitor only. On Chat, show Ollama's status in the same place ("Ollama · 2 models loaded" / "Ollama not running").

5. **[should] S. "Log one click away" isn't true yet (principle 9).** The log folder (Settings › General) and the five paths in Usage are bare text with no action. **Fix:** add "Open folder" and "Copy path" buttons next to each one (`external.rs` already opens links), and put "Open log" in the Ctrl+K palette.

6. **[should] S. Mixed units.** Monitor uses GiB ("8.1 of 16 GiB"), while Model and Usage use GB and MB ("5.20 GB", "41 MB"). Loaded models say "6.10 GB on the graphics card" next to a VRAM card in GiB. **Fix:** route every size through one `format.js` function using binary units.

7. **[should] S. Monitor charts have no scale at rest.** The 0 %, 50 % and 100 % guides appear only on hover or Fit (`mon5.html`), so a resting chart cannot be read. The house research asked for corner labels (§1.3 item 4, top-10 item 5) and this isn't done. **Fix:** always show a faint "100 %" top-left and "0" bottom-left. Keep the full guides for hover.

8. **[should] S. Settings at 800 px.** The tab strip wraps and leaves "Data" alone on a second row. "Check what would be imported" wraps over two lines (`set_data.html`, 800). **Fix:** make the strip one row that scrolls sideways, and shorten the button label to "Check first".

9. **[should] S. Chat at 800 px.** The chat list keeps about 230 px while the conversation gets the rest (`chat_mid.html`, 800). With the side chat open, the composer hint wraps and leaves "adds a line." alone on its own line. **Fix:** below about 960 px, fold the chat list behind a toggle (Ctrl+B). Hide the key hint when it would wrap.

10. **[should] S. The refused-attachment card is noisy.** The .zip uses a document icon, and its red text wraps to three lines, so the tray grid is uneven (`chat_attach.html`). **Fix:** use the warning icon with a single line, "Can't read .zip files", and give the explanation as a tooltip.

11. **[should] S. Tool chips cut off mid-sentence.** "Refused: .env looks like a private file (keys or passwords), so it is…" is truncated (`chat_tools.html`). **Fix:** make the label "Refused .env (private file)", with the full reason in the chip's detail.

12. **[should] S. The context banner covers the reply.** At 82 % it floats over the code block (`chat_meter.html`). **Fix:** dock it above the composer, or let it push content down.

13. **[should] S. Developer mode has no empty state of its own.** It shows the same chat bubble and rainbow, email and weekend suggestions as Chat mode (`chat_dev.html`). **Fix:** use the developer icon and folder-aware suggestions, such as "Where is X defined in observatory?" or "Summarise the README in recipes".

14. **[should] S. Offline and no-model states.** The suggestion chips stay active when nothing can be sent. "No local models are installed" gives `ollama pull llama3.2` with no copy button (`chat_nomodels.html`). **Fix:** dim the chips with a tooltip giving the reason, and add a Copy button next to the command.

15. **[should] S. Model tab jargon.** "SHA-256 (MODEL-PLAN.md) · Not recorded in MODEL-PLAN.md" exposes an internal file name, set in monospace. The context warnings hard-code "8 GB of graphics memory" while the mock card has 10 GB (`prefs.js:187`). **Fix:** hide the row when there is no record. Say where the 8 GB budget comes from, or read it from the GPU.

16. **[should] M. "What was sent" stops short of "exactly" (principle 9).** Messages appear only as "Sent as written · 51 characters". There is no raw view and no copy, and options mix plain labels with `num_ctx`. **Fix:**
    - add "Copy request (JSON)" for each request, giving the exact body sent to `/api/chat`
    - show what came back for each request: done reason and prompt/eval counts
    - write "context 8,192" instead of `num_ctx`

    LM Studio counts the system prompt and tool definitions in its token figure [D: lmstudio.ai/blog/lmstudio-v0.3.17]. Observatory can go further by letting you copy the payload itself.

17. **[should] M. Customisation is thin (principle 10).**
    - Interface has a single setting, Theme (`set_ui.html`).
    - "Show reasoning" sits under General.
    - The default mode for new chats sits under Developer.
    - Settings has no search, though principle 10 asks for it.

    **Fix:** turn Interface into the home for how the app looks and behaves:
    - text size and density
    - send key (Enter or Ctrl+Enter)
    - default mode for new chats
    - show reasoning
    - show the composer hint
    - a keyboard-shortcut list

    Also add each setting to the Ctrl+K palette as "Settings: <name>", which gives you search for free.

18. **[should] S. Resets are uneven.** Generation has one tab-wide "Reset to recommended" plus change dots, but no per-row reset. Developer has "Reset to 10" and Skills has "Reset switches". On a clean prompt, Custom instructions shows a teal "Saved" button that looks clickable. **Fix:** add a small per-row reset that appears only when a value has changed, and use the same component everywhere. Show "Saved" as plain text, not a button.

19. **[should] M. Keyboard.** The only shortcuts are Ctrl+K, Ctrl+Shift+O, Ctrl+Shift+S and Esc. None is listed anywhere outside palette hints. There is no find in the open chat, no search across all chats, and no Up arrow to edit your last message. LM Studio has Ctrl+F and Ctrl+Shift+F [D: lmstudio.ai/blog/lmstudio-v0.3.27], Jan has Up-arrow edit [D: jan.ai/changelog/2026-05-22-jan-v0.8.0] and Open WebUI documents its shortcuts [D: docs.openwebui.com]. **Fix:** add the three, plus a shortcuts card. Custom bindings can come later.

20. **[should] M. "Which models are loaded?" is answered in the wrong place.** Loaded models and Unload live in Settings › Model, but VISION names this as a Monitor question. **Fix:** add a "Loaded models" card to Monitor (name, VRAM, time until it unloads) that reuses the existing code. Keep a link to it from Settings.

21. **[nice] S. Palette polish.**
    - Results have no icons.
    - Shortcuts sit in parentheses inside descriptions instead of right-aligned key labels.
    - The palette doesn't find chats by title.
    - The Roadmap's rail icon (bottom) looks like a menu or collapse button.

    **Fix:** add icons and right-aligned keys, include chat titles in the results, and give Roadmap a map or flag icon.

22. **[nice] M. Chat list and data.** There are no pins or folders, no per-chat export (Markdown or JSON), and no backup or "Delete all chats" (the handoff lists that as not ported). Open WebUI has folders, tags and pins [D: docs.openwebui.com/features]. **Fix:** start with pin, Export chat… and Delete all (with confirmation).

23. **[nice] M. A fit check before choosing a model.** Jan labels each model Fits / May be slow / Won't fit [D: jan.ai v0.8.0]. LM Studio estimates memory including context length [D: lmstudio.ai/blog/lmstudio-v0.3.27]. Observatory uniquely has live free VRAM *and* the per-model context setting, so it can do this honestly. Put the label in the model picker.

24. **[nice] M. Monitor depth.**
    - Task Manager separates dedicated and shared GPU memory, and since August 2026 shows per-process GPU and NPU memory [D: techcommunity.microsoft.com … 4545150].
    - HWiNFO has min/max/average columns and CSV logging [D: help.xmg.gg].
    - Observatory shows GPU temperature and power only as text, with no history.

    **Fix:** add a temperature and power sparkline, and a shared-memory line once nvidia-smi can provide it. CSV export can wait for saved history.

25. **[nice] L. Branching on edit and regenerate**, with ‹ 1/2 › arrows. Msty branches on regenerate [D: docs.msty.app changelog]. ChatGPT users complained when its arrows were replaced by "Branch in new chat" [A: community.openai.com], so use arrows.

26. **[nice] S. An optional "Ask before each lookup" switch for Developer mode.** LM Studio, Jan, Claude desktop and Zed all offer per-call approval [D: lmstudio.ai v0.3.17, jan.ai v0.8.0, zed.dev/docs/ai/tool-permissions]. Observatory reports lookups after the fact. That is fine as the default, but some people will want the stricter option.

## (c) Comparison by area

| Area | Observatory | Best competitor | Gap |
|---|---|---|---|
| Chat basics | Edit, retry, stop, Markdown, reasoning, per-reply tok/s | ChatGPT / Open WebUI | No branching, no find in chat, no pins or folders, no export |
| Model choice | Per-chat picker, details, unload | Jan, LM Studio | No "fits / won't fit" estimate before use |
| Parameters | Per model, plain help, recommended values | Open WebUI (per chat, model and user) [D] | No per-chat override; uneven resets |
| Attachments | Images, text, PDF via pdf.js, exact extracted text shown | Jan (RAG with citation cards) [D] | No retrieval or citations for long documents (whole text is sent) |
| Tools / files | Read-only lookups in allowed folders, chips, refusals shown | Zed / Claude Code (allow, ask and deny rules) [D] | No per-call approval option; no MCP (fine for now) |
| Transparency | "What was sent": composed prompt parts, rounds, timings | LM Studio (token count includes tools) [D] | Already better; add a raw JSON copy and the response side |
| Context | Always-visible meter, 75 % banner | Claude Code `/context` breakdown [D] | Meter has no click-through breakdown; banner covers text |
| Monitor | CPU, RAM, GPU, VRAM, 1/5/15 min, shared crosshair | Task Manager / HWiNFO | No resting scale, no loaded-models card, no temp history, no shared GPU memory |
| Customisation | Theme, per-model options, skills | Open WebUI, ChatGPT (rebindable hotkey) [D] | Interface tab nearly empty; no shortcut list; no settings search |
| Footprint | About 238 MiB, Tauri | Claude desktop about 1.18 GB idle [A: GH #40633] | Better; idle CPU (about 7 %) should come down |

## (d) Architecture notes

**Good**
- Rust services are kept separate from thin bridges, and run off the main thread.
- The careful nvidia-smi loop-mode design (`observatory-core/src/gpu.rs` explains why).
- Three focused crates (core, ollama, chats).
- Pure UI logic is split into `*fmt.js` modules and tested: 92 Node tests, all passing on this run.
- 271 Rust tests.
- Strict CSP and a sandboxed preview origin.
- Few dependencies, all pinned.

**Not yet clean**
1. **There are two front ends in one workspace.** The root crate is still the egui app (`src/`, `tests/`, `eframe`). `README.md` describes it ("Overview → Mission Control", "GPU/VRAM not implemented"), which is stale for anyone landing on the repo. **Fix:** move egui to a tag or branch, take it out of the workspace, and rewrite the README around `app/`.
2. **`app/src-tauri/src` is a flat folder of 45 files (about 12k lines) with mixed naming.**
   - Most features follow `x_service` / `x_bridge` / `x_tests`.
   - Side chat breaks the pattern (`side_chat.rs`).
   - Preview splits into `preview_check` and `preview_service`.
   - Developer mode has `dev_policy`, `dev_tools` and `dev_service` but no `dev_bridge`: its commands go through `skills_bridge.rs`, which holds 11 commands for two features.

   **Fix:** one folder per feature (`chat/`, `skills/`, `dev/`, `preview/`, `uploads/`, `settings/`), each with `bridge.rs`, `service.rs` and `tests.rs`.
3. **Duplicated helpers.**
   - `off_main` is written out four times: `chat_bridge.rs:53`, `settings_bridge.rs:29`, `skills_bridge.rs:19`, `upload_bridge.rs:18`.
   - In the UI, `el()` is defined eight times.
   - `settings/ui.js` repeats nine helpers word for word from `pages/settings.js` (`el`, `setText`, `setHidden`, `button`, `card`, `row`, `toggle`, `note`, `showNote`).

   **Fix:** one Rust `bridge_util.rs`, one `js/dom.js`, and `pages/settings.js` importing from `settings/ui.js`.
4. **Two files are too big.**
   - `pages/chat.js` (1,333 lines) holds the list, models, meter, composer, turns, attachment wiring and side-chat wiring.
   - `chat_service.rs` (1,293 lines) also holds the tool loop.

   **Fix:** split the UI into `chat/list.js`, `chat/composer.js` and `chat/turns.js`, and move `run_turn` into its own `turn.rs`.
5. **CSS is organised by build phase, not by component.**
   - `tools.css` is headed "2d-5 …" and "2d-3/4 … Kept apart from app.css so other work…", which is a leftover from coordinating agents.
   - Settings styles are split between `app.css:456` and `tools.css:91/273`.

   **Fix:** `base.css`, `components.css`, `chat.css`, `monitor.css`, `settings.css`. Token use is good: about 510 `var(--…)` uses, and only 7 raw `px` font sizes, which should become tokens (`.md-code` 13 px, reasoning 13.5 px, kbd 10 px).
6. **Errors are plain text.** Services return `Result<_, String>` everywhere. That works for display, but the UI can't tell "Ollama down" from "bad input" without parsing words. A small error enum serialised as `{kind, message}` would fix it.
7. **Testing gaps.**
   - Page modules (`pages/chat.js`, `pages/settings.js`) have no tests apart from the mock previews.
   - The bundler's `ORDER` list is maintained by hand.
   - The biggest gap is outside the code: `docs/HANDOFF.md` says 2c, 2d-1, 2d-2 and 2d-5 are "not yet tried against the real Ollama or in the real window". A short scripted live run (`--ignored live`) of a real conversation, a real PDF and a real lookup would close it.
8. **Documentation drift.** HANDOFF says uploads and logs live under `%APPDATA%\local.observatory.app`, but the bundle identifier is `com.zead.observatory`, and `main.rs:156` uses `app_data_dir()`. The mock also uses two different roots. Pick one and correct the docs.

**Performance**
- 238 MiB private memory is fine. A bare Tauri app measured about 118 MB in one Tauri issue [A: github.com/tauri-apps/tauri/issues/5889], and Claude desktop reports about 1.18 GB idle [A: #40633].
- About 7 % of one core when idle is the bigger "leave it open all day" cost [I].
  - The UI already pauses when hidden.
  - Sampling runs every 500 ms (`telemetry.rs:37`), plus the nvidia-smi loop.
  - **Fix:** split the self-test's CPU figure by process (WebView2, Rust, nvidia-smi), and consider sampling every 1 s while Monitor isn't visible. History would still fill.

## (e) Already better than the competitors

- **"What was sent".** It breaks down the system prompt by source (custom instructions, CORE.md, skill list, Developer mode, each with character counts), lists every tool round with timings, and says that earlier reasoning is not sent again. No local app I found shows this [I, from the docs reviewed].
- **Refusals are shown, not hidden.** Examples: the ".env refused" chip, "3 parts left out for safety" in the HTML preview, and a skill that doesn't fit "isn't loaded".
- **Plain-English settings with their recommended value and its source** ("Recommended: 0.6 · set in the model"), plus the change dots.
- **Exact extracted PDF text** is shown before sending ("This is the text the model is given").
- **Side chat says plainly that it isn't saved** ("Not saved. Gone when you clear it or close Observatory.").
- **Monitor with GPU and VRAM in the same app as the chat.** No local chat app has this; LM Studio shows only load estimates [I].
- **Footprint, and its own self-test** of memory and idle CPU.

## Screens reviewed

Rendered with `app/preview/bundle.py` and captured with html_preview. All files were in the reviewing agent's scratch folder (not in the repo):

- `chat_open.html` (1280, dark)
- `chat_empty.html` (1280, light)
- `chat_mid.html` (800, dark)
- `chat_error.html` (1280, light)
- `chat_tools.html` (1280, dark)
- `chat_sent.html` (1280, dark)
- `chat_side.html` (1280, light)
- `chat_htmlprev.html` (1280, dark)
- `chat_attach.html` (1280, dark)
- `chat_dev.html` (1280, light)
- `chat_offline.html` (1280, dark)
- `chat_nomodels.html` (800, dark)
- `chat_meter.html` (1280, dark)
- `chat_preview.html` (1280, light)
- `palette.html` (1280, light)
- `mon5.html` (1280, dark)
- `mon15.html` (800, light, with hover)
- `set_gen.html` (1280, dark)
- `set_model.html` (1280, light)
- `set_gen2.html` (1280, dark)
- `set_ui.html` (1280, light)
- `set_skills.html` (1280, dark)
- `set_dev.html` (1280, light)
- `set_usage.html` (1280, dark)
- `set_data.html` (800, light)
- `roadmap.html` (1280, dark)

`mon_nogpu.html` and `chat_list.html` were generated but not captured.

**Not verified**
- The real window, real Ollama and real pdf.js. These are mock renders only.
- Focus rings and motion. Seen only on the dialog close button.
- Whether the palette backdrop really leaves the bottom 28 px unshaded. It may be caused by the bundler replacing `100vh` with 820 px.
- Dark/light parity of the disabled Send button.
- Rust tests. I ran the Node UI suite only (92 tests, all passing).
- Competitor features were checked from their docs and release notes, not by running the apps.
