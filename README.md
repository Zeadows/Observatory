# Observatory scaffold v0.0.1
This is a navigable design prototype, not a functional monitor. Every page uses the protected navigation catalogue. Real integrations and live data come later. No credentials, network calls, agents, model operations or service controls in this build.

Build: `cargo build --locked --offline`. Test: `cargo test --locked --offline`. Run: `cargo run --locked --offline`.

Manual acceptance: click every primary workspace and a representative selection of every subpage; check all subpages reachable, active page title correct, scroll/resize, 800x500 minimum, no fabricated readings or enabled unimplemented actions. Close normally. Headless smoke tests verify route resolution and that each screen produces drawing shapes; they do not prove click behaviour or visual quality.
