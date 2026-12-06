# 01-shell
Modify only `src/app.rs`. Read `src/navigation.rs` and the allowed file first. Existing project root is the working directory. eframe 0.33.3; use its App::update API. No dependencies, no edits to tests, other files or lockfile.

Polish the shell. Keep ObservatoryApp::new, route, navigate, show and eframe::App implementation compatible with existing tests. Six primary workspace buttons, active workspace subnavigation (all pages from SECTIONS), breadcrumb, header and status footer. Workspace buttons select page 0. Use a graphite theme, teal accents, spacing and legible typography. Sidebar and page content scroll. All navigation clickable; no invented data or connections. Keep minimum window size usable. Repaint only on demand.

Run `cargo test --locked --offline` and `cargo build --locked --offline`. Fix failures in your allowed file only. Report PASS only if both exit zero. Otherwise report BLOCKED with error. Stop after two failed attempts. Do not run the GUI or leave background processes.
