# Harness check: after 5e batch 1, 2026-12-12

Same model, Ollama version, settings, seed and 38 tasks as the [baseline](2026-12-12-baseline.md)
(owner approvals, Medium), on commit `3ca8b16`, with **two repetitions** (142 minutes). Raw results
are outside the repo.

## Pass rates

| Suite | Baseline (1 rep) | After, rep 1 | After, rep 2 | Passed both reps | Passed either rep |
|---|---|---|---|---|---|
| Agent (8) | 5 | 7 | 7 | 6 | 8 |
| Coding (30) | 10 | 12 | 11 | 8 | 15 |

- Four tasks went from failing in the baseline to passing in both repetitions: a02-credits-js,
  a03-queue-rust, python-tree-building and rust-word-count. No task that passed in the baseline
  failed in both repetitions.
- The agent gain (5 to 7 of 8, twice) is the clearest result. The coding gain (10 to 11–12) is
  within run-to-run noise.
- Coding passes over both repetitions by language: Python 7, JavaScript 12, Rust 4.

## Honest status

The host-decided status now matches the grader in every case where it claims success:

| Final status | Passed | Failed |
|---|---:|---:|
| verified | 32 | 0 |
| completed (no test applied) | 2 | 0 |
| out of steps | 2 | 27 |
| reply cut off at the token limit | 0 | 6 |
| repeated tool calls | 1 | 3 |
| tests failed | 0 | 1 |
| run failed | 0 | 2 |

No run was marked "verified" while failing. Of 40 failed attempts, 27 ended **out of steps**, which
makes step use the main target for batch 2. Six replies were cut off at the token limit, which is
new information worth a look.

## Cost and speed

| | Baseline | After batch 1 |
|---|---|---|
| Share of prompt tokens served from Ollama's cache (agent / coding) | 67% / 74% | 86% / 86% |
| Seconds per passed task (agent / coding) | 45 / 325 | 33 / 315 |
| Mean time per task (agent / coding) | 28 s / 108 s | 29 s / 121 s |

Keeping the tool list stable raised cache reuse to 86% in both suites. Coding tasks run a little
longer on average, because more of them now run all the way to the step limit.

## Other observations

- No protected-test edits were recorded.
- 68 of 382 commands were refused, mostly wrong paths and asks outside the owner policy.
- The only outside connections were MSVC's `vctip.exe` telemetry during Rust builds, as in the
  baseline.

## Next

Batch 2: step use. That means stopping repeated whole-file rewrites, keeping steps back for a final
check and one repair, correcting obviously malformed commands, and retiring old edit payloads.
Also look into the six token-limit cut-offs.
