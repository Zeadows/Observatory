# 02-observe
Modify only `src/pages/observe.rs`. Read `src/navigation.rs` and the allowed file first. Existing project root is the working directory. eframe 0.33.3; use its App::update API. No dependencies, no edits to tests, other files or lockfile.

Build rough screen layouts for Overview and Observe. Use page.title to specialise Mission Control, Hardware, Models, Agents, Creative, Timeline, Traces, History, Alerts and Recent Activity. Show all page.tools in a meaningful layout, with empty states, clearly labelled planned controls, metric slots and tables/graph placeholders as appropriate. No fake live data. No network. Keep show(ui, page) signature. Prefer simple shared helper functions within this file.

Run `cargo test --locked --offline` and `cargo build --locked --offline`. Fix failures in your allowed file only. Report PASS only if both exit zero. Otherwise report BLOCKED with error. Stop after two failed attempts. Do not run the GUI or leave background processes.
