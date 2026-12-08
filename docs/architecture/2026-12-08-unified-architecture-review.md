# Unified architecture review: Observatory + LOCAL

*2026-12-08 · branch `unified-architecture` · status: **recommendation awaiting the owner's
decision**. Amended the same day by `2026-12-08-providers-and-harnesses.md` (interchangeable
inference providers and agent harnesses); where they differ, the addendum wins. Nothing in either project has been migrated, and no dependency or security
boundary has been added.*

## 1. Question

Observatory (native Rust/egui) and LOCAL (`S:\AI\LOCAL`, Node + plain-JS browser chat) are to
become **one** desktop application covering chat, models, monitoring, agents, creative tools,
sessions/memory, experiments/traces, model introspection and unified settings. Which
architecture best serves the *finished* product?

1. **A. Native egui:** keep Rust/egui and translate LOCAL's features into native widgets.
2. **B. egui + embedded web views:** keep egui and embed web-rendered panels where they help.
3. **C. Tauri 2:** a Rust core with a WebView2 frontend, reusing LOCAL's frontend and
   Observatory's Rust capabilities.

## 2. Evidence: what exists today

### Observatory (`S:\AI\Observatory\rust-observatory`)

**Size:** ~2,000 lines of Rust in `src/` and ~1,600 lines of tests (54 tests, all passing,
fmt/clippy clean).

**What works:**
- Live CPU/RAM from an owned background sampler with a joinable shutdown.
- Stale marking and an in-session history (ring buffer plus charts).
- Honest status badges.
- A 49-page catalogue, 46 pages of which are still Planned.

**Which parts are worth keeping:**
- **The Rust backend** (`telemetry.rs`, `history.rs`, `readings.rs`, ~520 lines) has no UI
  code in it. It is the reusable core.
- **The egui UI** (`app.rs`, `pages/*`, ~600 lines) is mostly placeholders.
- **The way the project works** is also worth keeping: tests written first, audit IDs,
  "verified, not claimed".

**Dependencies:** eframe 0.33.3 and sysinfo 0.37.2, all permissive. No network code.

### LOCAL (`S:\AI\LOCAL`)

Full inventory by a read-only review agent. I spot-checked the key claims against the code:
`app/package.json`, `server/security.js:30-100` and `public/js/api.js:40-80`. LOCAL is not
under git, so it was treated as read-only.

**Runtime:** Node 24 with built-in modules only. The one library is `pdfjs-dist` 6.5.438
(Apache-2.0). There is no build step.

**Size:** about 9,600 lines of JS.
- Frontend: about 5,400 lines over 27 ES modules, plus 1,308 lines of CSS with ~360
  design-token uses, light/dark themes, three breakpoints and reduced-motion support.
- Server: about 4,200 lines over 36 modules.
- Tests: 152 automated tests with a fake Ollama, plus manual scripts.

**Accepted by the owner, polished and working:**
- Streaming chat: stop, edit the last message, regenerate, reasoning view, per-reply stats.
- Chat history with search and rename.
- Model list, details, loaded models and unload; per-model sampling and context settings.
- Context meter.
- Skills: token-budgeted prompt snippets with an audit log.
- Attachments: PDF via PDF.js, text, and images for vision models.
- Read-only developer file tools with a strict path policy.
- Side chat.
- A sandboxed HTML preview.
- Basic usage monitoring: CPU, RAM, GPU via `nvidia-smi`, and token totals.

**Missing:** memory, prompt library, retrieval over documents (RAG), image/audio/video,
agents beyond four read-only tools, experiments, introspection, model pull/delete.

**Security:**
- Listens on 127.0.0.1 only and checks the Host, Origin and Sec-Fetch headers.
- A per-start token compared in constant time.
- A strict content-security policy (CSP) with no inline script.
- Markdown is turned into a data tree and inserted only as text nodes (no `innerHTML`).
- No CORS; changes only via JSON POST.

**Known weakness:** any local process can `GET /` and read the token. This exists only
because the UI is a browser tab talking to an HTTP server.

**Storage:** JSON files under `app/data/` (one file per chat, version 1 schema), written
atomically. `settings.json` is flat. Search re-reads every file.

### The machine

- WebView2 Runtime 158 is installed (Evergreen, part of Windows 11).
- Node 24.19 and npm 11.17 are installed.
- rustc is 1.100.1.
- Tauri crates are **not** in the offline Cargo cache, so option C needs one approved online
  `cargo fetch`, ideally followed by `cargo vendor` so later builds stay offline.

## 3. What the finished product demands

Weighting each requirement against each option:

| Requirement | A. egui | B. egui + web | C. Tauri |
|---|---|---|---|
| Chat: streaming markdown, code highlighting, maths, text selection, copy | Possible with crates (`egui_commonmark`, syntect); text selection across a long transcript and large scrolling text are known egui weak spots | Chat panel in a web view | Native to the platform; LOCAL's renderer reused as is |
| Sandboxed HTML/artifact preview | Impossible without a web view | Web view | Built in (iframe sandbox + CSP), already implemented in LOCAL |
| Image gallery, **video and audio playback** | Images fine; video needs an ffmpeg binding (LGPL/GPL licence risk and much work); audio needs extra crates | Web view | `<video>`/`<audio>` built in |
| Workflow/node graphs (agents, ComfyUI) | Crates exist (e.g. egui-snarl), less mature | Either | Mature permissive libraries, or SVG/canvas |
| Activation and attention heatmaps, large charts | Very good: GPU painter or custom wgpu | Either | Very good: canvas/WebGL/WebGPU |
| Live monitoring at low cost | Best: one process, repaint on data | Mixed | Good: Rust samples and pushes events; the webview redraws only changed elements |
| Visual quality and typography (owner priority) | egui's own text rasteriser and immediate-mode look; styling possible but limited (no CSS layout, little motion) | Two visual languages side by side | Full CSS: system fonts with ClearType/DirectWrite, grid/flex layout, motion; LOCAL's design system already exists |
| Accessibility (screen readers, keyboard) | AccessKit, workable but young | Mixed | Mature (ARIA); LOCAL already uses it |
| Memory and CPU | Lowest (single process; inferred, not measured here) | Highest of the egui options | Higher: WebView2 is Chromium-based and multi-process. Public numbers are unreliable ([Tauri issue #5889](https://github.com/tauri-apps/tauri/issues/5889) reports Electron-like usage) and **must be measured** |
| Security surface | Smallest: no web content | Both surfaces, plus native/web glue | Web content inside a capability-checked IPC sandbox. **Removes** LOCAL's open HTTP port and token-in-page weakness |
| Reuse of existing work | Keeps ~600 lines of egui UI; **rewrites** 5,400 lines of accepted LOCAL UI | Partial both ways | Keeps the Rust core and LOCAL's UI; **rewrites** ~600 lines of egui placeholders; **translates** LOCAL's Node server to Rust |
| Development speed for 40+ feature pages | Slowest: every widget is custom | Slow: two toolkits | Fastest: web UI ecosystem; agents are fluent in it |

### Why B is ruled out

Embedding web views inside an egui window means native child windows layered over a GPU
canvas. That brings z-order, focus, DPI-scaling and resize problems, two styling systems,
and two ways of passing state. It carries the web view's cost without the web platform's
coherence. It only makes sense for one or two isolated panels. This product's centre, chat
and media, *is* those panels.

### Why not A, despite its strengths

A has the best footprint and the smallest attack surface, and it is what exists. But the
finished product is dominated by rich content: long formatted transcripts, previews,
galleries, video, audio, graphs. For each of these the web platform is mature and egui is
not. A would also discard the owner's most finished and accepted work, LOCAL's UI. The
owner has also set visual quality as a priority, and that is where egui is weakest.

## 4. Recommendation

**C: a unified Tauri 2 application with a Rust core**, built as follows.

1. **Rust core: all privileged work.**
   - Telemetry (Observatory's sampler and history, unchanged in substance).
   - The Ollama client, storage, file policy, skills, the tool loop and the permission
     checks, all *translated* from LOCAL's Node server, using its 152 tests as the
     behavioural spec.
   - **No Node sidecar.** One process family, one security model, no dependence on a system
     Node install.
2. **Frontend: LOCAL's `public/` code, reused directly.**
   - Keep its no-build ES-module style and design tokens, and grow it with native Web
     Components for shared pieces.
   - Only the transport changes: `api.js` swaps `fetch`/NDJSON for Tauri `invoke` and
     `Channel` streaming.
   - PDF.js keeps running in a web worker.
3. **No open port.**
   - The UI is served through Tauri's custom protocol and talks to the core over IPC checked
     by capability files.
   - LOCAL's CSP carries over unchanged in spirit.
   - Ollama access stays loopback-only (`127.0.0.1:11434`), from Rust.
4. **The egui UI is retired once the new shell reaches parity.**
   - The egui code stays on `master` and on `telemetry-stages-0-3` as the preserved working
     version.
   - LOCAL keeps running unchanged until the unified app reaches chat parity and the owner
     accepts it.

**Confidence:** high on the direction. It is **not yet verified on this machine** for memory
use, offline build behaviour, or WebView2's handling of the preview-isolation headers. Phase
0 below measures all three before any migration starts. If the measured idle cost is
unacceptable, A remains the fallback, and this document says what it would cost.

### What C costs (honestly)

- **Two languages,** Rust and JavaScript, and an IPC contract to design and test.
- **Higher idle memory** than egui. Tauri's own issue tracker suggests it is closer to
  Electron than the marketing claims. To be measured.
- **New dependencies:** Tauri 2 and its crate tree (MIT/Apache-2.0), plus one online fetch.
  Later frontend libraries, such as a chart or graph library, each need approval.
- **A web content security surface** inside the app. This is mitigated by Tauri's
  capabilities, a strict CSP, and LOCAL's existing rule that model output never becomes
  HTML.

## 5. Feature migration inventory

**Reuse** = moves over with small changes. **Translate** = same behaviour, rewritten
(usually JS→Rust). **Replace** = superseded by a better mechanism. **New** = exists in
neither.

| Feature / module | From | Disposition | Notes |
|---|---|---|---|
| CPU/RAM sampler, collectors, joinable shutdown (`telemetry.rs`) | Obs | **Reuse** | Its repaint callback becomes a Tauri event emit |
| In-session history (`history.rs`) | Obs | **Reuse** | Series and stats are sent to the UI as data |
| Freshness and unit rules (`readings.rs`) | Obs | **Reuse + mirror** | Rust stays the source of truth; the JS formatter is tested against the same cases |
| Page catalogue, `PageId`, Status badges | Obs | **Translate** | Becomes the frontend route registry; the honesty rules are kept |
| egui shell, pages, widgets, charts | Obs | **Replace** | Web components |
| Audit discipline, tests first, gates | Obs | **Reuse** | Applies to the whole unified repo |
| Chat UI: transcript, composer, streaming render, stop, edit, regenerate, stats | LOCAL | **Reuse** | Core of the product |
| Markdown parser → data tree → text-node renderer | LOCAL | **Reuse** | Add syntax highlighting and maths later (library approval needed) |
| Sidebar history, search, rename, delete | LOCAL | **Reuse** (UI) + **Translate** (storage) | Search moves to Rust; an index or SQLite later |
| Settings modal (General, Model, Generation, Skills, Developer, Usage) | LOCAL | **Reuse**, re-homed | Becomes part of unified Settings |
| Dialogs, toasts, icons, CSS tokens, themes | LOCAL | **Reuse** | Seed of the design system (§6) |
| `api.js` fetch/NDJSON transport | LOCAL | **Replace** | Tauri `invoke` plus `Channel` for streams |
| `security.js` (Host/Origin/token, HTTP headers) | LOCAL | **Replace** | No HTTP server; the CSP and validation rules carry over |
| Ollama client, discovery, inference, unload | LOCAL | **Translate** → Rust | ~290 lines; loopback-only; cloud models refused |
| Chat storage (JSON v1, atomic write, per-key locks) | LOCAL | **Translate** → Rust | Keep the v1 file format so the existing 20 chats import losslessly |
| Uploads and PDF/text extraction | LOCAL | **Translate** (storage) + **Reuse** (PDF.js in a webview worker) | |
| Developer file policy and read-only tools | LOCAL | **Translate** → Rust | Security-critical: port its tests first |
| Skills store, session budget, audit log | LOCAL | **Translate** → Rust | |
| Tool loop (bounded lookups) and `permissions/tools.js` | LOCAL | **Translate** → Rust | Becomes the unified permission system |
| HTML preview sandbox | LOCAL | **Translate** | Served from its own custom-protocol origin; re-run the isolation test in WebView2 |
| Usage monitor (`nvidia-smi`, `reg.exe` query) | LOCAL | **Replace** | Use Observatory's sampler. GPU via `nvidia-smi` needs the owner to lift the GPU hold; the env-var read conflicts with the "never read environment variables" principle |
| Start/Stop `.cmd`, `runtime.json` | LOCAL | **Replace** | App lifecycle. Never quit Ollama for all clients (T3 and OpenCode share it) |
| Hardcoded `KNOWN_MODELS` | LOCAL | **Replace** | Use `/api/show` metadata plus user notes |
| Benchmark scripts and raw results (`Manifests/tests`) | LOCAL | **Reuse** as data format | Seed of Laboratory → Inference Lab |
| 152 Node tests | LOCAL | **Reuse** as spec | Pure frontend modules keep `node --test`; server behaviour is ported to Rust tests |
| Processes, ports, service discovery | — | **New** | Roadmap M2/M3 |
| Saved history, timeline, alerts | — | **New** | Needs the storage decision |
| Agents/subagents, workflows, traces | — | **New** | Builds on the ported tool loop and permissions |
| Image/video/audio generation | — | **New** | ComfyUI first (it lives in `S:\AI\ComfyUI`); voice is currently forbidden by LOCAL's SAFETY-RULES |
| Memory, prompt library, context management | partly LOCAL | **New** + reuse of the context meter | |
| Model introspection / activation visualisation | — | **New, research** | Ollama exposes no activations. Needs llama.cpp eval callbacks or a separate inference path; feasibility spike first |

## 6. Visual design direction

The owner wants it to *look good*. This is the design brief the new shell will be built and
reviewed against. It is grounded in LOCAL's accepted styling and common practice for
data-dense dark interfaces.

**Information architecture**
- Fewer, task-centred areas instead of 49 equal pages: **Chat** (home), **Models**,
  **Monitor**, **Agents**, **Create**, **Lab**, **Library**, **Settings**.
- A slim icon rail, a contextual list (chats, models, runs), the main canvas, and an
  optional right-hand inspector.
- A command palette (Ctrl+K) for everything.
- **Planned pages are not shown as navigation.** One "Roadmap" view lists them, so the app
  never looks emptier or busier than it is.

**Tokens, not one-off styles.** All colours, spacing, radii, type sizes and elevations come
from CSS custom properties, extending LOCAL's ~360 token uses.
- **Spacing:** a 4/8 px scale (4, 8, 12, 16, 24, 32, 48).
- **Radii:** 6 px for controls, 10 px for panels.

**Dark first, light supported.**
- Dark surfaces are near-neutral graphite, not pure black, with elevation shown by lighter
  surfaces rather than shadows.
- One calm accent, teal, continued from Observatory.
- Status colours are reserved for meaning: green OK, amber stale or planned, red failing,
  blue experimental. They are slightly brighter in dark mode.
- Colour carries data, not decoration.

**Typography**
- Windows' own *Segoe UI Variable* for text and *Cascadia Mono* for code and numbers. Both
  are offline with no font downloads, rendered with ClearType.
- **Tabular figures** for every live number so values don't jitter.
- Units are set lighter than values.
- A small type scale: 12, 13, 14, 16, 20, 24 and 32 px.

**Density**
- Comfortable by default, with a compact setting for monitoring tables.
- Density comes from typography and alignment, not from borders everywhere.

**Motion:** short (120–200 ms) transitions for panels and streaming text only, respecting
reduced motion.

**Charts:** thin lines, a subtle grid, a current-value label at the right edge, hover
read-outs, and gaps shown as gaps (rules already proven in M1).

**Quality bar for every screen:**
- It has a designed empty state, loading state and error state.
- It is checked at 800×500 minimum and at 1920×1080.
- It is reviewed visually from rendered screenshots before it is called done.

A static mockup of the proposed shell is in `design/mockup-shell.html`. It is plain
HTML/CSS with no dependencies and shows this direction. Under option C it is also directly
reusable as the shell's starting markup.

## 7. Implementation roadmap (if C is approved)

| Phase | Goal | Exit evidence |
|---|---|---|
| **0. Spike** (isolated branch) | Approved one-time fetch of Tauri 2, then `cargo vendor`; minimal window running Observatory's sampler with a live CPU chart | Offline `--locked` build; **measured** idle and active RAM/CPU summed over all WebView2 processes vs the egui build; WebView2 preview-isolation test; CSP and capabilities enforced |
| **1. Shell and design system** | Icon rail, routing, tokens, themes, command palette; Monitor area at parity with today's Hardware/History | Screens reviewed at both sizes; sampler lifecycle tests still pass; owner visual acceptance |
| **2. Chat parity** | Rust Ollama client behind a one-implementation `ChatProvider` trait; Observatory-owned thread records carrying source, model and usage; the normalised turn/event vocabulary over a Tauri Channel (addendum D2, D3); storage in v1 format; LOCAL's chat UI, sidebar, settings and attachments; import of existing chats | LOCAL's behavioural tests ported and passing; side-by-side manual check against LOCAL; owner accepts, then LOCAL is retired |
| **3. Models and inference telemetry** | Discovery, details, loaded/unload, per-model settings; capability records from `/api/show`; `/api/ps` memory per model; per-turn tokens, time to first token and tokens per second in Monitor | Fake-Ollama tests plus a live read-only check |
| **4. Tools, skills, permissions** | Unified permission system able to present external approval requests later; developer file tools; skills | Ported policy tests (paths, symlinks, secret names) |
| **5. OpenCode via ACP** (first harness) | `opencode acp` spawned and supervised by the Rust core (Windows Job Object); prompt, stream, cancel, approvals; threads badged by source; process visible in Monitor | Owner decisions first (ACP crate, OpenCode permission config, network opt-outs); cancel and kill-on-exit tests; Experimental until accepted |
| **6. Monitoring+** | Processes, ports/services, saved history | Storage decision made first |
| **7. Agents, traces, experiments** | Harness session lists, tool-call traces, benchmark runner seeded from `Manifests/tests`; further ACP harnesses | |
| **8. Create** | ComfyUI queue and gallery (read-only, then actions), media playback | Action-level approvals (L3) |
| **9. Introspection** | Research spike: what activations/logits can be obtained locally, and at what cost | Feasibility report before any build |

## 8. Decisions needed from the owner

1. **Architecture:** approve C (recommended), or choose A, or ask for the Phase 0 spike first
   and decide on measured numbers. (Running the spike needs decision 2.)
2. **Dependencies:** allow one online `cargo fetch` of Tauri 2 (MIT/Apache-2.0), vendored
   afterwards so builds stay offline.
3. **Frontend style:** keep LOCAL's no-build plain ES modules plus Web Components
   (recommended: zero npm supply chain, directly reuses accepted code), or adopt a compiled
   framework (e.g. Svelte + Vite + TypeScript: stronger structure for 40+ views, at the cost
   of a build step and npm dependencies).
4. **Backend:** port LOCAL's Node server to Rust (recommended), or keep it as a Node sidecar
   during migration (faster start, two runtimes, keeps the HTTP/token boundary).
5. **Ollama access (L1):** confirm loopback-only HTTP from the Rust core. LOCAL already does
   this today.
6. **GPU telemetry:** LOCAL already reads `nvidia-smi`. Lift the hold for that source?
7. **Safety rules:** carry LOCAL's SAFETY-RULES.md approval process and its documented
   choices (abliterated default model, no voice) into the unified app, or revise them.
8. **Providers and harnesses (addendum §3):** confirm D1–D5. Providers and harnesses are
   separate kinds; Observatory owns the thread record and event model; ACP v1 over stdio is
   the external-harness boundary; no stored third-party credentials.
9. **Location:** build the unified app in this repository (recommended; history and tests
   carry over) and keep `S:\AI\LOCAL` untouched until it is retired. LOCAL is not under git:
   consider taking a zip snapshot of `S:\AI\LOCAL\app` now.

## Sources

- [Tauri issue #5889: WebView2 memory comparable to Electron](https://github.com/tauri-apps/tauri/issues/5889)
- [Tauri 2 capabilities](https://v2.tauri.app/security/capabilities/) and [security overview](https://v2.tauri.app/security)
- [Tauri vs Electron trade-offs](https://dev.to/gethopp/tauri-vs-electron-performance-bundle-size-and-the-real-trade-offs-1el4)
- [Tauri / Iced / egui performance comparison (2023)](https://lukaskalbertodt.github.io/2023/02/03/tauri-iced-egui-performance-comparison.html)
- [egui README](https://raw.githubusercontent.com/emilk/egui/main/README.md) and [issues](https://www.GitHub.com/emilk/egui/issues); [HN discussion of egui limits](https://hn.nuxt.dev/item/44361288)
- [Snyk: Tauri security misconfigurations](https://snyk.io/articles/5-common-security-misconfigurations/)
- [Dark-mode UI design tips](https://www.toptal.com/designers/ui/dark-mode-ui-design-tips), [data-dense dashboards](https://pixel-show.com/blog/designing-data-dense-dashboards), [dashboard design examples 2026](https://adminlte.io/blog/25-best-dashboard-design-examples-for-2026-real-products-principles/)
- [Local LLM UI comparisons](https://dev.to/purpledoubled/i-compared-5-local-ai-uis-open-webui-lm-studio-sillytavern-jan-and-my-own-1453), [roundup 2026](https://mljourney.com/best-local-llm-gui-interfaces-in-2026-a-complete-roundup/)
