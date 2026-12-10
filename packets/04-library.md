# 04-library
Modify only `src/pages/library.rs`. Read `src/navigation.rs` and the allowed file first. Existing project root is the working directory. eframe 0.33.3; use its App::update API. No dependencies, no edits to tests, other files or lockfile.

Build rough screen layouts for Library and Systems. Use page.title and page.tools to organise registry lists, search/filter placeholders, detail panels and settings previews. Integrations display planned Ollama, ComfyUI, OpenCode/T3 and Prometheus adapters with status Not connected / not implemented. Permissions show read-only design intent. No network, file reads, service control or settings persistence. Keep show(ui, page) signature.

Run `cargo test --locked --offline` and `cargo build --locked --offline`. Fix failures in your allowed file only. Report PASS only if both exit zero. Otherwise report BLOCKED with error. Stop after two failed attempts. Do not run the GUI or leave background processes.
