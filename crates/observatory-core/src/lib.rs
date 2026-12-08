//! UI-independent core shared by every Observatory front end (the egui app and the Tauri app).
//!
//! - [`telemetry`]: native CPU/RAM sampling on an owned background thread.
//! - [`gpu`]: read-only NVIDIA GPU readings from a supervised `nvidia-smi` loop.
//! - [`child`]: child processes that cannot outlive Observatory (Windows job object).
//! - [`history`]: in-session ring buffer of samples and pure chart/summary helpers.
//! - [`readings`]: pure display rules for telemetry (freshness, units).
//!
//! Nothing here depends on a GUI toolkit.

pub mod child;
pub mod gpu;
pub mod history;
pub mod readings;
pub mod telemetry;
