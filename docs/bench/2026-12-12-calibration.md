# Stage 5d harness check: calibration, 2026-12-12

One repetition of all four suites at Medium effort, to measure how long a full run takes
before planning the main run. This is a calibration, not the comparison the template
asks for: there is no High arm and only one repetition, so pass^1 is reported and no
paired statistics are given. Raw results, captures and transcripts are in the bench's
results folder, outside the repo.

- Observatory commit `ac308ed39083d5501c09f71f83a2814c32358075`, Ollama 0.40.21, native `/api/chat`.
- Model: Qwen3.5 9B at 32k context (`bench-qwen3.5-9b:32k`, digest `2872f35f2b99…`).
- Manual permissions with the bench's scoped approvals, Medium effort, seed 5.
- Polyglot pin `7e0611e77b54e2dea774cdc0aa00cf9f7ed6144f`. 30 exercises chosen with seed 5;
  each one's reference solution passes and its stub fails (`verify-coding`). Four first
  picks were rejected by that check and replaced.
- The run took **82 minutes**. The coding suite accounts for about 68 of them.

## Results

| Suite | Pass^1 (Wilson 95%) | Avg time | Avg requests | Prompt tokens per task (cached) | First token: all replies / follow-ups |
|---|---|---:|---:|---|---|
| Tool (20) | 19/20, 95% (76–99%) | 10.5 s | 1.6 | 5,484 (2,200, 40%) | 3.0 s / 0.45 s |
| Project (10) | 10/10, 100% (72–100%) | 15.2 s | 4.0 | 11,860 (6,958, 59%) | 1.5 s / 0.47 s |
| Agent (8) | 3/8, 38% (14–69%) | 33.0 s | 10.6 | 50,239 (34,557, 69%) | 1.1 s / 0.75 s |
| Coding (30) | 11/30, 37% (22–55%) | 135.3 s | 17.7 | 207,921 (157,316, 76%) | 2.0 s / 1.8 s |

Every task's first reply includes loading the model (about 3.7 s), because the bench starts each
task fresh. Coding by language: Python 2/10, JavaScript 7/10, Rust 2/10.

Agent results match H4's 9B Medium result (3/8). H4's 9B High result was 12/16.

## Cache reuse

Ollama reported its cached prompt tokens on every reply. Within a task, each follow-up
request reused almost the whole previous prompt, so only the new tool result was processed.
Follow-up first-token times were 0.1–1.8 s, against about 4.6 s for a task's first reply,
which includes the model load. That makes "faster follow-up replies" measured for the cache,
but not for High against Medium. The High-versus-Medium question needs the paired run.

## Why tasks failed

There were 25 failures: 24 in agent and coding, plus one tool task (t16 named the wrong
customer). The patterns below overlap.

| Pattern | Tasks | What happened |
|---|---:|---|
| Ran out of steps | 18 of 24 | Stopped at 18–20 tool calls, the Medium ceiling for one reply, often mid-fix ("Let me fix this:"). |
| Claimed success over failing tests | 7 | a02, python-sgf-parsing, javascript-bowling, rust-wordy, rust-two-bucket, rust-parallel-letter-frequency, rust-ocr-numbers: the final answer says the tests pass or the code is correct, but the scorer's tests fail. |
| Stopped mid-intention | 1 clear case | a01 ended after only 3 calls with "Let me run the pytest to see the failure:". rust-forth and rust-scale-generator also ended mid-sentence, but at the step ceiling. |
| Malformed tool calls | 3 | Two missing arguments and one unknown tool, each recovered by a correction. |
| Rust ignored tests | at least 1 | rust-nucleotide-codons believed `#[ignore]` tests could not be run, although the prompt names `-- --include-ignored`. |

The automatic classifier put 19 failures under "tests-failed", which hides the step ceiling.
The step count is the better signal.

## Second look: refused commands (added the same day)

A closer read of every command changes the picture above. 40 of the 198 commands the model
ran were refused, and 14 of the 24 failed agent and coding tasks had at least one refusal.
In those tasks the model often worked without seeing its tests: python-pov and
rust-scale-generator never got a test or build result at all.

- **The bench's stand-in approvals are narrower than a person would be.** The bench approves
  only a fixed list of test commands, run from the task folder. `pytest -q food_chain_test.py`,
  a single named test, `cargo build --offline` and `node --test test/receipt.test.js` were
  refused, though an owner would click Allow. This is a property of the bench, not of the
  app, and it lowers the agent and coding scores.
- **The model malformed commands in ways the harness could repair:**
  - 12 commands repeated the program name in the arguments (`cargo` with `cargo test …`,
    `node` with `node run-tests.mjs`).
  - Several used a working folder of `repo
epo`.
  - Some had `include-ignored` without its dashes.
  - One test run reached the 120-second command limit.

So "steps, not knowledge" was too strong. Hitting the step ceiling is often the result of
working blind after refusals, not only of the ceiling itself.

Before the main run:

1. Make the bench approve what an owner would plausibly approve: any test, check or build
   command for the project's own toolchain, inside the task folder. Keep the strict list as a
   separate, labelled setting so earlier results stay comparable.
2. Re-run the calibration's agent and coding tasks once, to separate the bench's effect from
   the harness's.

For 5e, a cheap harness fix:

3. Repair the common command mistakes before asking: a repeated program name, a doubled
   project folder, a missing `--`. Say in the step record that the command was corrected.

## Other anomalies found in the captures (added the same day)

- **Coding runs use the model's general sampling settings.** Observatory sends no sampling
  settings, so the model file's defaults apply: temperature 1.0 and presence penalty 1.5. The
  Qwen3.5 model card recommends temperature 0.6 and presence penalty 0.0 for precise coding
  in thinking mode. A presence penalty discourages repeating tokens, and code repeats names
  all the time. Not yet measured. An open Ollama issue (#14493, filed against an older version)
  says Ollama ignores penalties for Qwen3.5, which needs checking on the current version.
- **Long tasks reach the edge of the context window.** 34 requests in 7 coding tasks went over
  24k of the 32k-token window, the largest at 30,456. All 7 tasks failed. Nothing was cut off
  this time (no reply stopped for length), but a longer task would overflow. Trimming old tool
  output (5e) addresses this.
- **Every turn starts with a 3-second embedding step.** Project retrieval embeds the files
  with `nomic-embed-text` on the CPU and unloads it straight away, about 2.9 s per task. That is
  intended (it keeps graphics memory for the chat model), but it is a fixed cost on every
  first reply, and in the bench it hides inside "first token".
- **The harness's own errors are labelled as untrusted data.** "Not found" and "old_text was not
  found" reach the model wrapped as `Untrusted data (JSON string): …`. That label is meant
  for file and web content. Whether it confuses the model is not measured.
- **One test command ran into the 120-second limit** (python-two-bucket, twice), most likely an
  endless loop in the model's code. Each one cost two minutes of the task.
- **The unexplained connection:** the address is an Akamai CDN node. Rebuilding and testing the
  same exercise eight times in a watched job showed no connection, but those runs finished
  before the 2-second sampler fired, so this is not conclusive. The bench now records which
  process owns a non-loopback connection, so the next run will say.

## Network

One task, rust-word-count, showed one HTTPS connection from inside the task's process tree,
to a CDN address. The task passed, and its only command was `cargo test --locked --offline`.
The cause is not yet known: it could be Windows checking a certificate for a newly built
test binary, or rustup. It needs tracing before the main run.

## What this means for 5e

1. **Steps run out, often after refused commands** (see the second look). Where the model
   could run its tests, it was often still making progress when the call ceiling stopped it. Before raising the ceiling, use the steps better:
   trim old tool output, and let a run continue after a stopped reply under its existing budget.
2. **Hard completion gate.** Seven failures claimed success. The final answer must not say
   "tests pass" unless the last recorded test run passed. Otherwise it should say what failed.
3. **Stall recovery.** A reply that ends announcing a tool call it never made should get one nudge
   to make the call.
4. Tool tasks and project tasks are near the ceiling at 9B. Further gains there are small.

## Proposed main run

The documented full plan (612 attempts) would take well over a day at this pace. Proposed:

- Coding and agent only, Medium and High once each, interleaved by task (76 attempts, about 3 hours).
  That answers whether High's larger effort helps, with paired statistics.
- Tool and project: one more Medium repetition only if 5e changes touch them.
- Re-run the same set after each 5e change, as the regression check.

## Independent review (added the same day)

An independent review of the code and every capture (gpt-6.3-astra; full notes kept privately)
corrected and extended this report. Two of its claims were re-checked by the lead: the starter
guidance tells the model "You cannot run code in this app" while Coding offers `run_command`,
and a changed tool list broke cache reuse in 68 of 75 follow-ups (3 of 545 when unchanged).

Corrections:
- **"Seven false success claims" is unreliable.** The saved answer accumulates and is clipped
  to 4,000 characters, so 13 of 24 failures lack the full last response. The clearest false
  "all pass" claims are a07 and rust-ocr-numbers. SGF Parsing reported its failures, and a02
  passed the tests but broke the reproduce-first rule.
- **Step ceiling:** 17 of 24 failures actually stopped at the cap (the 18–20 call count was a
  proxy), and only one of them set `budget_hit`.
- **Two passes edited protected tests.** rust-word-count removed `#[ignore]` attributes, and
  javascript-rational-numbers added and then removed a test. The grader restores the originals,
  but it does not fail the task.

New findings for 5e, in its order:
1. The harness's own test detection misses flat pytest layouts and Rust's ignored tests, so
   its checks often run the wrong tests or none.
2. The final status should follow the latest real check, not the model's prose.
3. 58 whole-file rewrites with no run in between cost about 13 minutes, all in failed tasks.
4. Command mistakes overlap with refusals.
5. Changing the tool list near the end breaks Ollama's cache.
6. The starter guidance contradicts Coding mode.
7. The step budget needs a reserve kept for a check and one repair.
8. Nothing tests an empty-folder project with a real build.
9. The model's own words are dropped between tool rounds.
10. Error messages need clearer structure.
11. Thinking is spent on refusals.
12. A silent stop needs one continuation.
13. Old edit arguments dominate context: 883k characters, against 381k for read results.
14. Sampling settings by mode. Ollama 0.40.21 does forward penalties (source-checked), so the
    1.5 presence penalty is really applied.
15. Retrieval cost on small, explicit tasks.
16. Bench fields need separating: score, compliance, stop reason and claims.
