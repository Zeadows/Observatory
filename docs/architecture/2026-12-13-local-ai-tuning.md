# Local AI tuning: what to change so every PC gets the best result (2026-12-13)

This is a proposal, not shipped work. It combines my harness-check bench runs from 12–13 December
(`docs/bench/2026-12-12-after-5e-batch2.md` and the High and Qwen4 runs after it) with research
on Ollama, model cards and other agent harnesses. Sources are listed at the end. Each item says
how strong its evidence is and what would confirm it.

## Who to design for

Steam's November 2026 survey puts the largest groups of gaming PCs at 8 GB of VRAM (35%), 12 GB
(21%) and 16 GB (17%). 24 GB is about 2%. Most of these PCs have 16–32 GB of RAM. So the default
experience has to be good on an 8–12 GB card, and "Best" on those cards should use system RAM
as well as the GPU.

## What the bench showed

- On the 9B (Qwen3.5), High effort passed 46 of 76 against Medium's 34. Most of Medium's failures
  ran out of requests. But 43 of High's 46 passes used 20 requests or fewer, so the gain is not
  mainly the request cap. High also doubles the lookup allowance and workspace context and
  thinks at review. I haven't measured which of these matters.
- On the same 28 tasks, Qwen4-35B-A3B (a mixture-of-experts model, partly in system RAM) passed
  86% of attempts against about 54% for the 9B at Medium. It was about 30% slower per task.
- With more requests, repeat loops became the 9B's main way to fail (14 of 30 failures).

## Proposed changes, most valuable first

1. **Always send a working context size in Developer mode.** Today Observatory sends `num_ctx`
   only if the user set one or applied "Fit to this PC". Otherwise Ollama's own default applies,
   which is 4096 tokens on cards under 24 GB (measured in D14; Ollama's docs agree). Agent work
   needs far more: Ollama itself recommends at least 64k for coding tools. Recommended setup
   should apply the Fit suggestion automatically, with 16–32k as the floor where memory allows,
   and show it. *Evidence: strong. Confirm: a fresh install on an 8 GB card, check `/api/ps`.*
2. **Send sampling settings per mode, from the model profile.** Observatory sends none, so each
   model file's defaults apply. Qwen3.5's file ships its general-chat values (temperature 1.0,
   presence penalty 1.5). Qwen's card recommends temperature 0.6 and presence penalty 0 for
   precise coding. A strong presence penalty discourages reusing words, and code reuses names
   all the time. Plan: profile values for coding requests (Qwen3.5/3.6: 0.6 / 0.95 / 20 / 0;
   Qwen4: 1.0 / 0.95 / 20 / 0 with thinking, 0.7 / 0.8 / 20 / 1.5 without; Gemma 4: 1.0 / 0.95 /
   64). Chat keeps the model's own values, and per-model overrides still win. *Evidence: vendor
   guidance; no test with my harness yet. Confirm: a 2×2 bench of temperature (0.6, 1.0) ×
   presence (0, 1.5) on the 9B.*
3. **Find the lever behind High's gain, then make it Medium's default.** Run High with one
   change reverted at a time (request cap, lookups, workspace allowance, review thinking). If
   one lever carries most of the gain, raise it at Medium too. Other harnesses allow 75–250
   steps, or no limit, and end with a summary step rather than a hard stop. *Evidence: my bench
   (+12 of 76); which lever is unknown.*
4. **Let "Best" use mixture-of-experts models that spill into RAM.** Setup now picks "Best" as
   the largest model that fits in VRAM, so an 8–12 GB card never sees a model like Qwen3.6-35B-A3B
   (about 13 GB at IQ3_XXS). That model runs at 20–40 tok/s on 8–12 GB cards with its experts in
   RAM, and its vendor reports 73.4 on SWE-bench Verified. The catalogue needs a RAM-aware
   "spills to RAM, still fast" class: for example Qwen3.6-35B-A3B when RAM is 32 GB or more,
   and Qwen4-35B-A3B only with 48 GB or more (its files carry an extra ~11.5 GB table).
   *Evidence: published speeds plus my Qwen4 run. Confirm: setup suggestions on a simulated
   12 GB / 32 GB PC.*
5. **Make the "Fit to this PC" cache setting model-aware.** The preset sets a q8_0 memory cache
   for every model. That's close to free for Qwen but measurably hurts Gemma 4 (KL divergence
   0.38 at q8_0). The setting is server-wide, so choose it from the user's main model, or
   suggest f16 when that's a Gemma. Never q4_0 for agent work. *Evidence: one independent
   benchmark (localbench, April 2026).*
6. **Stronger loop handling.** Detect a repeat of the same action with no change in state, and
   redirect once before stopping. This matters more as budgets grow. *Evidence: my bench (repeat
   loops are the top failure at High).*
7. **Check imported models before use.** Models imported from Hugging Face can arrive without
   sampling values or with odd stop tokens (my Qwen4 import had a `<think>` stop). A one-minute
   check (plain answer, tool call, tool result, final answer, with and without thinking) catches
   broken templates before a user blames the app. *Evidence: observed once; impact unmeasured.*
8. **Leave speculative decoding off for models that spill into RAM.** Ollama now drafts ahead
   (MTP) for some models. That helps when the model fits on the GPU but hurts when it spills
   into RAM. Offer it per model with a measured on/off result, not as a default. *Evidence:
   third-party reports; nothing official.*

## Testing gaps to close before acting on the above

- **The bench doesn't test what users get.** Bench models are tagged with a 32k context, but a
  default install probably runs at 4096 (item 1). Add a "stock" arm: the plain model tag with
  no settings changed.
- **The bench doesn't test the goal.** The coding set is Exercism-style puzzles, which are
  likely in the models' training data and are unlike "build me a calculator app". The everyday
  suite (`t3/everyday-bench-suite`) exists but hasn't been merged or run.
- **The Qwen4 subset is biased.** The 10 unfinished tasks are all Rust, where the 9B passes
  only 4 of 20 attempts against 30 of 56 elsewhere. So 86% overstates Qwen4 on the full set.
- **Effort bundles changes.** High changes five settings at once, so a gain can't be pinned to
  one. Change one thing per run.
- **Few repeats at temperature 1.0.** Two runs per task with an unseeded sampler leaves about
  ±4 of 76 as noise (batch 2 moved 3 with no real change). Decisions on small gains need 3+
  repeats or a larger set.
- **Nothing else should run during a bench.** Builds during the High run skewed its timings.

## Order of work (revised after an independent review)

1. Merge the waiting branches. Fix the recorder bug, record every sampling value sent
   (presence penalty is missing today), and let the comparison tool pair different models.
2. Make the bench match the app. It forces Developer mode and a 50-lookup cap where the app
   allows 20. Add a "first run" arm: plain tag, app defaults, loaded context read from
   `/api/ps`, with server-wide settings (cache type, flash attention) recorded.
3. Check the everyday graders before using them: dependencies available offline, build vs
   behaviour vs delivered program reported separately, plus a loosely worded request and a
   held-out variation.
4. Read existing traces to see which High limits actually bind, before choosing experiments.
5. Screen on about six varied tasks (Rust included) with matched repeats: first run, context
   only, context plus coding sampling, context plus High. Confirm the finalists on tasks the
   screen didn't use. Report task-level differences, regressions and time per verified pass.
6. Everyday chat measures alongside coding: short chat, summaries, follow-up recall, document
   questions, time to first answer, cold start, peak memory, game-mode unload.
7. Only then build: context sized to the PC (no fixed floor; if a working size won't fit,
   say so and suggest a smaller model), loop recovery, then sampling for Developer requests
   only (per-model options today also change chat), then Medium defaults, then RAM-aware model
   picks (large mixture-of-experts models stay opt-in until measured on an 8 GB card).

## Bench fixes found on the way

- In 10 High attempts the recorder marked every tool call `missing_argument` with empty
  arguments, although the calls ran. The format-error counts for those runs are wrong.
- `bench/compare.py` can't compare runs of different models. A task-level comparison on shared
  tasks would be useful for model trials.

## Sources (all read 2026-12-13)

- Ollama FAQ and context-length docs: https://docs.ollama.com/faq, https://docs.ollama.com/context-length
- Ollama releases: https://github.com/ollama/ollama/releases
- Model cards: https://huggingface.co/Qwen/Qwen3.5-9B, https://huggingface.co/Qwen/Qwen3.6-35B-A3B,
  https://huggingface.co/Qwen/Qwen4-35B-A3B, https://huggingface.co/google/gemma-4-12B-it
- KV cache quantisation benchmark: https://localbench.substack.com/p/kv-cache-quantization-benchmark
- Qwen3.6-35B-A3B on 8–12 GB cards: https://jeanfbrito.github.io/posts/running-qwen3.6-35b-moe-rtx3060-ncmoe/
- Steam hardware survey: https://store.steampowered.com/hwsurvey/
- Step limits in agents: https://opencode.ai/docs/agents, https://arxiv.org/abs/2510.16786
- MoE CPU offload request: https://github.com/ollama/ollama/issues/11772
