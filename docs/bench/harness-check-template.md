# Stage 5d harness check

Date and run IDs. Record the Observatory commit, Ollama version, 9B-class model
tag and digest, native API endpoint, permission mode, effort settings and seed.
Attach or identify the matching local manifests. Keep captures and transcripts local.

## Primary hypothesis

For the same model and native API, High effort lowers time to first token on
follow-up model requests within agent tasks, compared with Medium effort.
Use the counterbalanced Medium/High run and the tap's first streamed output.
Treat requests after the first request of a task as follow-ups. Compare
per-task mean follow-up time over the paired tasks that have a measured
follow-up in both arms. Record the number of eligible pairs and missing pairs.

## Coverage

| Suite | Planned distinct tasks | Task IDs from manifest | Completed attempts by effort and repetition |
|---|---:|---|---|
| Tool | 20 | | |
| Project | 10 | | |
| Agent | 8 | | |
| Coding, a 30-exercise subset | 30 | | |

Record the Polyglot pin and selected Python, JavaScript and Rust IDs, plus the
reference/stub verification outcome. Report the measured calibration, full
run, and interleaved A/B durations. Compare only groups with matching model
digest, native API endpoint, task IDs, and repetitions.

## Results

| Suite and effort | Pass^3 with Wilson 95% interval | Pass rate by repetition with Wilson 95% intervals | Tokens and seconds per pass | Native first token and follow-up first token | Cached prompt tokens |
|---|---|---|---|---|---|
| | | | | | |

Record High minus Medium for the primary timing outcome, with paired sample
size and missing timing counts. Include the paired change in pass^3 with its
seeded 95% bootstrap interval, gained and lost task IDs, and exact McNemar p-value.
Report cache counts as unavailable when absent. Include failed attempts in
time and token efficiency.

## Timeouts, crashes and tool errors

| Arm or effort | Repetition | Task ID | Timeout or crash | What the recorded failure showed |
|---|---:|---|---|---|
| | | | | |

List classified tool errors by kind and give permission denials separately
when they are relevant to interpretation. Record any incomplete repetition.
