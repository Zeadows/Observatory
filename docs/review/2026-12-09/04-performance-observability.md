# Review 04: performance, reliability and observability

Discovery reviewer 4 of 6. Branch `phase0-tauri-spike` at `e840e44`. Date 2026-12-09.
This was measurement and code reading only. No repo files changed apart from this report.

## Method

**Machine.** AMD Ryzen 7 5800X3D (8 cores, 16 threads), 31.9 GiB RAM, RTX 3080 10 GiB, NVMe SSDs
(Samsung 970 EVO Plus, Crucial T500), Windows 11 Pro 10.0.26300. The scratch data was on C:.
Windows Defender was on, as in normal use. No other heavy load was running.

**Storage benchmarks.** I wrote a separate cargo project in the scratch dir
(`…/scratchpad/perf-review/bench`). It depends on `crates/observatory-chats` by path, uses the
workspace `Cargo.lock` (no crates outside the repo lockfile) and has its own target dir. It was
built with `--release --offline`. It uses the real `ChatStore` API (`list`, `search`, `get`,
`append_message`, `import_from`, `import_dry_run`). Peak memory comes from
`K32GetProcessMemoryInfo` on its own process. Each operation ran in a fresh process, so every
peak belongs to one operation.

**Synthetic data.** The generator writes chats in the shape the app saves. Each assistant reply
carries Ollama-style `stats` and a "What was sent" `request` record. Each record lists every
earlier message, as `request_record::describe_messages` does, and holds a 2,000-character
system prompt and one `load_skill` tool definition. Content lengths: user messages 60–400
characters, replies 300–2,500 characters of Markdown, and half the replies have 100–800
characters of reasoning. Message counts per chat follow a geometric-like curve with a mean of
about 15 and a cap of 300. The sets:

| Set | Chats | Messages | On disk |
|---|---:|---:|---:|
| n100 | 100 | 1,886 | 11 MiB |
| n1000 | 1,000 | 14,338 | 64 MiB |
| n5000 | 5,000 | 71,056 | 307 MiB |
| n20000 | 20,000 | 283,598 | 1,222 MiB |

There were also single long chats of 2–2,000 messages. All synthetic data has been deleted.
The files had just been written, so timings are **warm-cache**. A cold start after a reboot
will be slower.

**App level.** I built the app with `cargo build --release --locked --offline -p observatory-app`
(already up to date). I ran the **chat self-test** three times with
`OBSERVATORY_SELFTEST_CHAT=1 OBSERVATORY_SELFTEST_IDLE_SECS=30`. That mode uses a temporary
data dir, its own WebView profile and the in-process fake Ollama. I did **not** run the plain
self-test. It opens the owner's real app data dir, and at start-up `ChatState::open` deletes
unsent uploads older than a day and may create the skills folder there (see F9). That breaks
the rule "don't touch real app data". So the Monitor-visible idle figure below is the
HANDOFF's earlier number, not mine.

**UI rendering.** I bundled the real `app/ui` with the repo's `app/preview/bundle.py` and a
scratch copy of `mock.js` that adds N synthetic chats or one chat of M messages. I rendered it
in **headless** Edge (no window, throwaway profile, driven over the DevTools protocol from
Node). A probe in the page timed list re-renders (the `observatory:chats-changed` path, which
runs the same `refreshList → renderList` as a turn) and opening a chat (click until every
`.msg` exists, then one frame). Separately, Node timed `parseMarkdown` on its own to cost the
streaming redraw.

**Code reading.** Polling loops, visibility handling, IPC threading, caps and buffers, page
lifecycle and process spawning, across `app/src-tauri/src`, `crates/*` and `app/ui/js`.

## Measurements

### Chat store (Rust, `observatory-chats`, warm cache, release build)

| Operation | n100 | n1000 | n5000 | n20000 |
|---|---:|---:|---:|---:|
| `list()` (median of 3) | 71 ms | 490 ms | 2.63 s | 14.0 s |
| `list()` peak working set | 52 MiB | 256 MiB | 1,184 MiB | **4,676 MiB** |
| `search("memory")` (matches almost every chat) | 70 ms | 456 ms | 2.4 s | 12.9 s |
| `search("zqxjvneedle")` (one hit) | 68 ms | 456 ms | 2.5 s | 13.1 s |
| `search` peak working set | 52 MiB | 256 MiB | 1,183 MiB | 4,672 MiB |
| Floor: read every file, no parsing | 12 ms | 166 ms | 711 ms | 2.6 s |
| Floor: read + `serde_json::Value` parse, one file at a time | 79 ms | 416 ms | 1.7 s | 7.5 s (26 MiB peak) |
| Floor: open + read the first 1 KiB of each file | 7 ms | 68 ms | 502 ms | 2.3 s |
| `import_dry_run` | 83 ms | 525 ms | 2.2 s | 8.9 s |
| `import_from` (into an empty store) | 201 ms | 1.7 s | 9.3 s | 37.5 s |
| `import_from` again (everything already there) | 82 ms | 476 ms | 2.6 s | 10.6 s |
| import peak working set | 26 MiB | 27 MiB | 28 MiB | 30 MiB |

Notes:
- `list` and `search` parse **every chat file in full** and keep **all of them in memory at
  once** (`read_all` collects a `Vec<Chat>` before summarising). Peak memory is about 3.8 times
  the data on disk.
- Parsing one file at a time is about 2 times faster and flat in memory (the serde row). The
  first-1-KiB row shows that opening 20,000 files costs about 2.3 s on its own (Defender plus
  the file system). Only an index file avoids that cost.
- Import streams one file at a time, so its memory stays flat. It reports nothing until it
  finishes, and it parses files that will be skipped as already present.

### Single chat: file size, open, save

The sizes use the emulated record. Real sizes depend on the system prompt and reply lengths,
but the quadratic term (about 150 bytes per earlier message, per reply) does not.

| Messages | File size | `get` | `to_serde_json` (`chat_get`) | JSON sent to the page | `append_message` (one save) | Peak working set |
|---:|---:|---:|---:|---:|---:|---:|
| 2 | 6 KiB | 0.1 ms | 0.05 ms | <0.1 MiB | 2–9 ms | 4 MiB |
| 100 | 0.70 MiB | 3.4 ms | 4.6 ms | 0.4 MiB | 9–16 ms | 14 MiB |
| 250 | 3.2 MiB | 15 ms | 24 ms | 1.8 MiB | — | 48 MiB |
| 500 | 11.1 MiB | 52–67 ms | 100–129 ms | 5.9 MiB | 144 ms | 164 MiB |
| 800 | 27.0 MiB | 135–149 ms | 281–309 ms | 14.1 MiB | 369–412 ms | 401 MiB |
| 900 | 33.4 MiB | **fails** | — | — | **fails** | — |
| 1,000 | 41.1 MiB | **fails** | — | — | **fails** | — |
| 2,000 | 158 MiB | **fails** | — | — | **fails** | — |

"Fails" means `ChatError::Damaged`: "it is 34 MB, over the 32 MB limit for one chat". The
store refuses to read any file over `MAX_CHAT_FILE_BYTES` (32 MiB).

Request-record trimming (`request_record::bounded`, step 3, copied into the bench): 0.2 ms up
to 2,000 listed messages. At 4,000 it takes 404 ms because it removes from the front of a
`Vec` and re-serialises after every removal. Chats can't reach 4,000 messages today (see F1),
so this is latent.

### UI rendering (real `app/ui` in headless Edge, mock bridge)

| Chat list size | List DOM nodes | Re-render to DOM | Re-render to paint |
|---:|---:|---:|---:|
| 100 | 2,526 | 6 ms | 8 ms |
| 1,000 | 24,126 | 35 ms | 38 ms |
| 5,000 | 117,248 | 412 ms | 457 ms |
| 20,000 | 477,261 | **2,836 ms** | **2,988 ms** |

About 24 DOM nodes per list row, and every row is rendered (no windowing). The page is blocked
for the whole re-render. With the mock, about 120 synthetic rows did not appear at 5,000 and
20,000 (4,885 and 19,885 rows). I didn't chase this. It may be the mock, and it changes the
numbers by less than 3 %.

| Messages in the opened chat | Click to all messages in the DOM | To first paint | DOM nodes after open |
|---:|---:|---:|---:|
| 200 | 123 ms | 130 ms | 8,951 |
| 1,000 | 439 ms | 475 ms | 38,151 |
| 2,000 | 1,124 ms | 1,208 ms | 74,651 |

Every message is rendered (about 37 nodes per message with Markdown, code and a table). The
view cache keeps up to 12 chat views (`MAX_CACHED_VIEWS`), so several long chats can keep
hundreds of thousands of nodes alive.

Streaming: `LiveMarkdown.update` re-parses the whole reply and `JSON.stringify`s every block
on each animation frame, but replaces only the blocks that changed. Cost per redraw: 0.08 ms
at 1k characters, 0.19 ms at 5k, 0.57 ms at 20k and 1.36 ms at 50k. That stays well under a
16 ms frame, so it is fine. Each token is one Channel message from Rust, and the reply is
saved once at the end (`turn.rs:475`), not per token.

### App start-up and idle (chat self-test, temporary data dir, fake Ollama)

| Run | Seconds to report (start → chat turn done → Settings shown) | Idle CPU over 30 s (whole process tree) | Private memory (tree) | Working set (sum) |
|---|---:|---:|---:|---:|
| 1 | 7.96 s | 1.04 % of one core | 316 MiB | 516 MiB |
| 2 | 8.23 s | 0.68 % | 312 MiB | 510 MiB |
| 3 | 8.27 s | 0.47 % | 317 MiB | 512 MiB |

Private memory by process (run 1): the busiest WebView2 renderer has 152 MiB, the other
WebView2 processes 44 + 38 + 23 + 12 + 7 + 3 MiB, `observatory-app.exe` 13 MiB,
`nvidia-smi.exe` 22 MiB and `conhost.exe` 1 MiB. All three runs exited 0 with
`chat_verification.ok = true` and no JS errors.

Idle here was measured with the hidden window on Settings, so the Monitor charts were not
drawing. HANDOFF records **6.6–7.9 % of one core** with the Monitor showing (2.4 s to data,
about 224 MiB private). So about 6 % of a core goes to drawing the four charts once a second.
I did not re-measure that (see Method).

After each run, an `nvidia-smi.exe` was still listed briefly (under 1 s) and then gone.
The temporary self-test folders were removed.

## Findings

Severity: **Critical** (data loss or crash in normal use), **High**, **Medium**, **Low**.

**F1 — Critical. Long chats become unreadable at about 850–900 messages.** Every assistant
reply stores a request record that lists *every* earlier message (`describe_messages`), so a
chat file grows quadratically: 0.7 MiB at 100 messages, 11 MiB at 500, 27 MiB at 800 and
33 MiB at 900. Above 32 MiB, `read_chat` returns `Damaged`. From then on `chat_get` fails, the
chat drops out of `list`, and the next reply's `store.update` fails, so the reply is lost
("Could not save the reply" goes only to the log and stderr). Nothing on disk is deleted, but
to the owner the chat is gone. Before the limit, every save already rewrites up to 27 MiB
(about 0.4 s and 300 MiB of memory per save at 800 messages).

**F2 — High. `list` and `search` read and parse every chat, holding all of them in memory.**
At 20,000 chats that is 14 s and 4.7 GiB per call. At 5,000 it is 2.6 s and 1.2 GiB.
`refreshList` (a full `chats_list`) runs at start-up, at each turn start (`turns.js:123`),
at each turn end (`turns.js:151`), after reconnecting (`turns.js:83`), after an import and
after rename, pin or delete. So every message pays for two full scans.

**F3 — High. Search queries pile up and are never cancelled.** Each keystroke, after a 180 ms
debounce, starts a new `chats_list` on the blocking thread pool (`off_main`). The page ignores
stale answers (`listSeq`), but the Rust work still runs to the end. Typing a word slowly at
20,000 chats can start 5–6 concurrent 4.7 GiB scans, more than this 32 GiB machine has free.
That risks an out-of-memory crash or heavy paging.

**F4 — Medium. The chat list renders every row.** At 20,000 chats a re-render blocks the page
for 3 s and holds 477k DOM nodes. It re-renders twice per turn (F2). It is fine up to about
1,000 chats (38 ms).

**F5 — Medium. Opening a long chat renders every message, and `chat_get` sends every request
record.** A 2,000-message chat takes 1.2 s to paint and holds 75k nodes. The page receives the
records although only "What was sent" uses them. At 800 messages that is 14 MiB of JSON plus
0.3 s of conversion on the Rust side.

**F6 — Medium. Telemetry never pauses in Rust.** The sampler (2 Hz), the `telemetry` event
emit (2 Hz) and `nvidia-smi -lms 1000` run whether the window is visible, minimised or on
another page. The JS side stops drawing when hidden (`visible()` guards, `visibilitychange`),
which is why idle falls from about 7 % to under 1 %. ROADMAP Phase 1 says "pause when
minimised". That is true of the drawing, not the sampling. Sampling on for history is a fair
choice, but the 2 Hz IPC event to a hidden page is wasted.

**F7 — Medium. No single-instance guard.** No Tauri single-instance plugin and no named
mutex. A second launch starts a second app, a second `nvidia-smi` (plus conhost) and a second
`ChatStore`. The per-chat locks are in-process only (`ChatLocks`), so two instances writing the
same chat can lose an update. The atomic rename prevents torn files, not lost writes.

**F8 — Medium. Saving and import give no feedback at scale.** Importing 20,000 chats takes
37.5 s with no progress. Already-present files are parsed in full before the "exists" check
(10.6 s for a re-import that copies nothing). A failed reply save is logged but the page is not
told (`turn.rs:489–497`; the sink is never called on `Err`).

**F9 — Medium (test reliability). The plain self-test is not hermetic.** It uses the real
`app_data_dir`. At start-up, `ChatState::open` runs `clean_unsent()` (deletes) and
`seed_starters()` (creates) there, the WebView uses the real profile, and the Chat page lists
the owner's real chats. HANDOFF says the plain self-test "never writes them". That holds for
chats, not for uploads or skills.

**F10 — Low. The chat self-test cannot measure scale.** The data dir comes from
`scratch_root()` (temp dir + pid + nanoseconds, created fresh), and `verify_store` expects
exactly one chat. You can't point it at a prepared large data set without a code change (see
R8).

**F11 — Low. Quadratic trimming in `request_record::bounded`** (404 ms at 4,000 messages).
It is latent while F1 stands.

**F12 — Low. The view cache can hold several very large DOMs** (up to 12 views, about 37 nodes
per message, never measured against a memory budget).

**F13 — Low. Sync Tauri commands run on the main thread.** These are `telemetry_snapshot`,
`telemetry_history` (clones the 1,800-sample ring buffer every second while the Monitor is
visible), `log_ui_error` (a file write, rate-limited), `app_info`, `side_chat_stop`,
`selftest_mode` and `selftest_report`. All are cheap today, but `log_ui_error` does disk I/O
on the main thread.

**F14 — Low (observability). The stats don't say where each number came from.** The reply
stats line mixes Observatory's own measurement (time to first token, wall time) with Ollama's
counters (load, prompt eval, eval, tok/s) and doesn't say which is which. The breakdown is
only in a `title` tooltip, which keyboard and touch users can't reach. The fit check does say
"(estimate)". The Monitor marks stale and missing values (dash, stale age, "No GPU
readings"). Temperature and power are shown only as current values in the GPU card, with no
history.

Checked and found fine:
- **Bounded:** the log rotates at 1 MiB × 3 files (600-character lines, 20 UI errors a
  minute), the telemetry history holds 1,800 samples (about 120 KB), a reply is capped at
  4 MiB, an HTTP body at 32 MiB, the side chat at 60 messages, an export at 20 MB and a request
  record at 256 KiB (per record, not per chat: F1).
- **Lifecycle:** pages start once (`main.js`), and switching sets `setActive` only, so
  switching leaks no listeners or timers. The ask card clears its interval, the preview
  disconnects its ResizeObserver, and timers in `turns.js` are cleared per turn.
- **Polling:**
  - the loaded-models card polls `/api/ps` every 5 s, only while the Monitor is visible
  - the Monitor history refreshes every 1 s, only while visible
  - the model list (`chat_models`) is not polled; it loads at start and on catch-up when it
    was offline
  - Usage caches its folder scan for 60 s
- **Threading:** every chat, settings, data, skills and dev command runs through `off_main`
  (`spawn_blocking`). Turns and side chats run on their own threads.
- **Processes:** one `nvidia-smi` under a job object (no orphans; it exits within a second of
  the app), one conhost, and the normal set of WebView2 processes (8).

## Recommendations

Effort: **S** is under a day, **M** is 1–3 days, **L** is over 3 days.

**R1 (fixes F1) — M. Store request records outside the chat, and stop listing every earlier
message in each record.**
- **Approach.** Store each record as an id range or hash list plus only the messages that
  *changed* or were skipped. Or move records to `<data>/requests/<chatId>/<messageId>.json`,
  loaded on demand by "What was sent". Keep LOCAL compatibility: LOCAL ignores the unknown
  `request` key either way.
- **Migration.** Existing chats near or over the limit need a recovery path: a one-off
  rewrite that moves records out. A chat over 32 MiB should open read-only with a clear
  banner, not vanish.
- **Acceptance.**
  - A chat file grows linearly: no more than 8 KiB per message on average for the bench's
    content mix.
  - A synthetic 2,000-message chat stays under 16 MiB, opens and accepts a reply.
  - An over-limit file is listed as "too big to open" rather than skipped silently.
- **Measurement.** The bench's `huge` sizes at 100, 500, 1,000 and 2,000 messages (today
  0.7, 11, 41 and 158 MiB) must fall roughly linearly. `get` and `append` must succeed at
  2,000.

**R2 (fixes F2) — M. Keep a chat index.**
- **Approach.** Add `<data>/chats/index.json`, or an in-memory index built once and updated on
  every write, holding the summary fields. `list` reads only the index. Rebuild it when the
  index is missing or its timestamp is older than the folder's newest file (LOCAL may write the
  same folder). Until then, a cheaper interim step is to stream `read_all` (parse one file,
  summarise, drop) so memory stops scaling.
- **Acceptance.** `list()` at 20,000 chats takes ≤ 50 ms warm and ≤ 500 ms on a cold rebuild
  with a flat memory curve.
- **Measurement.** The bench `list` row: today 14.0 s and 4.7 GiB; target ≤ 50 ms and ≤ 64 MiB
  peak.

**R3 (fixes F3) — S/M.**
- **Approach.**
  - Make search cancellable: a generation counter checked per file, so a newer query stops an
    older one.
  - Allow one search at a time.
  - Stream files one at a time, as in R2.
  - Later, a search index (an inverted index or per-chat lowercase text cache) if 20,000-chat
    search must be fast.
- **Acceptance.**
  - Ten queries started 50 ms apart give at most one scan running at a time.
  - Peak memory ≤ 2 times that of a single file-at-a-time scan.
- **Measurement.** A new bench mode that fires ten `search` calls from threads, reporting peak
  working set (today it would be about 10 × 4.7 GiB) and total time.

**R4 (fixes F4 and the per-turn part of F2) — S.**
- **Approach.** After a turn, update the one row from the `saved` event's `chat` summary
  instead of calling `refreshList`. Render the list windowed: the first 200 rows plus "Show
  more", or virtual scrolling. Keep the full list for keyboard navigation and the Ctrl+K
  palette in memory, not in the DOM.
- **Acceptance.** A turn triggers zero `chats_list` calls. A list re-render at 20,000 chats is
  ≤ 50 ms with ≤ 10k nodes in the list.
- **Measurement.** The headless probe (`rerender_to_paint_ms`, `list_nodes`): today 2,988 ms
  and 477k nodes. Count IPC calls in the chat self-test (add a counter to `selftest_report`).

**R5 (fixes F5 and F12) — M.**
- **Approach.**
  - Leave `request` out of `chat_get` and fetch it with `chat_request_body` or a new
    `chat_request_record` when "What was sent" opens.
  - Render the newest 100 messages and add older ones on scroll-up (keep Find working by
    searching the data, not the DOM).
  - Give the view cache a node or message budget, not just a count.
- **Acceptance.** At 800 messages the `chat_get` payload is ≤ 2 MiB. A 2,000-message chat
  paints in ≤ 200 ms with ≤ 10k nodes.
- **Measurement.** The bench `get` "JSON sent to the page" column (today 14.1 MiB at 800) and
  the headless probe `open_to_paint_ms` and `dom_nodes_after_open` (today 1,208 ms and 74,651).

**R6 (fixes F6) — S.**
- **Approach.** Listen for window visibility in Rust: `WindowEvent::Focused`, minimise and
  restore, or a `page_visible(bool)` command sent from `visibilitychange`. While hidden, stop
  emitting `telemetry` events (keep sampling for history). Optionally drop sampling to 1 Hz
  and pause nvidia-smi after N minutes hidden, with a visible "history paused" gap marker
  (principle 3).
- **Acceptance.** Minimised idle is ≤ 0.3 % of one core for the whole tree. History still has
  no gaps when the setting keeps sampling on.
- **Measurement.** The self-test `idle.percent_of_one_core` with a new
  `OBSERVATORY_SELFTEST_HIDDEN_IDLE=1` that sends the page hidden first. Today it is 0.47–1.04 %
  in the hidden-window chat self-test.

**R7 (fixes F7) — S.**
- **Approach.** A single-instance guard: a named mutex `Local\com.zead.observatory`, or
  `tauri-plugin-single-instance` (a new crate, so the owner decides). The second launch focuses
  the first window and exits. The self-test modes skip the guard.
- **Acceptance.** Launching twice leaves one app process and one nvidia-smi.
- **Measurement.** A process count (`Get-CimInstance`) after a double launch, in a scripted
  check that keeps windows hidden.

**R8 (fixes F9 and F10) — S.**
- **Approach.**
  - Give the plain self-test the same temporary data dir and WebView profile as the chat
    self-test, so no self-test touches real data.
  - Add `OBSERVATORY_SELFTEST_SEED=<dir>` (honoured only with `OBSERVATORY_SELFTEST_OUT`). It
    copies the given LOCAL-format `chats` folder into the temporary data dir before start-up
    and makes `verify_store` count "seeded + 1".
  - Add `seconds_to_chat_list` and `ms_open_largest_chat` to the page report (`js/selftest.js`
    already drives Chat).
- **Acceptance.** Both self-tests leave `%APPDATA%\com.zead.observatory` byte-identical. A
  20,000-chat seed run reports list-render and open timings.
- **Measurement.** A hash of the real data dir before and after (file list, sizes, mtimes),
  and the new report fields.

**R9 (fixes F8) — S.**
- **Approach.**
  - Import: check `target.exists()` before reading and parsing the source, and report progress
    (a count every 250 files) through a Channel.
  - Failed save: send a `save_failed` event so the page shows the reply as unsaved, with
    Retry and Copy.
- **Acceptance.** A re-import of 20,000 existing chats takes ≤ 1 s. A failed save shows a
  visible error in the chat.
- **Measurement.** The bench import "again" row (today 10.6 s). A unit test with a store
  whose chat file is over the limit.

**R10 (fixes F11) — S.** Trim in one pass in `bounded`: compute each entry's serialised length
once and drop a prefix by a running sum.
- **Acceptance.** ≤ 5 ms at 10,000 messages.
- **Measurement.** The bench `bounded` mode (today 404 ms at 4,000).

**R11 (fixes F14) — S.**
- **Approach.** Mark where each number came from in the reply details: "measured by
  Observatory" for time to first token and wall time, "reported by Ollama" for load, prompt
  eval, eval and tokens. Put the breakdown in a focusable popover instead of a `title`
  tooltip.
- **Acceptance.** Every stats number has a visible source. A Node test over `statsLine`.
- **Measurement.** A UI test, plus a preview render.

### Observability roadmap (proposal, cheapest first, no new polling loops)

1. **An event log (in-session ring buffer, then saved).**
   - **Events.** One `Event { at, kind, subject, detail, duration_ms, outcome }` stream fed by
     code that already exists:
     - turn start and end (the log line in `turn.rs`)
     - tool and skill calls with status
     - lookups asked, allowed or denied
     - nvidia-smi state changes
     - Ollama reachable or unreachable (from calls already made)
     - import and export, and command errors
   - **Storage.** A ring of about 2,000 events in memory. Later, a daily JSONL file with 14-day
     retention under `<data>/events/`. The M5 "saved history" decision covers the location.
   - **Display.** It appears as a "Recent activity" list on the Monitor and as a page of its
     own.
   - **Rules.** No message text, the same rule as the log.
2. **A per-request timeline.** The record already has rounds, `ms`, `firstTokenMs`, `loadMs`,
   `promptEvalMs` and `evalMs`. Draw it as a horizontal bar per round in "What was sent": queue
   or connect, load, prompt eval, first token, generation, and tool execution between rounds.
   It needs only the data stored today (plus per-tool `ms`, one field).
3. **Model lifecycle.**
   - **Detection.** Derive load and unload events from data already fetched: the `loadMs > 0`
     in a reply means "model was loaded for this request", and the 5 s `/api/ps` poll (only
     while the Monitor is visible) adds a "loaded", "unloaded" or "expires at" diff whenever a
     poll runs. No new loop.
   - **Display.** Shown on the loaded-models card and in the event log.
4. **Per-process attribution.**
   - **Process memory and CPU.** Extend `SystemCollector` to sample the CPU and memory of a
     fixed allow-list by executable name (`ollama.exe`, `ollama_llama_server.exe`,
     `observatory-app.exe` and its WebView2 tree, `nvidia-smi.exe`) on the existing 2 Hz tick
     (sysinfo already refreshes processes for the self-test).
   - **Display.** Show "Ollama" versus "Observatory" stacked under the CPU and RAM charts. No
     command lines or environments (principle 5).
   - **VRAM.** Per-process VRAM comes from `nvidia-smi --query-compute-apps` (a second query in
     the same loop, or every 5 s).
   - **Label.** Mark it "detected by process name".
5. **Tool and agent status.** A live strip in the chat (it partly exists as tool chips) and an
   aggregate on the Monitor: running turns, waiting asks with countdown, and the last N tool
   calls with status and duration. Phase 5 (ACP) feeds the same event type.
6. **Saved metric history (M5).**
   - **What.** Downsample to 10 s buckets (min, avg, max) for CPU, RAM, GPU, VRAM, temperature
     and power (temperature and power history are already wanted in ROADMAP Phase 3).
   - **Storage.** Write a compact binary or CSV append file with 7–30 day retention, about
     1–2 MB a day.
   - **Display.** Session plus saved history in one chart, with a visible seam.
7. **Inference rollups.**
   - **What.** p50 and p95 time to first token and tok/s per model over the last N replies.
   - **Source.** Computed from the stats already stored, alongside Usage's existing scan, or
     better from the R2 index once it carries per-reply stats.
   - **Rule.** Label it "from N saved replies".
8. **A self-diagnostics panel.**
   - **Shows.** App version, uptime, process tree memory and CPU (the self-test code already
     measures this), data folder sizes, the chat-index state, log size, event-log drop count,
     and the last 20 errors.
   - **Export.** A "Copy diagnostics" button that excludes all message text.

Rules for all of these: every value carries where it came from and its age, missing data shows
a dash, estimates say "estimate", nothing polls while hidden, and every new store has a size
cap and a retention setting with a visible default and a reset (principle 10).

## Scratch artefacts (not in the repo)

These are under
`C:\Users\samue\AppData\Local\Temp\claude\84d1db84f94f8e98\d4024add-0ff4-46b1-8ddc-c1b1d3661272\scratchpad\perf-review\`:
- `bench\` (the Rust bench)
- `js\mock-perf.js`, `js\probe.js` and `js\cdp.mjs` (the headless render probe)
- `js\md.mjs` (the streaming parse cost)
- `results-*.txt` (raw output)
- `chat1..3.json` (the self-test reports)

The synthetic chat data (about 1.7 GB) and the Edge profile have been deleted.
