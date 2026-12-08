Connect the existing telemetry sampler to Observatory.

Allowed files:
src/main.rs
src/app.rs
src/pages/mod.rs
src/pages/observe.rs

Preserve all 49 routes, navigation, theme and existing tests.

Declare the telemetry module in main.rs.
Keep ObservatoryApp::new offline for headless tests.
Add a new_live constructor that starts one Sampler.
Use new_live in the actual desktop entry point.

Pass the latest Snapshot through pages::render
to observe::show.

Mission Control:
CPU and RAM cards with real percentages.
GPU and VRAM cards marked Not connected.

Hardware:
CPU usage, RAM used and total in GiB.
Readable progress bars and metric source labels.
Display unavailable values as a dash.
Display stale measurements as stale.
Use sampled_at to detect data older than 3 seconds.

Refresh the interface every 500ms in live mode.
Never block rendering or collect hardware in the UI.
Remove no-op refresh buttons from these two pages.
Keep other screens intact.

Run:
cargo test --locked --offline
cargo build --locked --offline

No dependencies, network requests, test changes
or GUI launches.

PASS only when both commands succeed.
