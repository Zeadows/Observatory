# How AI consoles and monitors present usage, models, sessions and charts

*2026-12-10 · status: **research note** (no decisions taken). Input to the Phase 1 chart
redesign (in progress), Phase 2–3 Chat/Models and Phase 5–7 Agents/traces. Read alongside
`docs/VISION.md`, `docs/ROADMAP.md` and `../2026-12-09-phase0-and-reference-review.md`.*

## How to read this

- **[D]** = documented fact, with a source in the last section. **[I]** = my inference or
  common product knowledge that was not confirmed from an official page in this session.
  Treat [I] as a lead to check, not a fact.
- Ratings: **Adopt now** (Monitor / Phase 1 chart work), **Adopt later** (named phase),
  **Reject** (with reason).
- Method: official docs, help-centre articles and official blogs only, read through the
  web. Nothing was signed into, downloaded or run. Images could not be viewed, so layouts
  come from doc text; screenshot URLs are listed for the owner to look at.
- Observatory's current chart (`app/ui/js/chart.js`) was read first: fixed 0–100 % scale,
  gridlines at 25/50/75, 1.6 px line with `vector-effect: non-scaling-stroke`, 12 % area
  fill, gaps break the line, no hover read-out yet, `role="img"` with an `aria-label`.

---

## 1. Time-series charts: hover, tooltips, axes, lines, gaps, keyboard (read first)

### 1.1 What the reference products actually do

| Product | Behaviour | Source |
|---|---|---|
| Grafana time series | Tooltip modes **Single** (hovered series only), **All** (every series, hovered one in bold), **Hidden**. With All: sort None/Ascending/Descending and "Hide zeros". **Hover proximity** in pixels decides how close the pointer must be to a point. Tooltip **max height defaults to 600 px**; max width configurable. Tooltip text can be copied. | [D] grafana-ts, grafana-tooltips |
| Grafana dashboard | "Graph tooltip" setting: **Default** (each panel alone), **Shared crosshair** (hovering one panel draws the crosshair on all), **Shared tooltip** (crosshair *and* tooltips on all panels). | [D] grafana-settings |
| Grafana gaps | **Connect null values**: Never / Always / Threshold (connect only gaps shorter than X). **Disconnect values**: Never / Threshold (break the line where consecutive points are further apart than X). | [D] grafana-ts |
| Grafana points | **Show points**: Auto (shown only when data is sparse enough), Always, Never; point size 1–40 px. | [D] grafana-ts |
| Grafana axes | Placement Auto/Left/Right/**Hidden**; **soft min/max** (range expands if data exceeds it, no clipping) vs hard min/max; axis width auto unless fixed. | [D] grafana-ts |
| Grafana legend | List or Table; bottom or right; chosen "Values" (calculations such as last/min/mean/max) shown next to each series; a "Limit" with "Show all". | [D] grafana-ts |
| Grafana zoom | Click-and-drag zooms the time range; double-click zooms out. | [D] grafana search results (time series docs) |
| Datadog timeseries | Line **style** solid/dashed/dotted; **stroke** thin/normal/thick. Legend Automatic/Compact/Expanded (columns value, avg, sum, min, max)/None. Y axis "always include zero" **by default**. Markers (threshold line or range, coloured by status, optional label bottom-left). Event overlays. The last incomplete interval is **shaded and labelled "partial data"**. | [D] datadog-ts |
| Task Manager (Windows) | Fixed **60-second** window on a fixed 0–100 scale; the current value is printed **beneath** the graph as text ("Utilization"), not on the line. Graph only covers time since Task Manager opened. Sidebar shows small thumbnail graphs per device. | [D] third-party guides, Microsoft Ask-Perf blog |
| Task Manager labels | Corner labels: top-left the measure ("% Utilization"), top-right the maximum ("100%"), bottom-left the window ("60 seconds"), bottom-right "0". No crosshair or value-on-hover on the main graph. | [I] from use of Windows 10/11; not found in an official doc. Owner can confirm by opening Task Manager. |
| Activity Monitor (macOS) | Default update every **5 s**; "Very often" = 1 s; Apple warns faster updates cost performance. Dock icon can show a condensed CPU history using the same interval. CPU history window: one small graph per core, no axes. | [D] apple-am, osxdaily, eclecticlight |
| Claude Console Usage page | Bar chart of input and output tokens; **click a bar to drill to hour and minute granularity**; filters for model, month/day, API key, workspace; totals for the filtered selection; CSV export; separate rate-limit charts showing the **hourly maximum** input tokens per minute alongside the limit line and cache rate. | [D] claude-usage-help |
| OpenAI usage dashboard | Metric selector lets series be shown together (input + output tokens); intervals **1d / 1h / 1m / Auto**, with 1 m only after zooming or shortening the range; group by project/user/model; data in **UTC**; "**Unavailable values do not mean zero usage.**" | [D] openai-usage |
| Vercel Observability | Date picker or range selector, then **click-and-drag to select a period and press Zoom In**; list below the chart re-sorts by error rate or duration; each row drills to function and logs. | [D] vercel-o11y |
| Cloudflare analytics | Per-panel time-range dropdown top-right; drag to zoom; overview panels have an expandable "Details" link that reveals the numbers as a table. | [D] cloudflare-analytics |
| Observable Plot / uPlot (open-source libraries) | Plot: a "pointerX" interaction snaps to the nearest point along x; tooltip ("tip") repositions to stay inside the frame. uPlot: `null` = explicit gap vs `undefined` = missing sample; `spanGaps` connects nulls; live legend values update on hover; line width in CSS px (examples use 1). | [I] Plot pages rate-limited in this session; [D] uplot-docs for uPlot |

### 1.2 Accessibility rules that apply directly

| Rule | What it means for a chart | Source |
|---|---|---|
| WCAG 2.2 SC 1.4.13 "Content on hover or focus" | A custom tooltip must be **dismissible** without moving the pointer (Escape), **hoverable** (pointer can move onto it without it vanishing) and **persistent** (stays until hover/focus leaves or it is dismissed). | [D] wcag-1413 |
| W3C WAI complex images | Charts need a short text alternative *plus* a long description (scales, values, trends). `aria-describedby` only conveys flat text, so a data table must live in a structural `figure`/`figcaption` or a linked section. | [D] wai-complex |
| Highcharts accessibility module | Exposes title and axis titles to screen readers, supports a linked description, keyboard navigation and "view as data table"; advises **visible** description text over hidden text. | [D] highcharts-a11y |
| ApexCharts / Visa / MUI / Kendo | Common keyboard pattern: chart container is a single tab stop; **Left/Right arrows move between points, Home/End jump to first/last**, optional wrap-around; Enter drills in; the focused point is announced. | [D] search summaries of apexcharts, visa, mui; details not fully fetched |
| TradingView Lightweight Charts tutorial | Container gets `tabindex="0"`; Left/Right scroll the time scale, Up/Down zoom. | [D] tv-keyboard |
| Carbon (IBM) | A tooltip should "repeat the corresponding values of the data point on **both axes**"; avoid clutter; label lines directly instead of long legends. | [D] carbon-anatomy |

### 1.3 Recommendations for the chart redesign happening now

Each is **Adopt now** unless marked otherwise.

1. **Hover read-out snaps to the nearest sample in time, not to pixel distance from the
   line.** Draw a 1 px vertical rule the full chart height plus a dot (about 3.5 px radius
   with a 2 px ring in the card background colour) on the series at that sample. For a
   single-series 0–100 % chart this is Grafana "Single" mode / Plot `pointerX`. Do not
   require the pointer to be near the line vertically (Grafana's hover proximity solves a
   multi-series problem Observatory does not have yet).
2. **Put the hovered value in the card header, not (only) in a floating box.** While
   hovering, the card's big number and its sub-label switch to the hovered sample
   ("41 % · 14:32:05 · 2 min 10 s ago"); on leave they return to live. This is the uPlot
   "live legend" pattern and keeps Task Manager's "value printed outside the graph"
   habit. It never covers the line, needs no edge-flipping, and sidesteps most of
   WCAG 1.4.13. If a floating tooltip is also wanted, keep it small, offset ~12 px from
   the rule, flip to the left of the rule when within ~40 % of the right edge (the newest
   data sits on the right, where the pointer usually is), clamp inside the card, and close
   on Escape.
3. **Tooltip/read-out fields (per Carbon: both axes):** the value with unit and fixed
   precision (CPU/GPU `41 %`; RAM/VRAM `12.4 GiB of 31.9 GiB · 39 %`), the time as both
   wall-clock (`14:32:05`, local, 24 h per OS locale) and age (`2 min 10 s ago`). For
   a gap, show the time and **"No sample"** with a dash, never 0 (OpenAI's "unavailable
   values do not mean zero" and Observatory principle 3).
4. **Minimal axis labels in the four corners, Task-Manager style** [I]: keep the existing
   `.chart-axis` row but make it read "−5 min" (left) and "now" (right); add "100 %" at
   top-right and "0" at bottom-right in muted small text, and drop the y-axis otherwise.
   Gridlines stay at 25/50/75 (fixed scale; Datadog and Task Manager both keep zero in
   view). For the GiB charts, label the top with the capacity ("31.9 GiB"), not 100 %.
5. **Gaps: keep breaking the line (current rule) and make the rule visible.** Grafana's
   "disconnect values above threshold" is exactly what `segments(points, maxGapSecs)`
   does. Add two cues borrowed from Datadog: (a) a faint hatched or lighter band over a
   gap wider than ~3 samples, so "no data" is visibly different from "value was low"; (b)
   when the newest sample is stale, end the line where data ends and mark the right edge
   "stale" rather than extending it. Show isolated single samples as dots (already done
   via round caps; matches Grafana Show points = Auto).
6. **Line weight and contrast:** 1.5–2 px non-scaling stroke (current 1.6 is right; keep
   `vector-effect: non-scaling-stroke` because the SVG uses `preserveAspectRatio="none"`).
   Fill under the line at 10–15 % opacity is fine for one series; drop the fill when a
   chart ever shows two or more series (Datadog/Grafana default to lines). The hover rule
   should be lower contrast than the series line (muted token, ~40–50 % opacity) and the
   dot higher contrast. Line colour must reach at least 3:1 against the card background
   (WCAG non-text contrast) in both themes. [I] for exact numbers; the dataviz principle
   is documented by Carbon/Highcharts only in general terms.
7. **Keyboard:** make each chart one tab stop (`tabindex="0"`, visible focus ring). On
   focus, show the read-out at the newest sample; **Left/Right** step one sample,
   **Shift+Left/Right** step 10 samples (~5 s at 2 Hz) [I], **Home/End** jump to oldest /
   newest, **Escape** returns to live and clears the rule. Announce the read-out text via a
   polite `aria-live` region attached to the header (rate-limited so live updates do not
   chatter: announce only on key presses, never on the 1 s refresh).
8. **Text alternative:** keep `role="img"` but make the label a sentence that updates at
   most every few seconds, e.g. "CPU, last 5 minutes: now 12 %, average 9 %, peak 41 %
   at 14:31". This is the WAI "short description + summary" pattern using the min/mean/max
   Observatory already computes. Offer a "View as table" toggle later (Adopt later,
   Monitor history / M5), as Highcharts and Cloudflare do.
9. **Shared crosshair across the four Monitor charts** (Grafana "Shared crosshair"):
   hovering CPU at 14:32:05 draws the rule at the same time on RAM, GPU and VRAM, each
   showing its own value in its own header. All four share the same time axis, so this is
   cheap and answers "what else was happening then?". **Adopt now** if the redesign has
   room; otherwise first thing after.
10. **Performance guard:** the hover rule, dot and header text must be pre-built nodes
    whose attributes are updated on `pointermove` inside one `requestAnimationFrame`;
    no DOM rebuilds (the Phase 0 lesson). Pause hover work when the window is hidden.
11. **Zoom and pinning — Adopt later (History/M5):** drag-to-zoom (Grafana, Vercel,
    Cloudflare) and click-to-drill (Claude Console bars) only make sense once there is
    saved history longer than the 1/5/15-min windows. Grafana's newer tooltips may be
    pinned by click [I: not confirmed in current docs]; a pin is only worth adding
    together with zoom.
12. **Reject for Monitor:** log scale, auto-ranging y axis for percentages (it makes 2 %
    noise look like a spike; Datadog's include-zero default agrees), legends for a single
    series (label directly in the header instead; Carbon), animated transitions of the line.

---

## 2. Anthropic

### 2.1 Claude Code (local CLI): the closest match to Observatory's problem

| Feature | What it shows | Observatory mapping | Rating |
|---|---|---|---|
| `/usage` Session block [D] | `Estimated cost`, `Total duration (API)`, `Total duration (wall)`, `Total code changes` (lines added/removed), `Usage by model` with input, output, cache read, cache write per model. Resets on `/clear`. Example text is quoted in costs doc. | Chat thread footer / Models per-turn: show **API time vs wall time** separately (for Ollama: load + prompt eval + decode vs wall). | Adopt later (Phase 2–3) |
| "Estimated" wording [D] | Cost is computed locally at list price and labelled *Estimated*; a note appears when org rates are configured. | Honesty principle: label derived numbers as derived, name the source. Observatory has no cost, but the same applies to "tok/s (decode only)". | Adopt now as a writing rule |
| Prompt-cache line [D] | `14 requests · 91% of input tokens from cache · 2 misses (last 6m 10s ago…) · warm (1h TTL, last activity 40s ago)`. One dense, plain-English line with counts, ratio, recency and state. | Ollama's analogue: "model loaded · keep-alive ends in 4 min" and prompt tokens evaluated vs reused (`prompt_eval_count` is uncached tokens only [D]). | Adopt later (Phase 3) |
| Last-known data [D] | When the usage request fails, `/usage` shows the last bars loaded within 60 minutes with a "Showing last-known usage" note and how old they are; `r` retries. | Exactly Observatory's stale rule. Use the same phrasing for Ollama-down: last-known model list with age + Retry. | Adopt now (Monitor/GPU) and Phase 3 |
| Spinner token count [D] | `Deciphering… (10m 27s · ↓ 5.5k tokens)`: elapsed time and live approximate output count during a turn; hidden until output starts; documented as differing from session totals. | Chat streaming indicator: elapsed + tokens so far + live tok/s; show nothing until first token, then TTFT. | Adopt later (Phase 2) |
| Status line JSON [D] | `model.display_name`, `context_window.used_percentage` / `context_window_size` / `current_usage`, `cost.total_duration_ms`, `cost.total_api_duration_ms`, lines added/removed, `rate_limits.five_hour.used_percentage` + `resets_at`, `session_id`, `session_name`, `transcript_path`, `effort.level`, `prompt_cache.warm`. Debounced at **300 ms**; an in-flight script is cancelled if a new update arrives; percentages may be `null` early. | A compact chat status strip: model · context used % of `num_ctx` · last TTFT · last tok/s · loaded/unloaded. Debounce idea and "may be null early" are directly reusable. | Adopt later (Phase 2–3) |
| Context-window accounting [D] | `used_percentage` is input tokens as a percentage of the auto-compact window (changed in a later version; documented). | Show context use against the `num_ctx` Observatory actually sets, and say which denominator is used. | Adopt later (Phase 2) |
| Plan breakdown [D] | Attribution of recent usage to skills, subagents, plugins, MCP servers as percentages; recommendation rows starting with a share ("25%  Trim …CLAUDE.md · 49k tokens per request"); `d`/`w` toggle 24 h vs 7 days; "approximate, computed from local session history on this machine". | Agents/traces: attribute tokens and time to tool/agent; label local-only scope explicitly. | Adopt later (Phase 7) |
| `/insights` [D] | Local HTML report from up to 200 recent sessions; header shows analysed count with total, e.g. `200 sessions (412 total)`. | "N of M analysed" pattern for any sampled view (e.g. p50/p95 reservoir). | Adopt later (Phase 3) |
| OpenTelemetry metrics [D] | `claude_code.session.count`, `token.usage` (type input/output/cacheRead/cacheCreation), `cost.usage`, `lines_of_code.count`, `active_time.total` (user vs cli), `code_edit_tool.decision`. Events: `api_request` with `duration_ms`, **`ttft_ms`**, token counts; `tool_result` with `tool_name`, `success`, `duration_ms`, sizes; `api_error` with `attempt`. Prompt text, tool inputs and responses **off by default**. | A good checklist for Observatory's normalised turn events (Phase 2a already has TTFT). The privacy defaults match principle 5. Observatory should **not** export OTel anywhere by default. | Field list: Adopt later (Phase 2–3). Export: Reject by default (no external telemetry); maybe later as an opt-in to a *local* collector. |
| Hooks [D] | 34 events incl. `SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `PostToolUseFailure`, `SubagentStart/Stop`, `Stop`, `StopFailure`, `PreCompact`, `SessionEnd`; every hook receives `session_id`, `prompt_id`, `transcript_path`, `cwd`, `permission_mode`, `hook_event_name`, plus `agent_id`/`agent_type` inside subagents. | Event vocabulary for the Agents timeline (M6 / Phase 7): session → prompt → tool call → subagent → stop. `transcript_path` confirms transcripts are local files (L2, opt-in). | Adopt later (Phase 5–7) |
| Team analytics dashboard [D] | Summary cards (PRs with Claude Code, LOC, suggestion accept rate, lines accepted), trend charts (PRs per user, PRs vs All PRs with a Lines toggle), top-10 leaderboard, CSV export; metrics "deliberately conservative". | Mostly team/cloud. The **"conservative, say so"** framing is worth copying. | Reject the dashboard (single user, cloud); adopt the framing |

### 2.2 Claude Console (developer platform)

- **Usage page** [D]: input/output token bar chart; click bars for hour and minute
  granularity; filters for model, month/day, API key, workspace; totals for current filter;
  CSV download; a "requests blocked by rate limits" view; a per-model rate-limit section
  plotting the **hourly maximum** tokens-per-minute against the limit line, with cache rate.
  → *Phase 3, Adopt later:* "hourly maximum vs limit" is a good way to plot bursty load on a
  long window (plot the peak, not the mean, when the question is "did I hit the ceiling?").
  For Observatory the ceiling is VRAM or `num_ctx`, not a rate limit.
- **Cost page** [D]: daily cost chart, monthly breakdown, filters by workspace/model/month,
  totals including tools, CSV. → *Reject* (no cost tracking, already rejected in the
  reference review).
- **Workbench / playground**: playground usage has no API key, so it shows as null in the
  key grouping [D]. Side-by-side prompt comparison and "get code" are well-known [I].
  → *Adopt later (Phase 7 Lab):* a compare-two-models run with identical prompt and
  settings, results side by side with TTFT and tok/s.
- **Logs**: no official doc for a Console logs page was found in this session; not assessed.

---

## 3. OpenAI and Google

| Feature | Detail | Mapping | Rating |
|---|---|---|---|
| OpenAI usage dashboard [D] | Analytics > Usage with a Metrics selector, separate Tokens and Requests charts, group by project/user/model, filters (API keys, models, users, processing tier, batch), intervals 1d/1h/1m/Auto, UTC, CSV export in 31-day files, "Unavailable values do not mean zero usage". | Copy the *rule*, not the dashboard: unknown ≠ zero; filter vs group-by are different controls. | Adopt now (rule), later (Phase 3 Models history) |
| OpenAI Agents SDK traces [D] | Trace = one end-to-end workflow run (`workflow_name`, `trace_id`, optional `group_id` linking traces of one conversation, `metadata`). Span = timed operation with `started_at`, `ended_at`, `parent_id`, `span_data`. Default span kinds: agent, generation, function (tool), guardrail, handoff, transcription/speech, custom, plus task and turn spans. Sensitive data **included by default** (`trace_include_sensitive_data=True`); tracing on by default. | The cleanest small vocabulary for Phase 7 traces: **thread (group) → run (trace) → span (generation / tool / agent / handoff)**. Maps onto ACP sessions and Observatory turns. | Adopt later (Phase 5–7). Reject the defaults: Observatory must default to content *off* and nothing leaves the machine. |
| OpenAI Logs [I/forum] | Stored Responses/Completions browsable in the dashboard when `store` is on; users report missing entries and no export. | Lesson: a log view that silently omits items erodes trust. Show "N items hidden because …". | Adopt later |
| Google AI Studio [D] | Separate Usage dashboard (requests, errors, tokens, generation stats), Rate-limit dashboard (progress to RPM/TPM/RPD per project, filterable graphs by model), Billing daily cost graph (7 days to month), monthly spend cap with a ~10-minute enforcement lag disclosed. | "Progress toward a limit" bars per model are a good fit for VRAM and context. Disclosing data lag is a good honesty habit. | Adopt later (Phase 3) |

---

## 4. LLM observability products

| Product | Licence / hosting | Notable presentation | Mapping | Rating |
|---|---|---|---|---|
| **Langfuse** [D] | Open core (MIT core per public repo [I]); self-hostable | Model: **Session** (1:n) **Trace** (1:n) **Observation**, observations nested. Ten observation types with their own icon: event, span, generation, agent, tool, chain, retriever, evaluator, embedding, guardrail; filter sidebar by type ("Only TOOL"). Trace tree + Graph view. Session replay: whole conversation, click a user turn in a sidebar to jump, search inside the session, open a trace in a side panel, bookmark, add scores. Curated dashboards Latency / Cost / Usage; P95/P99 latency widgets. | Closest match to Observatory's thread → turn → event model. Session replay with jump-to-turn is the right shape for the Chat history and Agents views. | Adopt later (Phase 5–7) |
| **LangSmith** [D] | Closed SaaS | Threads / Traces / Runs tabs over one table; side panel with **Trajectory** (`T`: one block per turn with response, tool calls, results, tokens, cost, model), **Turns** (one card per turn), **Details** (`D`: one run's inputs, outputs, timing, tokens, errors, metadata). Thinking blocks collapsed by default; repeated/parallel tool calls grouped into one expandable row. Ctrl+F within a run, Enter/Shift+Enter for next/previous, Esc closes. Waterfall view for latency, showing parallel vs sequential. Aggregates roll up per parent run. | Strong model for the Phase 5–7 run inspector: three lenses (conversation, turn, raw), collapsed reasoning, grouped tool calls, rolled-up totals per parent. Keyboard letters are a nice touch. | Adopt later (Phase 5–7); no code (closed) |
| **Arize Phoenix** [D] | **Elastic License 2.0** (source-available, not OSI open source); runs locally via pip | Span tree with input/output of the selected span; projects; sessions group traces into conversations; OpenInference span kinds [I]. | Pattern only. ELv2 forbids offering it as a managed service; fine to study, **do not copy code** without owner review. | Adopt later (patterns only) |
| **Helicone** [D] | Apache-2.0 [I]; proxy-based | Session **paths** (`/conversation/followup/clarify`) define hierarchy; a duration-distribution chart colours requests by path. | Path naming is a lightweight way to label agent steps without a full tree. Proxy architecture is irrelevant. | Adopt later (idea only); Reject proxy model |
| **Datadog LLM Observability** [D] | Closed SaaS | Trace search by attribute (`@trace.total_tokens:>=20`), flame graph per trace, OOTB dashboard of token consumption (prompt/cached/completion), latency breakdowns, error rates. | Flame graph is heavy for Observatory's scale; a simple waterfall is enough. Attribute search is a later Library feature. | Adopt later (waterfall); Reject flame graph for now |

---

## 5. Local-model desktop apps (Phase 2–3 Models)

| Product | Presentation | Mapping | Rating |
|---|---|---|---|
| **LM Studio** model loader [D] | Before loading, a memory estimate updates live as the **context length** and **GPU offload** sliders move (also accounts for flash attention and vision); warns before load if memory may run out; user can override the guardrail. CLI `lms load --estimate-only` prints "Estimated GPU Memory" / "Estimated Total Memory" and a verdict. If weights exceed dedicated VRAM it reduces offload and keeps the rest in RAM. | Phase 3 Models: show "will it fit?" against *live* VRAM from the Monitor collector before any L3 load action. The estimate + override is a good L3 approval shape. | Adopt later (Phase 3 read-only estimate; action at L3) |
| **LM Studio** per-message stats [D-ish] | Under each assistant message: tok/s, time to first token, token count, stop reason (e.g. "EOS token found", "max predicted tokens reached"). SDK/REST expose the same. Exact UI labels not documented. | Per-turn footer in Chat: `TTFT 0.42 s · 38.1 tok/s · 512 tokens · stopped: end of text`. Phase 2a already has the data. | Adopt later (Phase 2) |
| **LM Studio** search [D] | Ctrl+F finds in the current chat incl. code and reasoning blocks; Ctrl+Shift+F searches all chats (message contents only, reasoning and tool blocks excluded). | Chat search spec for Phase 2b+ (in-memory index fits "JSON file per thread"). | Adopt later (Phase 2) |
| **Ollama API** [D] | `total_duration`, `load_duration`, `prompt_eval_count`, `prompt_eval_duration` (uncached prompt tokens only), `eval_count`, `eval_duration`; all durations in **nanoseconds**. tok/s = `eval_count / (eval_duration / 1e9)`. | Show a stacked "where the time went" bar per turn: load · prompt eval · decode · other (wall − total). Label prompt eval as "new prompt tokens", because cached ones are excluded. | Adopt later (Phase 2–3) |
| **`ollama ps`** [I] | Columns NAME, ID, SIZE, PROCESSOR (e.g. "100% GPU" or "48%/52% CPU/GPU"), CONTEXT, UNTIL ("4 minutes from now"). Not confirmed from the docs page fetched. | The Models "Loaded" table should mirror this exactly (people know it): size in memory, CPU/GPU split, context, unload countdown. | Adopt later (Phase 3) |

---

## 6. Cross-cutting patterns worth keeping

1. **Hierarchy vocabulary** (Langfuse, OpenAI, LangSmith agree): *Session/thread → run/trace
   → step/span*, steps typed (generation, tool, agent, handoff, guardrail) with an icon per
   type. Observatory: **thread → turn → event**, event kinds from the normalised Phase 2a
   model plus ACP tool calls. Phase 5–7.
2. **Three lenses on one run** (LangSmith): conversation view, per-turn cards, raw details.
   Phase 5–7.
3. **Roll-ups**: every parent shows the sum of its children's tokens and time; the
   waterfall shows parallel vs serial. Phase 7.
4. **Two clocks**: model/API time vs wall time (Claude Code `/usage`, status line). For
   Ollama: load, prompt eval, decode, wall. Phase 2–3.
5. **Unknown is not zero**, said explicitly (OpenAI) and "last-known, N min old, Retry"
   (Claude Code). Already Observatory principle 3: reuse the exact patterns. Now.
6. **Estimates are labelled estimates and scoped** ("computed from local session history on
   this machine", "deliberately conservative"). Now, as a writing rule.
7. **Peak-vs-limit charts** for bursty load (Claude Console hourly max TPM vs limit; AI
   Studio progress-to-limit). Observatory: peak VRAM vs capacity, context used vs `num_ctx`.
   Phase 3.
8. **Drill by clicking time** (Claude Console bars → hour → minute; Vercel drag-zoom → list
   below). Needs saved history. M5 / Phase 6.
9. **Content off by default** (Claude Code OTel). Observatory goes further: content and
   metadata never leave the machine. Already principle 5.
10. **Keyboard letters for lenses** (LangSmith `T`/`D`) and Ctrl+F scoped to the focused
    pane. Phase 5–7.

## 7. Conflicts with Observatory's principles

| Pattern | Conflict | Handling |
|---|---|---|
| OTel export, cloud dashboards, leaderboards, team analytics | External telemetry; multi-user | Reject. If ever wanted, opt-in export to a local collector only (the parent `Observatory` folder already runs Prometheus). |
| OpenAI tracing defaults (on, sensitive data included, sent to OpenAI) | Privacy and no-cloud | Reject the defaults; keep the data model. |
| USD cost tracking | Already rejected in the reference review | Reject. Show tokens and time instead. |
| Proxy-based capture (Helicone) | Adds a network hop and process | Reject; Observatory owns the client. |
| Phoenix code | ELv2, not open source | Patterns only; flag to owner before any reuse. |
| LangSmith / Datadog / Console | Closed; behaviours studied only | No code used; none fetched. |
| Grafana | AGPL-3.0 (core) [I] | Behaviours only; no code. |

## 8. Top 10 recommendations, in priority order

1. **Chart hover read-out (now):** snap to nearest sample in time; 1 px muted rule + dot;
   the card header shows the hovered value, clock time and age, reverting on leave.
2. **Gap honesty in charts (now):** gaps say "No sample" with a dash; faint band over long
   gaps; stale right edge marked, never extended.
3. **Chart keyboard + text alternative (now):** one tab stop per chart, Left/Right/Home/End/
   Escape, polite live region on key presses only, summary sentence label (now/avg/peak).
4. **Shared crosshair across Monitor charts (now or immediately after):** same time, all
   four cards.
5. **Corner axis labels (now):** "−5 min"/"now" under, "100 %"/capacity top-right, "0"
   bottom-right; no y-axis otherwise; fixed 0–100 scale stays.
6. **Per-turn stats footer in Chat (Phase 2):** TTFT · tok/s (decode) · tokens · stop reason,
   with a "where the time went" breakdown from Ollama's nanosecond fields on expand.
7. **Live streaming indicator (Phase 2):** elapsed + tokens so far, nothing until the first
   token, then TTFT; status strip with model · context used % of `num_ctx`.
8. **Models "Loaded" table mirroring `ollama ps` (Phase 3)** plus a read-only LM-Studio-style
   "fits in VRAM?" estimate against live VRAM.
9. **Last-known-data pattern everywhere (now/Phase 3):** "Showing last-known … N min old ·
   Retry" when Ollama or nvidia-smi is unavailable.
10. **Trace vocabulary and inspector shape for Agents (Phase 5–7):** thread → turn → typed
    events with icons; three lenses (conversation / turns / details); grouped parallel tool
    calls; collapsed reasoning; roll-up totals; simple waterfall, not a flame graph.

## 9. Not verified / open questions

- Exact Task Manager corner labels and the absence of hover read-out: from use, not docs.
- `ollama ps` column names: from use, not the docs page fetched.
- Grafana click-to-pin tooltips: not found in current docs.
- Observable Plot pointer `maxRadius` default and tip anchoring: pages rate-limited.
- Claude Console Logs page and Workbench details: no official page found.
- Datadog shared crosshair: not documented on the pages read.
- Langfuse MIT, Helicone Apache-2.0, Grafana AGPL: from general knowledge; confirm before
  quoting in Stage 6 notices (no code is used, so this is informational only).

## 10. Sources

Charts and monitors
- grafana-ts: https://grafana.com/docs/grafana/latest/panels-visualizations/visualizations/time-series/
- grafana-tooltips: https://grafana.com/docs/grafana/latest/visualizations/panels-visualizations/configure-tooltips/
- grafana-settings: https://grafana.com/docs/grafana/latest/dashboards/build-dashboards/modify-dashboard-settings/
- datadog-ts: https://docs.datadoghq.com/dashboards/widgets/timeseries/
- Task Manager guides: https://www.techrepublic.com/article/how-to-use-task-manager-to-monitor-windows-10s-performance/ ; https://techcommunity.microsoft.com/blog/askperf/finally-a-windows-task-manager-performance-tab-blog/375332 ; https://learn.microsoft.com/en-us/troubleshoot/windows-server/support-tools/support-tools-task-manager
- apple-am: https://support.apple.com/guide/activity-monitor/actmntr2224 ; osxdaily: https://osxdaily.com/2014/02/24/change-update-frequency-activity-monitor-mac-os-x/ ; eclecticlight: https://eclecticlight.co/2024/12/11/tune-for-performance-activity-monitors-cpu-view/
- vercel-o11y: https://vercel.com/docs/observability (screenshot: https://7nyt0uhk7sse4zvn.public.blob.vercel-storage.com/docs-assets/static/docs/concepts/observability/error-rate-light.png)
- cloudflare-analytics: https://developers.cloudflare.com/analytics/account-and-zone-analytics/zone-analytics/
- uplot-docs: https://github.com/leeoniya/uPlot/blob/master/docs/README.md
- Observable Plot (not read, rate-limited): https://observablehq.com/plot/interactions/pointer ; https://observablehq.com/plot/marks/tip

Accessibility
- wcag-1413: https://www.w3.org/WAI/WCAG22/Understanding/content-on-hover-or-focus.html
- wai-complex: https://www.w3.org/WAI/tutorials/images/complex/
- highcharts-a11y: https://www.highcharts.com/docs/accessibility/accessibility-module
- carbon-anatomy: https://carbondesignsystem.com/data-visualization/chart-anatomy/
- tv-keyboard: https://tradingview.github.io/lightweight-charts/tutorials/a11y/keyboard
- apexcharts: https://apexcharts.com/docs/accessibility/ ; visa: https://design.visa.com/data-visualization/charts/line-chart/accessibility/ ; mui: https://mui.com/x/react-charts/accessibility/

Anthropic
- Claude Code costs and `/usage`: https://code.claude.com/docs/en/costs
- Status line: https://code.claude.com/docs/en/statusline (screenshot: https://mintcdn.com/claude-code/HDAmBwgbrZVk0pOt/images/statusline-multiline.png)
- Monitoring / OpenTelemetry: https://code.claude.com/docs/en/monitoring-usage
- Hooks: https://code.claude.com/docs/en/hooks
- Analytics: https://code.claude.com/docs/en/analytics
- claude-usage-help (Console Usage/Cost): https://support.claude.com/en/articles/9534590-cost-and-usage-reporting-in-the-claude-console
- Workspaces: https://platform.claude.com/docs/en/build-with-claude/workspaces

OpenAI and Google
- openai-usage: https://help.openai.com/en/articles/10478918-api-usage-dashboard
- Agents SDK tracing: https://openai.github.io/openai-agents-python/tracing/ (also https://developers.openai.com/api/docs/guides/agents-sdk/tracing)
- OpenAI logs (community, not official): https://community.openai.com/t/does-store-false-prevent-request-response-bodies-from-appearing-in-platform-logs-for-organization-admins/1387766
- Google AI Studio dashboards: https://blog.google/innovation-and-ai/technology/developers-tools/more-control-over-gemini-api-costs/ ; https://ai.google.dev/gemini-api/docs/rate-limits

Observability products
- Langfuse data model: https://langfuse.com/docs/observability/data-model ; observation types: https://langfuse.com/docs/observability/features/observation-types ; sessions: https://langfuse.com/docs/observability/features/sessions ; dashboards: https://langfuse.com/docs/metrics/features/custom-dashboards
- LangSmith traces: https://docs.langchain.com/langsmith/view-traces ; cost tracking: https://docs.langchain.com/langsmith/cost-tracking ; waterfall: https://changelog.langchain.com/announcements/ann_t0pJcFOimB0OD
- Phoenix: https://github.com/Arize-ai/phoenix ; https://arize.com/docs/phoenix/tracing/llm-traces
- Helicone sessions: https://docs.helicone.ai/features/sessions
- Datadog LLM Observability: https://docs.datadoghq.com/llm_observability/monitoring/

Local model apps
- LM Studio 0.3.27 (memory estimate, search): https://www.lmstudio.ai/blog/lmstudio-v0.3.27
- LM Studio 0.3.14 (offload fallback): https://lmstudio.ai/blog/lmstudio-v0.3.14
- LM Studio `lms load`: https://lmstudio.ai/docs/cli/load
- LM Studio prediction stats: https://lmstudio.ai/docs/typescript/llm-prediction/chat-completion ; https://lmstudio.ai/docs/developer/rest/chat
- Ollama usage fields: https://docs.ollama.com/api/usage ; CLI: https://docs.ollama.com/cli
