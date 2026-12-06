# 03-laboratory
Modify only `src/pages/laboratory.rs`. Read `src/navigation.rs` and the allowed file first. Existing project root is the working directory. eframe 0.33.3; use its App::update API. No dependencies, no edits to tests, other files or lockfile.

Build rough screen layouts for Laboratory and Workbench. Use page.title and page.tools. Experiments has design/queue/results sections, labs have inputs, trial and result areas; Evolution has candidate/validation areas. API, MCP, JSON and diagnostic tools have input/inspection/result areas. Every page displays its own heading and all listed tools. Planned actions disabled and labelled. No command execution, network or secrets. Keep show(ui, page) signature.

Run `cargo test --locked --offline` and `cargo build --locked --offline`. Fix failures in your allowed file only. Report PASS only if both exit zero. Otherwise report BLOCKED with error. Stop after two failed attempts. Do not run the GUI or leave background processes.
