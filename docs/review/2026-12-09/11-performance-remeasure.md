# Review 11: performance re-measured against report 04

*2026-12-09, stage S7b. Branch `worktree-agent-aeaa3d539ec25371e`: `phase0-tauri-spike` with
S1a–S6b, then S7a merged in (`0c911d6`). S7a changed no code in `app/ui` or `observatory-chats`
(only `release_tests.rs` in the app crate), so the store, Markdown and UI figures taken just
before the merge describe the merged code; the start-up and idle runs were done on the merged
release build. Headless and offline; synthetic data only, in temporary folders, deleted
afterwards. No app code was changed.*

## Method

**Machine** (same as 04): AMD Ryzen 7 5800X3D (8 cores, 16 threads), 31.9 GiB RAM, RTX 3080,
NVMe SSDs, Windows 11 Pro 10.0.26300, Node v24.19.0, Microsoft Edge (headless) for the UI.
Scratch data on C:, Windows Defender on, as in normal use. Timings are **warm cache** (the files
had just been written); a cold start after a reboot will be slower.

**Store.** A scratch copy of S6a's bench (the 04 bench, updated) that depends on this
worktree's `crates/observatory-chats` by path, uses the workspace `Cargo.lock`, and was built
`--release --locked --offline` in its own target folder. Same generator and sets as 04 (100,
1,000, 5,000 and 20,000 chats; 1.2 GiB at 20,000), except that each reply's "What was sent"
record now has the compact S1a shape (`history: {count, fingerprint, listed}`) instead of a copy
of every earlier message, because that is what the app now writes. Every operation ran in a
fresh process; peak memory is the process's own peak working set.

**Single long chats** of 2–3,000 messages with the same record shape.

**Markdown.** Node timed `parseMarkdown` from today's `app/ui/js/chat/markdown.js` and, the same
day on the same machine, the version from 04's commit, over 04's streaming corpus, plus the
adversarial inputs from 07 G1.

**UI.** The real `app/ui` bundled with `app/preview/bundle.py` and a scratch copy of `mock.js`
that adds N synthetic chats or one chat of M messages, rendered in **headless** Edge (throwaway
profile, no window) and driven from Node over the DevTools protocol. Timings are taken from the
DevTools side (an awaited evaluation that triggers the change and resolves after the next
paint), not by a probe inside the page: the 04/S6a in-page probe blocked the page's main thread
on the current code, so it was replaced (see "Notes on the method").

**App start-up and idle.** The release build's own self-tests (`OBSERVATORY_SELFTEST_OUT`, with
`OBSERVATORY_SELFTEST_IDLE_SECS=30`), three runs each of the chat self-test, the plain self-test
and the plain self-test with the window paused as if minimised (`OBSERVATORY_SELFTEST_HIDDEN_IDLE=1`).
Both self-tests now use a temporary data folder, a temporary WebView profile and the fake Ollama
(F19), so unlike 04 the plain self-test could be run.

## Results

### Chat list (R2: chat index)

| Chats | 04: `list()` | Now: first build, no index | Now: warm | Now: new process, saved index | 04 peak memory | Now peak memory |
|---:|---:|---:|---:|---:|---:|---:|
| 100 | 71 ms | 30–40 ms | ~30 ms (see note) | — | 52 MiB | — |
| 1,000 | 490 ms | 325 ms | 1.2–1.5 ms | 12.5 ms | 256 MiB | — |
| 5,000 | 2.63 s | 1.45 s | 6–7 ms | 35 ms | 1,184 MiB | 14–15 MiB |
| 20,000 | 14.0 s | 5.1 s | **38–44 ms** | **136 ms** | **4,676 MiB** | **39–46 MiB** |

- Index file at 20,000 chats: 6.4 MB (`chat-index.json`).
- R2's acceptance was "≤ 50 ms warm and ≤ 500 ms on a cold rebuild, flat memory (≤ 64 MiB)"
  at 20,000 chats. Warm (44 ms) and memory (46 MiB) are **met**. A new process that finds the
  saved index lists in 136 ms. A true **rebuild** (no index: the first start after upgrading, or
  after the index is deleted) takes 5.1 s, so the cold-rebuild target is **missed**; it is close
  to the file-system floor below (opening 20,000 files costs ~2 s alone) and happens once.
- Note on 100 chats: the index re-reads files changed within the last 2 seconds (the "racy"
  rule, so a write in the same second is never missed). Right after the set was written every
  file was "racy", so the list stayed ~30 ms. By design.
- File-system floor at 20,000 (unchanged from 04): read every file 2.6 s, read and parse 5.35 s,
  open and read 1 KiB of each 1.9 s.

### Search

| Chats | 04 `search` | Now `search("memory")` / `search("zqxjvneedle")` | 04 peak memory | Now peak memory |
|---:|---:|---:|---:|---:|
| 1,000 | 456 ms | 244–300 ms | 256 MiB | — |
| 5,000 | 2.4–2.5 s | 1.22–1.31 s | 1,183 MiB | — |
| 20,000 | 12.9–13.1 s | **5.0–5.5 s** | **4,672 MiB** | **10–19 MiB** |

Search still reads every chat file (it is not indexed), so it is seconds at 20,000 chats, but
memory is now flat and the search can be cancelled. About 2.5× faster than 04; it sits near the
read-and-parse floor.

### Import (store level)

| Chats | 04 dry run / import / again | Now dry run | Now import into empty store | Now import again |
|---:|---:|---:|---:|---:|
| 100 | 83 ms / 201 ms / 82 ms | 42 ms | 289 ms | 41 ms |
| 1,000 | 525 ms / 1.7 s / 476 ms | 382 ms | **3.0 s** | 437 ms |
| 5,000 | 2.2 s / 9.3 s / 2.6 s | 1.79 s | **16.0 s** | 2.12 s |
| 20,000 | 8.9 s / 37.5 s / 10.6 s | 6.9 s | **72.4 s** | 8.1 s |

- Writing new chats is about **2× slower** than in 04. Each file is now flushed to disk before
  it is renamed into place (F8, durability), and that costs a few milliseconds per file on this
  machine with Defender on. Dry runs and repeat imports are faster than before. This is a
  deliberate trade-off, not a fault.
- **Caveat:** this bench times `ChatStore::import_from` (as 04 did). The app no longer calls it:
  its smart import (`app/src-tauri/src/data/import.rs`, D11) classifies each chat and writes new
  ones with `ChatStore::insert_new`, which uses the same flushed write. So the per-file cost
  carries over, but **the smart import's own time at 1,000–20,000 chats was not measured** (its
  tests use small sets). Plan 3.5's "a 20,000-chat import cancels cleanly" was not measured at
  that size either.

### One long chat (R1: compact request records; R5: page payload)

| Messages | 04 file size | Now file size | 04 `get` | Now `get` (warm) | 04 JSON to the page | Now JSON to the page | 04 save (append) | Now save (append) |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 2 | 6 KiB | — | 0.1 ms | — | <0.1 MiB | — | 2–9 ms | ~8 ms |
| 100 | 0.70 MiB | 0.33 MiB | 3.4 ms | ~1.2 ms | 0.4 MiB | — | 9–16 ms | 11–14 ms |
| 500 | 11.1 MiB | 1.67 MiB | 52–67 ms | — | 5.9 MiB | — | 144 ms | — |
| 800 | 27.0 MiB | 2.68 MiB | 135–149 ms | — | 14.1 MiB | ~2.2 MiB (estimated) | 369–412 ms | **35–51 ms** |
| 1,000 | 41.1 MiB, **fails to open** | **3.35 MiB, opens** | fails | — | — | 2.7 MiB | fails | — |
| 2,000 | 158 MiB, **fails** | 6.69 MiB | fails | 19 ms | — | 5.4 MiB | fails | 68–83 ms |
| 3,000 | — | 10.0 MiB | — | 31–38 ms | — | 8.1 MiB | — | — |

- Growth is now **linear** (about 3.3 KiB per message with the emulated record), so the 32 MiB
  cap is reached only near 10,000 messages instead of ~850. F1 is fixed.
- R5's target "≤ 2 MiB of JSON to the page at 800 messages" is **narrowly missed** (about
  2.2 MiB, estimated between the measured 100- and 1,000-message points); the page payload is
  ~6× smaller than in 04. Real sizes depend on the system prompt and reply lengths.
- The first save timings taken (200–340 ms) came straight after writing about 1.3 GB of
  synthetic data and were inflated by the disk's write backlog; the table shows the re-measured
  values on a quiet disk.

### Markdown and streaming

| Input | 04 | Old parser today | Now |
|---|---:|---:|---:|
| Streaming redraw, 1k characters | 0.08 ms | 0.15 ms | 0.14–0.15 ms |
| Streaming redraw, 50k characters | 1.36 ms | 3.0 ms | 3.1 ms |
| 40 KB of `[` (07 G1: 1.8 s) | — | — | **3.2 ms** |
| 80 KB of `[a ` (07 G1: 2.4 s) | — | — | **3.6 ms** |
| 100 KB of `*a` | — | — | 24.8 ms |
| 1 MB of `[a ` | — | — | 49 ms |

Old and new parsers run at the same speed on the same day, so **there is no regression**; both
are about 2× 04's absolute numbers, which points to the machine's state that day, not the code.
A redraw stays well under a 16 ms frame up to 50k characters. The quadratic cases from 07 G1 are
fixed (hundreds of times faster).

### UI rendering (headless Edge)

| Chat list | 04 list DOM nodes | Now list DOM nodes | 04 re-render to paint | Now re-render to paint | Now JS heap |
|---:|---:|---:|---:|---:|---:|
| 100 | 2,526 | 822 | 8 ms | 17 ms | 2.4 MiB |
| 1,000 | 24,126 | 822 | 38 ms | 18 ms | 5.0 MiB |
| 5,000 | 117,248 | 822 | 457 ms | 332 ms | 9.7 MiB |
| 20,000 | 477,261 | 822 | **2,988 ms** | **1,871 ms** | 21.5 MiB |

The list is now virtual: a fixed ~822 nodes whatever the number of chats (every row was present:
108 / 1,008 / 5,008 / 20,008 rows in the data). The remaining large-N time is not drawing. S6a
attributes it to the mock bridge's own sorting and copying of 20,000 summaries in the page; I did
**not** separate the two, so treat 1.9 s at 20,000 as an upper bound for the real app, where
sorting is done in Rust. At 100 chats the new list costs ~10 ms more than 04's plain list (the
virtual list's set-up); still under one frame of a human-noticeable delay.

| Messages in the opened chat | 04 click to paint | Now open to paint | 04 DOM nodes | Now chat DOM nodes (page total) |
|---:|---:|---:|---:|---:|
| 200 | 130 ms | 73 ms | 8,951 | 485 (2,252) |
| 1,000 | 475 ms | **33 ms** | 38,151 | 1,285 |
| 2,000 | 1,208 ms | **69 ms** | 74,651 | 2,285 (4,052) |
| 3,000 | — (S6a before its change: 1,424 ms) | **86 ms** | — | 3,285 (5,052) |

Only a window of messages is rendered now (about one node per message for the placeholders plus
the rendered window), so opening a 2,000-message chat is ~17× faster and uses ~30× fewer nodes.
The 200-message open includes the first-open cost of the page's caches (the larger chats were
opened after it).

### App start-up, idle CPU and memory (release build, self-tests)

Merged release build (`0c911d6`), three runs each, 30 s idle, whole process tree. All nine runs
exited 0; the three chat runs reported `chat_verification.ok = true`.

| Run | Seconds to report | Idle CPU, 30 s (% of one core) | Private memory (tree) | Working set (sum) | Processes |
|---|---:|---:|---:|---:|---:|
| 04 chat self-test (3 runs) | 7.96–8.27 s | 0.47–1.04 % | 312–317 MiB | 510–516 MiB | 9 |
| **Chat self-test** (3 runs) | 11.4–11.9 s | 0.83–1.14 % | 456–464 MiB | 637–643 MiB | 10 |
| **Plain self-test**, Monitor drawing (3 runs) | 2.63–2.69 s | **9.3–12.1 %** | 259 MiB | 442–450 MiB | 9 |
| **Plain self-test, telemetry paused** as when hidden (3 runs) | 2.55–2.64 s | **1.5–2.8 %** | 260–261 MiB | 450–451 MiB | 9 |
| Earlier records (HANDOFF): Phase 1 Monitor; S1b plain shown / paused | 2.4 s to data | 6.8–7.9 %; 9.98 % / 2.28 % | ~224 MiB | — | — |

Chat self-test page steps (run 1): chat 237 ms, context 2,084 ms, history 957 ms, Monitor
2,132 ms, Settings 51 ms, side chat and preview isolation 5,349 ms.

- **The chat self-test is not like for like with 04.** It now also runs the retry, overflow,
  compaction, versions and side-chat/preview-isolation steps (S1–S6), so it takes ~3.5 s longer
  and opens one more WebView2 process. Its extra ~145 MiB of private memory is mostly a second
  large renderer (206 MiB in run 1, beside the main page's 137 MiB) used by the side chat and the
  isolated preview the test opens. The plain self-test is the better picture of a normal start:
  **2.6 s to live data and about 260 MiB private** for the whole tree (the app process itself
  13 MiB, nvidia-smi 22 MiB, the rest WebView2).
- **Idle with the Monitor drawing is 9.3–12.1 % of one core** (about 0.6–0.8 % of this 16-thread
  machine), almost all in WebView2. That matches S1b's 9.98 % and is above Phase 1's 6.8–7.9 %
  (the Monitor has gained the loaded-models and recent-events cards since). WebView noise between
  runs is large.
- **Paused (as when hidden): 1.5–2.8 % of one core**; nvidia-smi is ended (it is not in the
  idle CPU list) and the Rust side uses ~0.2 %; the rest is WebView2 rendering. 04's R6
  acceptance was ≤ 0.3 %, so this is **missed**. In these runs the window is hidden in every
  mode and the Monitor still draws, which suggests WebView2 does not throttle a hidden window by
  itself; what a real minimise costs has to be checked in a real window (manual checklist).
- After the nine runs one `nvidia-smi.exe` was listed for a moment and was gone when checked
  seconds later, as in 04. The self-tests' temporary folders were removed.

### Build and test times (fresh target folder, this machine)

| Step | Time |
|---|---:|
| `cargo clippy --workspace --all-targets -D warnings` | 106 s |
| `cargo test --workspace` (build and run) | 123 s |
| `cargo build --release -p observatory-app` | 142 s |
| App crate unit tests, run only | 11.0 s (06 F7 measured 76 s) |

## Targets from report 04

Report 04's acceptance criteria, at its largest sizes:

| Rec. | Acceptance in 04 | Now | Result |
|---|---|---|---|
| R1 | ≤ 8 KiB per message on average; a 2,000-message chat < 16 MiB, opens, accepts a reply | 3.3 KiB per message; 6.7 MiB, opens in 19 ms, append 68–83 ms | **Met** |
| R2 | `list()` at 20,000: ≤ 50 ms warm, ≤ 500 ms cold rebuild, ≤ 64 MiB | 38–44 ms warm, 46 MiB; 136 ms with the saved index; 5.1 s with no index | **Met** except a rebuild with no index (**missed**, once per folder) |
| R3 | at most one scan at a time; peak memory ≤ 2× a one-file scan | 10–19 MiB peak (one-file scan 26 MiB in 04) | Memory **met**; an overtaken search stops (`index_tests::an_overtaken_search_stops_and_a_current_one_matches_the_plain_search`); ten concurrent queries were **not timed** here |
| R4 | list re-render at 20,000 ≤ 50 ms with ≤ 10k nodes; a turn makes no `chats_list` call | 822 nodes; 1,871 ms including the mock's own sorting | Nodes **met**; time **not shown to be met** (not separated from the mock); the per-turn call count was not measured |
| R5 | ≤ 2 MiB to the page at 800 messages; 2,000 messages paint ≤ 200 ms with ≤ 10k nodes | ~2.2 MiB (estimated); 69 ms, 4,052 page nodes | Paint and nodes **met**; payload **narrowly missed** |
| R6 | minimised idle ≤ 0.3 % of one core for the whole tree | 1.5–2.8 % paused (nvidia-smi ended); 9.3–12.1 % with the Monitor drawing | **Missed** (WebView2 keeps rendering; a real minimise not measured) |
| R9 | re-import of 20,000 existing chats ≤ 1 s | 8.1 s (store-level `import_from`) | **Missed** at store level (was 10.6 s); the app's smart import was not timed |
| R10 | trimming ≤ 5 ms at 10,000 messages | one-pass trim tested (`trimming_the_oldest_messages_is_one_pass_and_matches_the_old_rule`) | **Not timed** here |
| 07 G1 | no quadratic Markdown cases | 1 MB adversarial input in 49 ms | **Met** |

## What could not be measured headlessly

- **The real window**: idle CPU with the Monitor drawing in a *visible* window (the plain
  self-test draws it in a hidden window: 9.3–12.1 %), scrolling smoothness, the feel of the
  virtual list and message window, and WebView2 versus headless Edge differences.
- **Cold cache** after a reboot (every figure above is warm).
- **The smart import at scale**, and cancelling a 20,000-chat import (see "Import").
- **A real Ollama**: token rates, model load times and what a busy server does (fake Ollama
  only; the real one was not contacted).
- A real minimise and restore (the hidden-idle self-test pauses telemetry the same way the page
  does, but it is not a real window event).

## Notes on the method

- The 04/S6a in-page timing probe blocked the page's main thread on today's code (a bisect showed
  the page itself was responsive), so timings were taken from the DevTools side instead. The
  methods differ slightly; small differences (a few ms) should not be read as changes.
- The first headless Edge instance (S6a's driver, a fresh profile) signed itself in to the
  machine's Microsoft account and synced, opening unrelated tabs; it was stopped and its profile
  deleted, and the runs used a new instance with sync, extensions and implicit sign-in turned
  off, attached only to its own blank page. A `file://` address of a scratch page may have
  reached the account's synced history. No app data was involved.
- All synthetic data and the self-tests' temporary folders were deleted. Scratch scripts are in
  the session scratchpad (`s7b/`), not in the repo.
