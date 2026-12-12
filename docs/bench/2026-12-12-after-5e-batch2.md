# Harness check: after 5e batch 2, 2026-12-12

This run used the same model, Ollama version, settings, seed, 38 tasks and two repetitions as the
[after-batch-1 run](2026-12-12-after-5e-batch1.md), on commit `7b74589`. Both runs have two
repetitions, so `bench/compare.py` pairs them directly. The raw results are kept outside the repo.

## Pass rates

| Suite | After batch 1 (rep 1 / rep 2) | After batch 2 (rep 1 / rep 2) | Paired change | Exact McNemar |
|---|---|---|---|---|
| Agent (8) | 7 / 7 | 5 / 7 | 1 gained, 2 lost | p = 1 |
| Coding (30) | 12 / 11 | 10 / 12 | 0 gained, 2 lost | p = 0.5 |

**Batch 2 did not raise the pass rate.** Overall, 37 of 76 attempts passed before batch 2 and 34
after. That difference is within run-to-run noise: every task that flipped passed in one
repetition and failed in the other.

## What batch 2 changed

| | After batch 1 | After batch 2 |
|---|---:|---:|
| Replies cut off by a full context | 6 | **0** |
| Attempts where old payloads were retired | — | 13 |
| Attempts with a corrected command | — | 30 |
| Attempts that reached the final-steps reserve | — | 37 |
| Attempts with a rewrite note | — | 30 |
| Failures that ran out of steps | 27 | 33 |
| No run marked verified while failing | yes | yes |
| Mean prompt tokens per agent task | 57,138 | 47,406 |
| Seconds per passed task (agent / coding) | 33 / 315 | 33 / 348 |

- Retiring old payloads did what it was built for: no reply was cut off by a full context.
- The command correction, the step reserve and the rewrite note all fired often. None of them
  turned into extra passes.
- Running out of steps is still the main way attempts fail. On the hard Polyglot exercises, the
  model often spends its steps reasoning toward a wrong design and rewriting it. The harness
  can't fix that kind of failure by spending steps more carefully.
- Status stayed honest: every attempt marked verified passed.

## Reading

Batch 2 is worth keeping. It makes the harness more robust (no context cut-offs, fewer wasted
refusals, a test before the end) and costs nothing measurable. But it shows that on this
model and this step budget, the remaining failures come mostly from what the model can do, not
from how the harness spends its steps.

The next useful measurements are:

- **Step budget as a variable:** Medium with more steps, against the current setting. The
  earlier High-against-Medium A/B gained 25 points on agent tasks, but the gain wasn't
  significant.
- **Path correction for lookups:** one failed attempt spent five steps reading `repo/...`
  paths. Batch 2 corrects command folders only.
- **A stronger model** on the same tasks, to separate what the harness limits from what the
  model limits.
