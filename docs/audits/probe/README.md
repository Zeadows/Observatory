# Audit probe (historical evidence)

Throwaway crate used by the 2026-12-08 audit. Its `lib.rs` includes the project's
`src/*.rs` by absolute `#[path]`, so it compiled the *unmodified* pre-fix sources.
It targets the pre-fix API (`Sampler: Clone`, `app.telemetry`) and is expected to
stop compiling once stage 1 lands. The maintained equivalents are
`tests/regressions.rs` and `tests/telemetry_contract.rs`.
