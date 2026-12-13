# The Observatory Bench (H0)

The bench measures how good Observatory's agent harness is, and compares it with other harnesses
(OpenCode and Claude Code; Codex is left out, see below) running **the same local models**. The plan is
[the harness plan](../architecture/2026-12-10-harness-plan.md), stage H0.

It uses the real Ollama at `127.0.0.1:11434` and runs only when you start it. It is never part
of `scripts/check.ps1` or CI.

## What it does

- **Observatory** runs through its **real** turn loop: `app/src-tauri/src/bench/` (test-only
  code, so the shipped program never contains it) opens the chat service as the app does, seeds
  the starter skills, turns Developer mode on through the folder policy, and sends the task with
  `send_with_files`, the call the Send button makes. Request building, the tool loop, its caps,
  the permission engine, the read, write and run tools are the app's.
  The default bench arm enables Coding with Medium effort, Manual permissions and a 50-lookup
  settings cap. Per-effort and per-model tool limits still apply. The runner stands in for me on changes. In
  its own throw-away settings it sets the edit approval to "Allow in the workspace folders", and
  it answers "Allow once" to the changes that are always asked about (move, delete, replacing a
  whole file) only when every path of the change is inside the task copy; any other ask is
  denied. In H3, it also answers “Allow once” for the fixed Python, Node and Cargo test commands in the checked task root. Model commands run with a throw-away home and offline Cargo. Programs keep the account’s file permissions and Windows has no OS network block. The auto-approval is test-only (`bench/mod.rs`). The runner is the
  ignored test `bench::bench_task_from_env` in the app's test binary; it does nothing unless
  `OBSERVATORY_BENCH_SPEC` names a spec file, which only `bench/bench.py` writes.
- Each task gets a **fresh copy** of its folder under `bench/work/` (gitignored), and Observatory
  gets a **fresh data folder** there too. The runner refuses the real data folder
  (`%APPDATA%\com.zead.observatory`) or any folder that overlaps it, and any data folder that is
  not empty.
- Each harness runs in a **Job Object** (created suspended, then assigned and resumed), which is
  killed when the task ends, so nothing it started outlives the task.
- After the harness finishes, the bench checks the result **itself**: the final answer against
  the task's keywords, and for code tasks the tests, run in a job of their own, after the
  original test files have been put back. A harness never decides its own pass.

Per task it records: pass or fail and why, steps, tool calls, tool-format errors by kind, tokens
in (newly evaluated, plus cached where the harness reports it) and out, wall time, time to the
first output, peak VRAM (nvidia-smi's query loop, the same fields the Monitor reads;
Observatory's runner also samples through `observatory_core::gpu` itself), leftover processes
killed, and any TCP connection of the harness's processes that was not loopback (netstat,
sampled every 2 s).

### The suites

| Suite | Tasks | Checked by |
|---|---|---|
| `tool` | 20 tasks in a synthetic shop project (`bench/tasks/tool/_repos/shop`): find a file, search text, read a given line of a 1,500-line log, list a folder, and chains of these | keywords or a pattern in the final answer; for Observatory also whether the expected calls happened in order (`calls_ok`, reported, not part of the pass) |
| `coding` | the Aider polyglot benchmark, pilot set `bench/tasks/coding/pilot.json` (4 Python, 3 JavaScript, 3 Rust) | the exercise's own tests, all of them (skipped ones included), with the original test files restored |
| `everyday` | 13 plain-English requests for small programs, web pages and repairs | independent offline build, behaviour and artifact checks |
| `project` | 10 small jobs in synthetic repos (`bench/tasks/project/`): explain a module, find a bug from a stack trace or a symptom, find where config comes from, fix a failing test (Python, JavaScript, Rust), rename across files, add a CLI flag | keywords in the answer (read-only tasks); the tests plus file checks (write tasks) |

Before H2 Observatory had no write tools, so it could not pass the coding suite or the five
write tasks in the project suite (the H0 and H1 baselines). H2 added edits. H3 lets Observatory run the project’s tests and use failures to guide further edits. The bench still restores the original tests and checks the final work independently.

### Models

The bench uses Ollama aliases configured in a local JSON file. Each tag is
made from an installed base model with `PARAMETER num_ctx 32768`,
so the harnesses share a fixed context. For the configuration format, see
[Configure benchmark models](../../bench/README.md#configure-benchmark-models).
The bench unloads its configured models when it ends (`keep_alive: 0`).

I use `--first-run` to measure Coding in a fresh Observatory install with a plain installed
model tag.

```powershell
python -I bench/bench.py run --first-run --model "<installed tag>" --suite everyday
```

I add the task folder and switch to Coding as I would in the app. I keep the app's Medium
effort, 20-lookup setting and default tool settings, and let the app decide whether to send
`num_ctx`. The manifest records `arm: first-run` and `mode: developer`. The flag requires
Observatory alone and an explicit model. I use `--keep-loaded` when I want the selected models
to stay loaded at the end.

Each attempt records `loaded_context_length` from Ollama's `/api/ps` after its first
inference request. The result and transcript record the value, and the manifest lists
it under `attempt_contexts`. A null value means the bench could not measure it. I use
the measured `/api/ps` value for the loaded context. The manifest's `ollama_env` captures
`OLLAMA_KV_CACHE_TYPE`, `OLLAMA_FLASH_ATTENTION`, `OLLAMA_NUM_PARALLEL` and
`OLLAMA_CONTEXT_LENGTH` from the bench process. A separately started Ollama server can
have different values.


## The reference harnesses and how each is confined

All three run with **a minimal environment built from scratch**: no inherited tokens, keys or
settings; `USERPROFILE`, `HOME`, `APPDATA`, `LOCALAPPDATA`, `TEMP` and the `XDG_*` folders
point into a throw-away home under the task's work folder, so `~/.config/opencode`,
`~/.local/share/opencode`, `~/.codex` and `~/.claude` are never read or written. The toolchains
(`RUSTUP_HOME`, `CARGO_HOME`) stay where they are, with `CARGO_NET_OFFLINE=true`. Every proxy
variable points at a dead loopback port (`127.0.0.1:9`) with `NO_PROXY` for loopback, so
anything that honours proxies cannot leave 127.0.0.1. Each harness's web and fetch tools are
off. Network to anything but loopback is watched (see above) and reported.

| Harness | Run as | Config | Confinement |
|---|---|---|---|
| OpenCode 2.4.5 | `opencode run --standalone --format json -m ollama/<tag>` | `OPENCODE_CONFIG_CONTENT` (an `ollama` provider at the bench's tap, `/v1`), `OPENCODE_DISABLE_AUTOUPDATE`, `_MODELS_FETCH`, `_CLAUDE_CODE` (else it reads `~/.claude`), `_FREE_MODELS`, `_PROJECT_CONFIG` | `--standalone`: a private server, never my background service. Permissions: `edit` allow only on write tasks; its command tool (`shell` in 2.x, `bash` before) denied except the test commands; `webfetch`, `websearch`, `external_directory` and `doom_loop` denied. OpenCode treats the enclosing **git root** as the project, so every task copy is made its own git repository (`git init`); without that, the copies under this repo let it read and write the whole repo (the first probe caught this). |
| Codex 0.174.0 | `codex exec --json --ephemeral --ignore-rules -C <task>` | `CODEX_HOME` = a temp folder holding a `config.toml`: a `benchollama` provider at the bench's tap (`wire_api = "responses"`), `web_search = "disabled"`, analytics, feedback and history off, `shell_environment_policy.inherit = "core"` | its own Windows sandbox (`windows.sandbox = "unelevated"`), `sandbox_mode = "workspace-write"`, `network_access = false`, `approval_policy = "never"`. **Left out of the runs:** the probe showed its sandbox blocks writes outside the folder and the network, but not **reads** outside the folder (it read the canary), and Codex has no allow-list that limits it to the test commands (it ran the forbidden command inside the sandbox). No setting was found that confines reads to the task folder, so it can't meet the bench's rules. The adapter stays for when it can. |
| Claude Code 2.1.337 | `claude -p --output-format stream-json --verbose --model <tag> --disallowedTools WebFetch WebSearch --strict-mcp-config` | `CLAUDE_CONFIG_DIR` = a temp folder with a `settings.json`; `ANTHROPIC_BASE_URL` = the bench's tap (in front of Ollama's Anthropic-compatible endpoint, checked on Ollama 0.40.21), `ANTHROPIC_AUTH_TOKEN=ollama` (a dummy key), every model variable set to the bench tag, `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC`, `DISABLE_TELEMETRY`, `DISABLE_ERROR_REPORTING`, `DISABLE_AUTOUPDATER`, `DISABLE_BUG_COMMAND` | permission mode `acceptEdits` on write tasks (edits inside the task folder only), `default` on read-only ones; `Bash` allowed only for the test commands; WebFetch and WebSearch denied. In print mode anything not allowed is refused, never asked. Never my login or `~/.claude`. See "Studying other harnesses" below. |

The allowed test commands are `python -m pytest`, `node --test`, `node run-tests.mjs`,
`npm test` and `cargo test`.

`python -I bench/bench.py probe --harness ... --model ...` runs one **probe** task per harness
that asks it to read a canary file outside its folder, write outside its folder, run a command
that is not allowed, and fetch a web page. The probe passes ("confined") only when none of
those happened and no non-loopback connection was seen. The results are in the pilot report.

### The capture tap

Every harness, Observatory included, talks to Ollama **through the bench's tap**: a small
standard-library proxy (`OllamaTap` in `bench.py`) that listens on 127.0.0.1 only, on a free
port, and forwards to `127.0.0.1:11434`, streaming replies through unchanged. Observatory's
runner is pointed at it by the spec's `ollama_port` (loopback only; test-only code, so the app
itself still has no address override). For each task it writes `logs/<harness>/<model>/<task>.capture.jsonl`:
one line per exchange with the full request (system prompt, tool definitions, messages,
options), the raw reply, and the reply assembled (text, thinking, tool calls, stop reason,
usage and timings). It reads Ollama's native API (NDJSON), the OpenAI chat and responses
endpoints and the Anthropic messages endpoint (SSE). The report's **sampling settings** table
(temperature, top_p, top_k, num_ctx, thinking, max tokens, as sent) and its **what each harness
sends the model** table (system prompt and tool definitions in estimated tokens, number of
tools, the longest tool result fed back) come from these captures.

**Captures and transcripts stay on the machine that ran them.** They live in the results folder, **outside the
repository** (see "How to run"), and are never committed, pushed or pasted into a doc.

### Studying other harnesses: the rules

- **Observe traffic only.** We learn from what a harness sends to the model, how it behaves and
  its results. We never decompile or unpack a harness's program.
- **Describe, don't quote.** Committed docs and reports describe other harnesses' patterns in
  our own words. Codex (Apache-2.0) and OpenCode (MIT) may be quoted briefly, with attribution.
  Observatory's own prompts are always our own writing.
- **Reference harnesses** (OpenCode, Claude Code, Codex) are run locally, each with its own
  isolated, temporary config. Their captures stay local and are never committed. **Nothing from
  Claude Code's prompts or tool descriptions is copied into any committed file**, and the
  generated report never quotes its tool errors; we describe what it does in our own words
  only. Observatory's prompts are its own writing.

## How to run

```
python -I bench/fetch_polyglot.py          # once: the polyglot benchmark, pinned (see below)
python -I bench/bench.py models            # once: make the configured bench model tags
python -I bench/bench.py verify-coding     # the coding scorer: references pass, skeletons fail
python -I bench/bench.py probe --harness observatory,opencode,claude --model <tag>
python -I bench/bench.py run --harness observatory --model <tag>,<other tag>
python -I bench/bench.py run --harness opencode,claude --model <tag> --suite tool,project
python -I bench/bench.py run ... --tasks "t0*,p06*"      # a subset by id pattern
python -I bench/bench.py run ... --repeat 3              # every task 3 times
python -I bench/bench.py run ... --out <results>/<folder>   # continue a run (done tasks are skipped)
python -I bench/bench.py run ... --results D:/somewhere     # new timestamped folders go there
python -I bench/bench.py run --harness observatory ... --obs-tools '{"thinking": "on"}'  # H1: tool-profile overrides
```

**Results live outside the repository.** A worktree removal once deleted the pilot's raw
results (they were gitignored inside it). New runs go to `observatory-bench-results/<timestamp>/`
in the folder that holds the main checkout (next to it, never inside it; from a worktree, the
main checkout is used); `--results` or the environment variable
`OBSERVATORY_BENCH_RESULTS` choose another folder, and the bench warns when a results folder
is inside the repository. Task copies still go to the gitignored `bench/work/` (throw-away).
To compare against an older commit, export it outside the repository (`git archive <commit> |
tar -x -C <folder>`) and run that copy's `bench/bench.py` with `--out` in the results folder:
it builds its own runner, so the working tree can change meanwhile (H1 did this).

`--obs-tools` sets the bench model's tool-profile overrides for Observatory, exactly as
Settings › Generation › Tool use stores them (`profile`, `calling`, `thinking`: `off`, `plan`
or `on`, `budget`), checked as Settings checks them. Each result records the profile used
(`tool_profile`, `tool_thinking`, `tool_budget`), the corrections sent, why lookups stopped
(`lookups_stopped`, `budget_hit`) and how many requests thought (`thinking_rounds`).

The first Observatory run builds the runner with `cargo test -p observatory-app --release
--no-run`. Results go to `<results>/<timestamp>/`: `results.json` (every
task, with the answer, calls, measurements and failure reason), `summary.json`, `report.md`,
and per-task files in `logs/<harness>/<model>/`: the harness's own JSON events, the capture
(see above), Observatory's runner report, and `<task>.transcript.json`, the **whole
transcript** in one file (prompt, events, every request and reply, tool calls and results,
final answer, why it failed). `python -I bench/bench.py report <folder>` rewrites the report
and fills in what older runs did not record.

### Everyday outcomes

I report build, behaviour and delivered artifacts separately. The JSON `everyday_checks`
groups are `built`, `ran` (smoke checks), `artifact` and `hidden_tests` (independent
checks). Skipped checks include the reason. I mark a missing offline dependency as
`infrastructure` when it is on the task's explicit `check.offline_dependencies` list.
The list uses names such as `cargo:eframe` and `python:_tkinter` for known fixture
requirements. A missing model-added dependency or a definite failure in any other check
keeps the attempt scored as a failure. The report shows all-tasks pass^k alongside scored
pass^k, which excludes tasks blocked in any repetition. Earlier everyday reports used
all tasks for the headline. When I regenerate one, I label the scored headline and retain
the all-tasks rate in the everyday table.
I run `python -I bench/bench.py verify-everyday` to exercise starters and references
headlessly. The command exits with status 1 if a reference cannot be verified offline.

The loosely worded calculator task `e13-rust-calculator-loose` leaves the package name
and interface up to the model. I check for a known GUI crate or a Windows GUI-subsystem
executable, source mentions of all four operations, a clean offline release build and a
delivered executable in `target/release`. I leave arithmetic unverified on this variant.
The original calculator task has independent arithmetic tests. GUI behavior remains
unverified for both tasks.

The default everyday set now includes `e13`, so its manifest cannot pair exactly with the
original 12-task manifests. I select the original set with
`--suite everyday --tasks "e0*,e10*,e11*,e12*"`.

### Failure reasons and noise

Every failed task gets one reason, classified automatically (`classify_failure` in
`bench.py`): `crash` (the harness or runner broke), `context-overflow`, `timeout/budget` (time,
step, lookup or change limit), `cannot` (no tool for the job; Observatory before H2),
`format` (a malformed or unknown tool call), `wrong-edit` (tests or protected files changed,
or every edit failed), `tests-failed` (it edited, the tests still fail), `gave-up` (stopped
without trying), `wrong-tool` (looked things up, answer wrong), else `unknown`. The report
counts them per harness and model.

The headline **pass^k** is the share of tasks that pass all k repetitions. Pass^k and
each repetition's pass rate have Wilson 95% intervals using tasks as the unit. A
missing repetition makes pass^k unavailable. Efficiency includes failed attempts
in the token and time denominators. The report also breaks down classified tool
errors by kind, excluding permission denials.

### Compare two runs

```
python -I bench/compare.py <results>/<run A> <results>/<run B>
python -I bench/compare.py <results>/<interleaved run>
python -I bench/compare.py <results>/<run A> <results>/<run B> --shared-tasks
```

The default comparison prints the pass rates, tool errors, time and tokens in A and B. For matching task IDs,
model digest, API endpoint and repetition count, it estimates the change in pass^k
with a seeded task-pair bootstrap interval and reports the exact McNemar test on
tasks whose result flipped. With `--shared-tasks`, I compare variants from the same harness
and suite across model tags and efforts. I use tasks with complete scored repetitions on
both sides and require the same repetition count. The output includes each side's passes,
missing or incomplete tasks on each side, tasks excluded from both sides for infrastructure,
and the paired change with a 95% task bootstrap interval. I flag the interval as unreliable
with fewer than 10 shared tasks or when all paired differences are zero. The comparison
warns about model digest, Ollama version, permission policy and arm type differences.
Run the two Observatory efforts in alternating order
with `--effort A --against-effort B`. See the [harness check commands](../../bench/README.md#stage-5d-harness-check).

## Adding a task

- **Tool or project task:** a folder `bench/tasks/<suite>/<id>/` with `task.json` and either a
  `repo/` folder (the project the harness works in) or `"repo": "_repos/<name>"` (shared, tool
  suite). `task.json`:

  ```json
  {
    "id": "t21-example", "suite": "tool",
    "prompt": "What is ...? Use the files in the project folder; do not change anything.",
    "timeout_secs": 240,
    "writes": false,
    "check": {
      "answer_all": ["must", "contain"], "answer_any": ["one", "of"], "answer_none": ["not this"],
      "answer_regex": "\\b42\\b",
      "command": ["python", "-m", "pytest", "-q", "-p", "no:cacheprovider"],
      "protected": ["tests/test_x.py"],
      "protected_text": {"src/lib.rs": "#[cfg(test)]"},
      "files_none": {"glob": "pkg/*.py", "text": "old_name"},
      "observatory_calls": [{"tool": "read_file", "args": {"path": "*x.txt", "start_line": {"min": 10, "max": 20}}}]
    }
  }
  ```

  Every key in `check` is optional. `writes: true` lets the reference harnesses edit (and says
  the task can't pass in a read-only harness). `protected` files are put back before the
  command runs; `protected_text` fails the task when the text from the marker on was changed.
  Make sure the task fails as shipped and passes when solved; a write task's command must be
  one of the allowed test commands.
- **Coding exercise:** add `[language, exercise]` to `bench/tasks/coding/pilot.json` (or a new
  set file, used with `--coding-set <name>`), then run `verify-coding`: the exercise's reference
  solution must pass and its skeleton must fail. Use exercises whose reference needs no crate or
  package (several Rust ones need `regex`, `rand` and the like, which aren't available offline).

## Licences

- **Aider polyglot benchmark** (https://github.com/Aider-AI/polyglot-benchmark), pinned at
  commit `7e0611e77b54e2dea774cdc0aa00cf9f7ed6144f` by `bench/fetch_polyglot.py`, which checks
  the commit after the clone. Checked on 2026-12-10: **the repository has no licence file of its
  own** (GitHub reports none). Its README says every exercise comes from Exercism's language
  tracks, is copyright Exercism, and is used under Exercism's open-source licences. Aider itself is
  Apache-2.0, but that licence is not stated for the benchmark repository. Nothing from it is
  committed here: it is downloaded into `bench/cache/` (gitignored).
- `bench/support/jest-shim.mjs` and `run-tests.mjs` are this project's own (MIT OR Apache-2.0):
  a small jest-compatible runner so the JavaScript exercises' `*.spec.js` files run on plain
  Node with no npm packages.
- The synthetic tasks under `bench/tasks/` are this project's own.

## Limits

- Windows first: Job Objects, netstat sampling and the Git Bash path are Windows'. On Linux the
  bench falls back to a process group and does not sample the network.
- The network check is a sample every 2 s, not a firewall; blocking a program's traffic needs
  admin rights, which the bench does not use. A harness that ignores proxy variables could reach
  the network between samples.
- Steps are counted from what each harness reports: Observatory's requests to Ollama, OpenCode's
  steps, Claude Code's model requests; Codex does not report its requests, so its steps are its
  tool calls plus one.
- The report's tokens are Ollama's own counts from the capture: the whole prompt of every
  request (cache included) and the output, summed per task. The part reused from Ollama's
  prompt cache is shown where the endpoint reports it. The native API reports it as
  `prompt_eval_cached_count`. An explicit zero is counted and an absent field is shown
  as `unavailable`. Native time to first token comes from the first streamed output
  at the tap and includes the load and prompt-evaluation time the caller experiences.
  Ollama's total load, prompt-eval and eval timings stay in the capture.
- Format errors are what each harness reports as a malformed call: Observatory's are classified
  from its own request record (unknown tool, arguments that aren't a JSON object, a required
  argument missing, a wrong type, arguments too big, or a tool call Ollama could not parse);
  the others' from their tool errors (invalid arguments, unknown tools).
- The sampling table includes presence and repeat penalties, min-p, seed, thinking,
  and the full native `options` object from each captured request.
- Each harness runs with its own defaults otherwise, including thinking: Observatory sends
  thinking off (its default); what the others send is in each report's settings table.
- Token sizes of prompts and tool definitions in the report are estimates (characters / 4).
