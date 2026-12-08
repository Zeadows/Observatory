Modify only src/app.rs.

Improve the existing working interface incrementally.
Read app.rs and navigation.rs first.

Preserve:
- ObservatoryApp::new, route, navigate and show.
- Existing pages::render(ui, self.route()).
- All routes and existing tests.
- eframe 0.33.3 App::update.

Implement:
- Six primary workspace buttons.
- Active workspace subnavigation.
- Header and breadcrumb.
- Graphite theme with teal accents.
- Larger readable typography and spacing.
- Scrollable sidebar and content.
- Footer showing scaffold mode.

Use existing working egui API patterns.
Do not invent APIs or page helper functions.
Consult installed egui 0.33.3 source when uncertain:
C:/Users/samue/.cargo/registry/src/

Use the installed Cargo executable:
C:/Users/samue/.cargo/bin/cargo.exe

Run cargo check during implementation.
Then run cargo test --locked --offline.
Then run cargo build --locked --offline.

PASS only if tests and build exit zero.
Otherwise report BLOCKED with actual errors.
Maximum two failed repair attempts.

No dependencies, new files, fake data, network
requests, test modifications or GUI launches.
