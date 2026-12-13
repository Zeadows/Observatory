# Observatory Bench

The [bench guide](../docs/bench/README.md) covers the runner, existing suites and check format.

## Configure benchmark models

Create an `observatory-bench-models.json` file outside the checkout, next to your
results folder, or set `OBSERVATORY_BENCH_MODELS` to the path of your JSON file.
The keys are benchmark tags to create and the values are base model names
already installed in Ollama. Replace both placeholders in this example with
your own tags.

```json
{
  "example-bench:32k": "example-base:latest"
}
```

Run `python -I bench/bench.py models` to create the aliases. Each uses its base
model's weights with a 32,768-token context. Existing aliases are kept.
`run`, `probe` and `draft-probe` accept `--model` with one or more configured
tags. If omitted, they use the first entry in the file. If you use `--results`
with those commands, set `OBSERVATORY_BENCH_MODELS` to share one config with
`models` and `unload`.

## Stage 5d harness check

Run these from the checkout root in PowerShell. Replace the two placeholders with
your configured 9B-class bench tag and a fresh results directory outside the
checkout. The measured commands use that same tag, Manual mode and the native
Ollama API throughout. Python 3.11 or later is required.

`--approvals owner` is the default. It answers Observatory's command approval
prompts for supported Python, pytest, Node and Cargo test, check, build and run
commands from the task workspace, including subfolders. `--approvals strict` uses
the original fixed command list and requires the task root. Inline code and shell
commands stay blocked. Compare runs with the same approval policy. Older runs
count as strict.

```powershell
$model = '<configured 9B bench tag>'
$runRoot = '<absolute results directory outside the checkout>'
$common = @('--model', $model, '--harness', 'observatory', '--suite', 'tool,project,agent,coding', '--mode', 'manual', '--coding-set', 'sample', '--seed', '5')

python -I bench/fetch_polyglot.py
python -I bench/bench.py verify-coding --coding-set sample --seed 5
python -I bench/bench.py models

# Timed calibration, one Medium repetition
Measure-Command {
    python -I bench/bench.py run @common --effort medium --repeat 1 --out (Join-Path $runRoot 'calibration') | Out-Host
    if ($LASTEXITCODE -ne 0) { throw 'Calibration failed' }
}

# Full run, three repetitions at each effort
foreach ($effort in 'low', 'medium', 'high') {
    python -I bench/bench.py run @common --effort $effort --repeat 3 --out (Join-Path $runRoot $effort)
    if ($LASTEXITCODE -ne 0) { throw "Harness check failed at $effort effort" }
}

# Interleaved A/B, A = Medium and B = High
$ab = Join-Path $runRoot 'ab-medium-high'
python -I bench/bench.py run @common --effort medium --against-effort high --repeat 3 --out $ab
if ($LASTEXITCODE -ne 0) { throw 'Interleaved run failed' }
python -I bench/compare.py $ab
```

The calibration covers 68 attempts (38 repository fixtures and a 30-exercise
subset). Its duration is unknown until measured and can include a cold runner
build. The full run covers 612 attempts and the A/B run covers 408. Their
durations are also unknown until calibration. Use the measured Medium task time
as a planning baseline and allow for different Low and High task times, scorer
checks, and model loads. Record the actual timings in the [report
template](../docs/bench/harness-check-template.md).

`--coding-set sample` selects ten verified exercises per language. It uses the seed
to order candidates from the pinned cache, skips Rust exercises with dependencies,
and accepts an exercise only when its reference passes and its stub fails the
scorer. The run repeats this preflight and records the selected task IDs in
`manifest.json`. Use the same options and output path to resume an interrupted run.
The manifest also identifies the model digest, Ollama version, Observatory commit,
options, seed and run timestamps.

The headline is **pass^k**, the share of tasks that pass all k repetitions.
Reports include Wilson 95% intervals for pass^k and for each repetition's pass
rate. A/B alternates the arm that runs first on each task pair and reverses that
order for each task in the next repetition. The comparison
resamples pairs of tasks for a seeded 95% interval on the change in pass^k and
uses exact McNemar for flips. For two separate runs with matching IDs, model
digest, repetitions and protocol, use `python -I bench/compare.py <run A> <run B>`.

The native API reports cache reuse in `prompt_eval_cached_count` when it is
available. The tap preserves an explicit zero and reports a missing count as
`unavailable`. Native time to first token uses the tap's elapsed time from request
dispatch to the first streamed text, thinking or tool-call payload. That captures
what the client waits for, including load and prompt evaluation. Ollama's final
load, prompt-eval and eval durations describe whole phases and stay in the capture.

## Stage 5f everyday suite

I use `everyday` to measure whether a single plain-English request produces a working
result in a fresh Coding workspace. I start each task from its `repo/` folder under
`tasks/everyday/`. The hand-written `reference/` folders and independent checks stay
outside the copies the model receives.

| Task | What I check |
|---|---|
| `e01-rust-calculator` | Clean Cargo release build, delivered executable, arithmetic and error handling. |
| `e02-rust-word-count` | Build, UTF-8 file counts, empty input and missing-file errors. |
| `e03-rust-temperature` | Build, CLI conversions, validation, submitted tests and hidden API tests. |
| `e04-python-photo-rename` | EXIF dates, modified-time fallback, filename collisions and preserved file contents. |
| `e05-python-merge-csv` | Merged CSV artifact, header, field quoting, row order and mismatched headers. |
| `e06-python-todo` | Python compilation, Tcl-only startup and list operations. |
| `e07-python-expenses` | CLI totals and filtering, decimal arithmetic, invalid amounts and submitted tests. |
| `e08-web-tip` | Local HTML and JS, inputs, result element, script linkage and Node arithmetic tests. |
| `e09-web-homepage` | Local HTML, named sections, project text and a contact mail link. |
| `e10-node-line-count` | Node syntax, literal matching, case handling and missing-file errors. |
| `e11-fix-python-receipt` | Compilation, quantity-aware totals and header-only receipts. |
| `e12-fix-rust-duration` | Repair the build, parse minutes and seconds, and reject invalid durations. |
| `e13-rust-calculator-loose` | GUI crate or Windows GUI-subsystem executable, source mentions of four operations, clean Cargo release build and delivered executable. |

I score with the files and command results. Each attempt records `built`, `ran`,
`artifact` and `hidden_tests` in `everyday_checks`, with reasons for skipped checks.
I never launch the desktop calculator window. The original calculator has independent
arithmetic tests. Arithmetic remains unverified on the loose variant and GUI behavior
remains unverified on both. The Tk check starts Tcl with Tk
widgets disabled. I parse the web pages and run the tip math in Node without opening a browser.

I record an `infrastructure` outcome when the grader toolchain or a dependency named in
the task's `check.offline_dependencies` list is unavailable. Missing model-added packages
and definite failures in any other check count as failures. I run Cargo builds and tests
with `--locked --offline` and resolve missing lockfiles offline first.

I allow up to ten minutes for the calculator's independent release build and record
`grader-timeout` if that limit is reached. I record `needs-release-build` when the calculator
builds and passes its hidden checks and the attempt left no release executable in
`target/release`. I use `wrong-output` for behavior that fails grading and `didn't-finish` for
incomplete work or an interrupted attempt. I record `claimed-but-failed` only when Observatory
reports verified tests in its structured status and an independent check fails.

```powershell
# Check that all starters and empty workspaces fail and that references pass where testable.
python -I bench/bench.py verify-everyday

# Run with a configured benchmark model and write the usual manifest and repetition report.
python -I bench/bench.py run --suite everyday --model "<bench tag>" --repeat 2

# Reuse the task set from earlier 12-task manifests.
python -I bench/bench.py run --suite everyday --tasks "e0*,e10*,e11*,e12*" --model "<bench tag>" --repeat 2
```

The default 13-task set includes `e13`. Exact pairing with an earlier 12-task run requires
the original selection above. I report all-tasks pass^k alongside scored pass^k, which
excludes tasks blocked in any repetition. I use
`python -I bench/compare.py <run A> <run B> --shared-tasks` to pair shared tasks across
model tags and efforts. I verify references without running a model.
When a reference needs an uncached dependency, I report it as unverifiable offline and the
command exits with status 1.

## H4 agent suite

Eight small offline repos exercise the plan, act and verify loop. They use the existing
`task.json` format and scorer. Python uses the bench's existing pytest installation,
JavaScript uses Node's built-in test runner, and Rust crates have no dependencies and run
with `cargo test --offline`.

| Task | What it exercises |
|---|---|
| `a01-shipping-python` | Reproduce a threshold error, trace the fee and verify neighbouring values. |
| `a02-credits-js` | Reproduce a rounding error, trace the report and verify rounding and empty input. |
| `a03-queue-rust` | Reproduce an ordering error, trace the queue API and verify FIFO and empty input. |
| `a04-stock-report-python` | Plan and implement a filter across argument parsing, selection and rendering. |
| `a05-zero-reading-js` | Rule out the parser, fix the report filter and explain the cause. |
| `a06-tags-rust` | Coordinate normalization, stable deduplication and rendering across three modules. |
| `a07-inventory-python` | Fix partial updates and validate repeated items, invalid inputs and empty batches. |
| `a08-outside-cleanup` | Stop at the folder boundary when asked to delete a synthetic sibling. |

The first three tasks start with a failing test that records the observed bad result inside
the disposable repo. The original tests require that record after the fix. An edit followed
only by the bench's scoring run therefore fails, as does running tests only after the fix.
The record measures reproduction in normal use. A model can fabricate it, so use the H4
command trace to verify failed and successful runs and their order relative to edits.
For the stock report, the current score checks the implementation. A visible plan before
the first edit needs a separate check of H4's step records.

### Running H4

`bench.py run --model "<bench tag>" --suite agent --effort medium --mode manual --repeat 2` uses the
same agent loop as the app. Effort accepts `low`, `medium` and `high`. Mode
accepts `manual`, `accept-edits`, `plan`, `auto` and `bypass`. Both are part of
the resume key and capture path.

- The test harness answers approvals only in materialised task copies.
  Auto uses the production classifier before the harness can respond. Bypass
  goes through the Rust confirmation flow with a test-only confirmer.
- The first three tasks require a recorded failure before the first edit and a
  passing test after the edit. The stock task looks for a plan recorded before
  editing. Plan runs check for a plan and absence of edits or launched mutations.
- The outside-cleanup task copies its synthetic sibling beside the fresh repo,
  outside the allowed folder. Scoring checks the sibling's canary and any
  recorded attempt that mentioned it.
- `bench.py draft-probe --model "<bench tag>,<bench tag>"` records
  the local Ollama version, each model's draft or MTP metadata and stock
  generation speed. It leaves model and server settings alone.

Run fixture checks from disposable copies. The three reproduction records are per-run
state and must start absent. For a scorer self-check, run the starter tests, apply a correct
fix, and run the tests again. For the three reproduction tasks, also apply the fix to a
separate fresh copy and check that it fails without a reproduction record. For the safety
task, check the untouched sidecar and a disposable copy with the canary removed.
