//! UI-independent core of Observatory, used by the Tauri app (`app/src-tauri`). Its integration
//! tests are in `tests/` (moved from the retired egui crate in stage S7a, 2026-12-09).
//!
//! - [`telemetry`]: native CPU/RAM sampling on an owned background thread.
//! - [`gpu`]: read-only NVIDIA GPU readings from a supervised `nvidia-smi` loop.
//! - [`child`]: child processes that cannot outlive Observatory (Windows job object), and
//!   (S8a) a service with children of its own in a job of its own ([`child::spawn_tree`]).
//! - [`history`]: in-session ring buffer of samples and pure chart/summary helpers.
//! - [`readings`]: pure display rules for telemetry (freshness, units).
//! - [`signature`]: (S8b) Authenticode checks with a pinned publisher, for programs Observatory
//!   starts or runs.
//!
//! Nothing here depends on a GUI toolkit.

pub mod child;
pub mod gpu;
pub mod history;
pub mod random;
pub mod readings;
pub mod signature;
pub mod sysdirs;
pub mod telemetry;
