# 05 · UX, visual design, accessibility and competitive gaps

*Discovery review, 2026-12-09. Branch `phase0-tauri-spike` at `e840e44`. Read-only: the only
change to the repo is this file. Reviewer 5 of 6.*

## What I looked at

- **Docs:** `docs/VISION.md` (principles 3, 7, 9, 10), `docs/ROADMAP.md`, `docs/HANDOFF.md`,
  `docs/architecture/research/2026-12-09-final-product-review.md` (most of its 26 items are now
  built: pins, find, export, shortcuts, Interface tab, ask-before-lookup, fit check, loaded-models
  card, Open folder buttons), and `docs/architecture/research/2026-12-10-ai-console-ux-research.md`.
- **Renders:** 39 preview bundles built with `app/preview/bundle.py` and its mock bridge. I
  screenshotted 20 of them with the html_preview tool, in both themes:
  - Monitor: live, empty/collecting, no GPU, unload dialog
  - Chat: open, empty-offline, no models, error, side chat, palette, long title with 82 % meter,
    "What was sent", ask card, export, large text
  - Settings: General, Model, Interface, Data
  - Roadmap

  I rendered widths of 800, 1024, 1100, 1280 and 1600 px. One extra bundle had its height
  forced to 500 px, to check the 800×500 minimum window with large text and the side chat open.
  Screenshots are in the session scratchpad, not the repo.
- **Code:** I read CSS and JS for focus, ARIA, live regions, keyboard handling, motion and
  target sizes, plus the chat service's edit and regenerate rules. I computed WCAG contrast for
  every colour token in `app/ui/css/tokens.css` (sRGB relative luminance).
- **Competitors:** a web research pass over official docs and changelogs for LM Studio, Jan,
  Open WebUI, Msty, T3 Code (and t3.chat), OpenCode, ChatGPT desktop, Claude desktop and
  Raycast AI. Anything the docs didn't confirm is marked *unverified*.

**What I could not do:**
- **No interactive browser.** The preview-tab tools are switched off for this thread, so I did
  not test tab order, focus movement or Esc live. Those findings come from reading the code.
  Native `<dialog>` with `showModal()` is used throughout, so Esc and focus trapping come from
  the browser.
- **No 2560 px render.** The preview tool stops at 1600 px, so ultrawide findings are inferred
  from the CSS `max-width` rules.
- **No real window, no Windows display scaling, no screen reader, no real Ollama.**
- **Large text checked only once.** I rendered Large text (with the side chat at 800×500), but
  not Small or Larger. Compact density was built but not screenshotted.

Severity: **High** = misleads the user, blocks a task or fails WCAG AA in a core flow.
**Medium** = visible friction or inconsistency. **Low** = polish.

---

## Findings by page

### Shell (rail, top bar, palette)

| # | Sev | Finding | Evidence |
|---|---|---|---|
| S1 | Medium | **The rail shows icons only.** Its labels exist only as tooltips and `aria-label`s. With three areas this is learnable, but the Roadmap icon at the bottom (a folded map) still reads as a "menu" control, and the rail will grow to eight areas. | `shell.js:58-66`; every screenshot |
| S2 | Low | **The palette shows shortcuts two ways.** Some appear as right-aligned key caps (Ctrl Shift O); others sit in brackets inside the hint text: "Highlight words in the open chat (Ctrl+F)", "(Ctrl+Shift+F)". | `chat/commands.js:30,34`; `chat_pal` render |
| S3 | Low | **"Go to Chat" is the first result while you are already on Chat.** | `chat_pal` render |
| S4 | Medium | **The status line is announced constantly.** `#status` is `role="status" aria-live="polite"`, and on Monitor its text changes every sample ("Updated 0.1 s ago", "Updated 0.3 s ago"…), so a screen reader keeps reading it out. See A3. | `index.html:26`, `format.js:70` |

### Monitor

| # | Sev | Finding | Evidence |
|---|---|---|---|
| M1 | **High** | **"Which models are loaded?" is answered below the fold.** The Loaded models card is placed after the four charts (`loadedcard.js:38`, before Sources). At 1280×800 it is fully off-screen, and VISION names this as the Monitor's key question. | `mon_live` 1280 render: the charts fill the viewport |
| M2 | Medium | **Empty-state text is struck through.** "Collecting samples…" and "No GPU readings" are centred on the 50 % gridline, so the line runs through the words. | `mon_empty`, `mon_nogpu` renders; `chart.js:92` |
| M3 | Medium | **Fit is enabled on charts with no data** (no GPU, or still collecting). That is a control with nothing behind it (principle 3). | `mon_nogpu`, `mon_empty` |
| M4 | Medium | **The no-GPU VRAM card is a bare "—" with no reason.** The GPU card beside it explains "nvidia-smi was not found…". | `mon_nogpu` 1600 render |
| M5 | Medium | **Ultrawide wastes the screen.** `.page { max-width: 1120px }` (`app.css:48`) leaves about 1,300 px of empty margin at 2560. A monitoring page is where extra width pays: wider charts, or the Loaded models card beside them. | CSS; the 1600 render already shows 270 px gutters |
| M6 | Low | **The Fit toggle is 20 px tall.** That is below the 24 px minimum in WCAG 2.5.8. | `app.css:77` (`line-height:18px`) |
| M7 | Low | **The footer sits outside the page background.** "History covers this session only…" sits below the content panel in the previews. This may be an artefact of the preview's `vh` replacement; check in the real window. | `mon_live`, `mon_empty` |
| M8 | Low | **Unload dialog: good.** The wording is plain and Cancel is the default. No change needed. | `mon_unload` |

### Chat

| # | Sev | Finding | Evidence |
|---|---|---|---|
| C1 | **High** | **Regenerate and edit throw away the previous answer, with no undo.** Only the last message can be edited (`chat/service/mod.rs:53`). Editing truncates everything after it (`:471`), and regenerate replaces the reply. For an app built on transparency and ownership, losing a good answer to an experiment is the biggest gap in the chat. (Branching is planned for Phase 3.) | code |
| C2 | Medium | **The header is crowded at normal widths.** At 1280 with the list open, the title is cut to "Rust ownership, ex…" because the mode switch, meter, thinking chip, model picker with "· Fits" and side-panel button take about 700 px. With the side chat open, the meter loses its numbers. | `chat_open` and `chat_side` at 1280 |
| C3 | Medium | **The context meter has no label** ("473 / 8.2k"), and "Fits" next to the model doesn't say what it fits. Both have tooltips, but a newcomer can't read them at a glance. | `chat_open`; `meter.js:50`; `fit.js:56` |
| C4 | Medium | **"Memory" means two things.** The context banner says "using 82% of the model's memory", and "What was sent" says "Memory (context)". On Monitor, "Memory" means system RAM. Calling context "memory" in an app that also shows RAM and VRAM will confuse people, especially beside a CUDA out-of-memory error. | `context.js:62`, `sentfmt.js:74`, `meter.js:70` |
| C5 | Medium | **The side chat squeezes the conversation.** At 1280 with both panels open, the conversation gets about 560 px. At 800×500 with Large text it gets about 430 × 200 px of readable thread. The side chat also doesn't say which model answers. | `chat_side`, `chat_h500` |
| C6 | Medium | **The error card has no next step.** "The model ran out of memory (CUDA…). Close other GPU programs or pick a smaller model" doesn't link to the live VRAM, Loaded models or Unload. These are Observatory's unique strengths and they are one click away. | `chat_err` |
| C7 | Low | **Placeholders disagree.** Offline says "Start Ollama to chat", but "No models installed" still says "Message your local AI". The `ollama pull llama3.2` command also breaks across two lines in the banner. | `composer.js:48`; `chat_nomodels` |
| C8 | Low | **Allow/Deny has no "for this chat" or "always for this folder".** Every lookup asks again. It also doesn't show *why* the model wants the file, although the reasoning or tool arguments are available. | `chat_ask` |
| C9 | Low | **Export goes only to a fixed exports folder.** There is no "Save as…" and no "export all chats" or backup. | `chat_export`, `exportdialog.js` |
| C10 | Low | **The Stop button changes colour.** In light theme it is near-black while Send is teal, so the composer's main button changes colour when a reply starts. | `chat_ask` |
| C11 | Good | Already strong and worth keeping: the offline and no-model banners with Try again and Copy, dimmed suggestions, "saw main chat (4 messages)", "What was sent" with Copy request (JSON), the ask card with its countdown, the find bar, pins and export. | renders |

### Settings

| # | Sev | Finding | Evidence |
|---|---|---|---|
| T1 | Medium | **The tab strip gives no sign it scrolls.** At 800 px it becomes one row that scrolls sideways, which fixes the old wrap. But "General" is cut to "eral" with no fade, arrow or other cue that more tabs are off to the side. | `set_data` 800; `app.css:519` |
| T2 | Medium | **"Delete all chats" fails contrast in dark theme.** The button is white text on `#ff7a7a`, which is 2.5:1. | `app.css:193`; `set_data` dark |
| T3 | Medium | **There is no settings search** apart from the palette. The palette lists only about 6 "Settings:" entries (`pages/settings.js:720-730`), not each setting. Principle 10 asks for searchable settings. | code |
| T4 | Low | **General feels thin.** It holds custom instructions plus About. The model picker here is a native `<select>`, while the chat header uses a styled picker with fit labels, so the same choice looks different in two places. | `set_gen`, `set_model` |
| T5 | Low | **Two principle-10 items are missing:** choosing which pages and panels show, and rebinding shortcuts. Both are reasonable to defer, but neither is on the Roadmap. | VISION §10 |
| T6 | Good | Interface now has Theme, Text size, Density, Send key, Key hint, Reasoning and Mode, each with "Default: X (in use)". Model shows Loaded right now, with "Watch on Monitor". | `set_ui`, `set_model` |

### Roadmap

| # | Sev | Finding | Evidence |
|---|---|---|---|
| R1 | Low | **It doesn't feel broken, but it reads like a developer page.** "Phase 3", "Phase 4"… mean nothing to an ordinary user. The right-hand column "In the side rail" repeats itself three times and isn't a link. | `roadmap` render |
| R2 | Low | **Stale text.** The Monitor summary omits the Loaded models card and Unload. LOCAL and "LOCAL's test manifests" are insider names. | `areas.js:25`, `:39` |
| R3 | Low | **Unclear status words.** Chat and Settings are "Experimental" while Monitor is "Implemented", and nothing on the page says what Experimental means to the user ("works; may change; tell us what breaks"). | `roadmap` |

---

## Accessibility findings

**Contrast**, computed with the WCAG 2.x formula. AA asks for 4.5:1 for text and 3:1 for large
text and for UI parts such as focus rings.

| Token pair | Dark | Light | Verdict |
|---|---|---|---|
| `--text` on bg / surface | 15.4 / 14.5 | 15.6 / 16.6 | pass |
| `--text-2` on bg / surface | 9.7 / 9.1 | 7.3 / 7.8 | pass |
| `--muted` on bg / surface / surface-2 / surface-3 | 5.5 / 5.2 / 4.8 / 4.2 | **4.2 / 4.5 / 4.1 / 3.7** | **light fails AA** on bg, surface-2 and surface-3 (hints, "Default: …" lines, timestamps, chat group headings) |
| `--accent` as text (links, active tab) | 10.2 / 9.6 | **3.8 / 4.0** | **light fails AA** for normal text |
| `--on-accent` on `--accent` (primary buttons) | 9.2 | **4.0** | **light fails** (13 px / 500 weight is not "large") |
| `--ok` / `--warn` as text | 10.3 / 10.6 | **3.3 / 3.4** | **light fails** |
| `--bad` as text | 7.5 | 4.8 | pass |
| white on `--bad` (`.btn-danger`) | **2.5** | 5.1 | **dark fails** |
| `--focus` ring (3 px, 35 % / 28 % alpha) against bg | **2.2** | **1.4** | **fails 3:1 in both themes** |
| `--border` on surface | 1.2 | 1.3 | fine for decoration, but input boundaries need 3:1 (WCAG 1.4.11); inputs rely on `--border` or `--border-strong` (1.5) |
| chart series on surface | 7.4–9.6 | 4.0–5.4 | pass (non-text 3:1) |

| # | Sev | Finding | Evidence |
|---|---|---|---|
| A1 | **High** | **Focus is hard to see, and invisible in Windows contrast themes.** The global rule is `:focus-visible { outline: none; box-shadow: var(--focus) }`, at 1.4:1 in light and 2.2:1 in dark. In Windows contrast themes (`forced-colors`) box-shadows are removed, so keyboard focus disappears completely. The CSS has no `forced-colors` or `prefers-contrast` rules. | `app.css:10`, `tokens.css:46,74,103` |
| A2 | **High** | **The light theme fails AA on secondary text, links, success and warning text, and primary buttons.** See the table. Fix by darkening the tokens: about `#5f6773` for muted, `#0b7a6c` for accent, `#17804a` for ok, `#8f5c12` for warn. | `tokens.css:57-76` |
| A3 | Medium | **Screen readers hear too much in one place and too little in another.** The Monitor status announces about once a second (S4). A finished or failed chat reply announces nothing: there is no live region or `aria-busy` on the thread, so a screen-reader user doesn't learn when the answer is ready. | `index.html:26`; grep shows no live region in `chat/turns.js`, `render.js` or `pages/chat.js` |
| A4 | Medium | **Arrow keys work in some radio groups but not others.** They work in Interface and the Settings tabs (`uitab.js:32`, `settings.js:116`). The Chat/Developer switch (`devbar.js:173`), the import conflict choice (`data.js:68`), Developer (`devtab.js:27`) and preview size (`preview.js:125`) use `role="radio"` buttons with no arrow keys and no roving tabindex. They can still be reached with Tab, but they break the ARIA pattern they announce. | code |
| A5 | Low | **Reduced motion is partly honoured.** `--dur` drops to 0 and the typing and pulse animations stop. But "jump to latest" uses `behavior:'smooth'` regardless (`pages/chat.js:342`). | code |
| A6 | Low | **Some targets are below 24 px:** the Fit toggle (20 px) and the chat-list hover actions. Icon buttons are 32 px and rail items 40 px, which is fine. | `app.css:77,195` |
| A7 | Info | **Esc and focus trapping:** all 13 dialogs are native `<dialog>` with `showModal()`, so Esc closes them and focus is trapped by the browser. Not tested live. | grep `showModal` |
| A8 | Info | **Scaling:** Tauri's `minWidth: 800, minHeight: 500` are logical pixels, so at 125 % and 150 % the CSS viewport is still at least 800×500 and the layout breakpoints hold. Not tested on a real scaled display. The tightest case is 800×500 with Larger text and the side chat open. With Large text plus the side chat it is usable but leaves about 200 px of thread. With Larger text, the header plus composer plus footer will leave less, so rendering that case is a must-do in the owner's real-window check. | `chat_h500` |

---

## Feature-gap table

Value is to *this owner*: a local-first power user who wants transparency and ownership.
Effort: S ≤ 1 day, M ≤ 1 week, L > 1 week. Competitor facts come from their official docs or
changelogs (December 2026) unless marked *(unv.)*.

| Area | Feature | Who has it | Observatory | Value | Effort |
|---|---|---|---|---|---|
| Model management | Browse and download models in-app | LM Studio, Jan, Msty | None (terminal `ollama pull`) | Medium (L3 action; needs the owner's decision) | M |
| | Fit estimate before choosing | Jan ("fits your machine"), LM Studio | **Yes** (Fits / Tight / Won't fit from live free VRAM) | — | done |
| | Loaded models with VRAM, auto-unload timer, unload | LM Studio Developer tab | **Yes** (Monitor and Settings) | — | done (move it up, M1) |
| | Per-model presets | LM Studio, Jan, Open WebUI Model Builder | Per-model options and thinking | Medium: named presets ("Precise", "Creative") | S–M |
| Chat organisation | Full-text search | Open WebUI, ChatGPT; LM Studio *(unv.)* | **Yes** (titles and message text, with a snippet) | — | done |
| | Pins | Open WebUI | **Yes** | — | done |
| | Folders / projects | LM Studio (nested folders), Open WebUI, Msty, ChatGPT, Claude | None | Medium | M |
| | Tags | Open WebUI | None | Low | S |
| | Edit any message, versions with ‹ 1/2 › | Open WebUI, Jan (0.8.3), Msty, ChatGPT | Last message only; destructive | **High** (C1) | L |
| | Fork from a message / branch map | Open WebUI, Msty, t3.chat | None | Medium | M after versions |
| | Temporary / unsaved chat | Open WebUI `/temporary`; side chat is similar | Side chat only | Low | S |
| | Export all / backup and restore | LM Studio (plain JSON on disk) | Per-chat MD/JSON only | High (owner rule: no LOCAL import without backup/restore) | M |
| Prompt library | Saved prompts / slash prompts with variables | Open WebUI, Raycast AI Commands, Msty | Skills (`/name`) and custom instructions | Medium: "/" autocomplete over skills plus a few saved prompts | M |
| | Personas / assistants | Jan, Msty, Raycast Presets | None | Low–Medium | M |
| RAG / knowledge | Attach files | all | **Yes** (images, text, PDF text, exact text shown) | — | done |
| | Knowledge collections with citations | Open WebUI, Msty Knowledge Stacks, Jan (citation cards) | None; whole text is sent | Medium (bounded by local context) | L |
| Multi-model | Side-by-side compare | Msty Split Chat (prompt sync), Open WebUI (plus Arena), LM Studio split view | None | **High**: this owner runs 25 models; pairs with Lab/benchmarks | M |
| Agent / tool UX | MCP | LM Studio, Jan, Open WebUI, Msty, Claude, Raycast, OpenCode | None (built-in read-only lookups) | Medium (Phase 4) | L |
| | Inline tool timeline | Jan (0.8.3), Claude | Tool chips and "What was sent" | — | done |
| | HTML/SVG preview | Jan (0.8.3) | **Yes** (sandboxed) | — | done |
| Permissions UX | Allow once / always / reject | LM Studio, OpenCode | Allow / Deny per call, timeout = deny | **High** | S–M |
| | Rule model allow/ask/deny per tool + path pattern, tighten-only policies | OpenCode | Allowed folders and refusal of private files | High (Phase 4 spec already says deny > ask > allow) | M |
| | Edit arguments before running | LM Studio | None | Low | S |
| Observability | Per-request inspector (exact body) | LM Studio logs (server-side); none at Observatory's depth | **Yes, best in class** ("What was sent", Copy request JSON) | — | done |
| | Server / runtime log view | LM Studio Developer tab | Log folder plus Open folder | Medium: an in-app log tail | S–M |
| | Usage dashboards (tokens over time) | Open WebUI analytics | Usage tab (totals) | Medium | M |
| | Hardware + inference correlation | **nobody** | Monitor plus per-reply tok/s, in separate places | **High differentiator** | M |
| Local-first / privacy | Offline, no telemetry | Jan (opt-in analytics), LM Studio, Msty *(unv.)* | **Yes, by principle** (loopback-only, CSP) | — | done |
| | Local API server for other apps | LM Studio, Jan | None (out of scope) | Low | — |
| Polish | Global quick-ask hotkey / companion window | ChatGPT (Alt+Space), Claude Quick Entry, Raycast | None | Medium (system-wide hotkey; needs the owner's decision) | M |
| | Command palette | OpenCode, Raycast | **Yes** | — | done |

---

## Differentiation opportunities

Observatory shouldn't try to out-feature Open WebUI or Msty. It wins where only it can connect
the dots on this one machine:

1. **"Why was that slow / why did it fail?"** in one place. A reply's stats (TTFT, tok/s, load
   time) already exist, and so do the Monitor's GPU, VRAM and Loaded models. Link them:
   - each reply's stats line opens a mini timeline with GPU %, VRAM and the model load for that
     turn
   - the OOM error card (C6) offers "See VRAM" and "Unload other models"

   No competitor joins hardware telemetry to individual turns.
2. **Transparent permissions.** OpenCode's allow/ask/deny rule model is the best on the list,
   but it lives in a config file. Observatory can show the rules as readable sentences, offer
   Allow once / for this chat / always for this folder in the ask card, and keep an audit page
   of every lookup ever allowed or denied (the data is already in `skills-audit.jsonl` and in
   the stored lookups). "Show me why" becomes a link from the chip to the rule that decided it.
3. **Non-destructive history.** Branching with version arrows, plus "What was sent" for *each*
   version, lets people compare prompts and models honestly. Msty's split chat plus Observatory's
   inspector makes a lightweight Lab before Phase 7.
4. **Ownership.** Chats are plain JSON in a known folder. Make that visible: one-click backup
   and restore of the whole data folder, export all, and an "Open data folder" button. This also
   meets the programme's own rule (no LOCAL import until backup and restore exist).
5. **Honest status everywhere.** Keep the Implemented / Experimental / Planned badges, but say
   what they mean to the user (R3). Competitors don't do this, and it builds trust.

Don't copy: Channels, Notes, Arena Elo, cloud sync, an app store for MCP servers, or the
built-in model download before L3 is approved. None of these serves a single-owner local
workstation now.

---

## Recommendations

Ordered by value for effort. Each has acceptance criteria that can be checked in the preview
bundle, plus the real window where stated.

| # | Recommendation | Effort | Acceptance criteria |
|---|---|---|---|
| 1 | **Fix focus visibility** (A1): use a solid 2 px `outline` in `--accent` with a 2 px offset instead of the translucent shadow, and add an `@media (forced-colors: active)` rule using `outline-color: Highlight`. | S | Focus indicator ≥ 3:1 against the next colour in both themes. With Windows contrast themes on, Tab through rail → palette → chat list → composer and focus is visible at every stop. |
| 2 | **Fix the light-theme tokens and the danger button** (A2, T2). | S | The contrast script (as in this review) shows ≥ 4.5:1 for `--muted`, `--accent`, `--ok` and `--warn` on bg and surface-2, white on accent ≥ 4.5:1, and `.btn-danger` text ≥ 4.5:1 in dark. Add a Node test that checks token pairs. |
| 3 | **Move Loaded models to the top of Monitor** (M1), under "Now". Optionally lay it out beside the charts when the window is wider than 1600 px (M5). | S | At 1280×800 the card's first row is visible without scrolling; at 2560 the page uses the width. |
| 4 | **Stop the status chatter and announce replies** (S4, A3). Make the freshness text non-live and announce only state changes (fresh ↔ stale). Add a polite live region that says "Reply finished" or "Reply failed: …". | S | With NVDA, Monitor is silent while it stays fresh; a finished reply is announced once. |
| 5 | **Chart empty-state polish** (M2–M4, M6). Put the note on a background chip, disable Fit when there are no points, give the VRAM card the same reason as GPU, and make Fit at least 24 px. | S | `mon_empty` and `mon_nogpu` renders show no line through the text and a disabled Fit; the VRAM card says why. |
| 6 | **Wording pass** (C4, C3, R1–R3, C7, S2). Say "context" (with "the model's working memory" once in the meter's help), label the meter "Context 473 / 8.2k", make "Fits" read "Fits in VRAM", use one placeholder rule, show palette keys as caps everywhere, and refresh the Roadmap text: no "Phase N", say what Experimental means, mention Loaded models. | S | grep shows no "model's memory"; palette hints contain no "(Ctrl"; Roadmap tests are updated. |
| 7 | **Actionable errors** (C6). For out-of-memory or load failures, offer "See VRAM on Monitor" and "Unload other models…" (using the existing confirm). | S | `+error` render shows both actions; Unload reuses the existing dialog. |
| 8 | **Ask card scopes** (C8): add Allow once / Allow for this chat / Always for this folder, plus a Settings list of saved permissions, each with a reset. | M | "Always" is stored and visible in Settings › Developer with a per-entry remove. Deny always wins. Timeout still denies. "What was sent" shows which rule decided each lookup. |
| 9 | **Branching on edit and regenerate** (C1) with ‹ 1/2 › arrows and "What was sent" per version. Allow editing any user message. | L | Regenerate keeps the old reply reachable. Editing message 2 of 6 keeps the old path. The JSON stays LOCAL-compatible (unknown fields survive). Tests cover the storage. |
| 10 | **Backup, restore and export-all** (feature gap, programme rule). | M | One button writes a dated zip or folder copy of chats, uploads and settings, and restore round-trips it in a test. Delete all and the LOCAL import offer "Back up first". |
| 11 | **Turn-to-hardware link** (Differentiation 1). | M | Clicking a reply's stats line shows GPU %, VRAM and model load across that reply's time span, from session history ("not recorded" when outside it). |
| 12 | **Side-by-side compare** (two models, one prompt, synced) as a Chat mode or the first Lab feature. | M | Two streams render side by side with their own stats and "What was sent"; it works at 1280 and degrades to tabs at 800. |
| 13 | **Settings search and full palette coverage** (T3). Add every setting row as a palette entry that scrolls to and highlights it, or a filter box above the tab list. | S–M | Typing "send key", "density" or "temperature" in Ctrl+K jumps to that row. |
| 14 | **Narrow-window behaviour** (C2, C5, T1). Below about 1100 px with the side chat open, fold the chat list automatically. Show the side chat's model. Add fade edges to the scrolling Settings tabs. | S | The 1280 render with side chat shows the full meter text, and the 800 Settings render shows a scroll cue. |
| 15 | **Radio-group keyboard consistency** (A4) and smooth scroll gated by reduced motion (A5). Extract one shared `segmented()` helper. | S | Arrow keys move the selection in all five radio groups; a Node test covers the helper. |

Not recommended now: model downloads in-app (L3, needs the owner's decision), MCP (Phase 4),
RAG collections (L), a global hotkey (system-wide; ask the owner first), tags (low value at
this owner's chat volume once folders or search exist).

### Competitor sources

- LM Studio: https://lmstudio.ai/changelog/lmstudio, https://lmstudio.ai/blog/lmstudio-v0.3.17,
  https://lmstudio.ai/docs/app/basics/chat, https://lmstudio.ai/docs/developer/core/server
- Jan: https://jan.ai/changelog, https://docs.jan.ai/desktop/privacy
- Open WebUI: https://docs.openwebui.com/features/,
  https://docs.openwebui.com/features/chat-conversations/chat-features/
- Msty: https://docs.msty.ai/studio/, https://docs.msty.ai/studio/v3/conversations/split-chat
- T3 Code: https://github.com/pingdotgg/t3code
- OpenCode: https://opencode.ai/docs/, https://opencode.ai/docs/permissions/
- ChatGPT Windows app: https://help.openai.com/en/articles/9703738-chatgpt-windows-app
- Claude: https://claude.com/download, https://claude.com/blog/interactive-tools-in-claude
- Raycast: https://manual.raycast.com/v1/ai, https://raycast.com/changelog
