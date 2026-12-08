//! UI-independent core shared by every Observatory front end (the egui app and the Tauri app).
//!
//! - [`telemetry`]: native CPU/RAM sampling on an owned background thread.
//! - [`history`]: in-session ring buffer of samples and pure chart/summary helpers.
//! - [`readings`]: pure display rules for telemetry (freshness, units).
//!
//! Nothing here depends on a GUI toolkit.

pub mod history;
pub mod readings;
pub mod telemetry;
