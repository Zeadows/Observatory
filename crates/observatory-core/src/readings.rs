//! Display-ready interpretation of telemetry [`Snapshot`]s: freshness and units.
//!
//! Pure functions only (no egui, no clocks of its own), so every rule here is unit-tested in
//! `tests/readings.rs`. Pages and the footer must format telemetry through this module
//! instead of writing their own `format!` calls, so units stay consistent everywhere.

use crate::telemetry::Snapshot;
use std::time::{Duration, Instant};

/// Measurements older than this are shown as stale.
pub const STALE_AFTER: Duration = Duration::from_secs(3);

/// How old a snapshot is, relative to a given instant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Freshness {
    /// Nothing has been sampled yet (or telemetry is off).
    NoData,
    /// Younger than [`STALE_AFTER`]; carries the age.
    Fresh(Duration),
    /// At least [`STALE_AFTER`] old; carries the age.
    Stale(Duration),
}

impl Freshness {
    /// Classifies `snapshot` as seen at `now`.
    pub fn of(snapshot: &Snapshot, now: Instant) -> Self {
        match snapshot.sampled_at {
            None => Self::NoData,
            Some(at) => {
                let age = now.saturating_duration_since(at);
                if age >= STALE_AFTER {
                    Self::Stale(age)
                } else {
                    Self::Fresh(age)
                }
            }
        }
    }

    /// Short status text, e.g. `updated 0.4 s ago` or `Stale: last update 5.2 s ago`.
    pub fn describe(self) -> String {
        match self {
            Self::NoData => "no measurements yet".to_owned(),
            Self::Fresh(age) => format!("updated {:.1} s ago", age.as_secs_f64()),
            Self::Stale(age) => format!("Stale: last update {:.1} s ago", age.as_secs_f64()),
        }
    }

    /// Whether the values should be visually marked as out of date.
    pub fn is_stale(self) -> bool {
        matches!(self, Self::Stale(_))
    }
}

/// Shown wherever a value is unavailable. Never show `0` for missing data.
pub const DASH: &str = "—";

/// Bytes in one GiB (binary, 1024³). Labels must say "GiB", not "GB".
pub const BYTES_PER_GIB: u64 = 1024 * 1024 * 1024;

/// `42.5 %`, or [`DASH`] when unavailable.
pub fn format_percent(percent: Option<f64>) -> String {
    match percent {
        Some(p) if p.is_finite() => format!("{p:.1} %"),
        _ => DASH.to_owned(),
    }
}

/// `16.0 GiB`, or [`DASH`] when unavailable.
pub fn format_gib(bytes: Option<u64>) -> String {
    match bytes {
        Some(b) => format!("{:.1} GiB", b as f64 / BYTES_PER_GIB as f64),
        None => DASH.to_owned(),
    }
}

/// `16.0 GiB of 64.0 GiB`, or [`DASH`] when either value is unavailable.
pub fn format_memory_usage(snapshot: &Snapshot) -> String {
    match (snapshot.memory_used_bytes, snapshot.memory_total_bytes) {
        (Some(used), Some(total)) => {
            format!("{} of {}", format_gib(Some(used)), format_gib(Some(total)))
        }
        _ => DASH.to_owned(),
    }
}

/// CPU usage as a percentage, widened for display.
pub fn cpu_percent(snapshot: &Snapshot) -> Option<f64> {
    snapshot.cpu_percent.map(f64::from)
}

/// A 0–1 progress-bar fill for a percentage, or `None` when unavailable.
pub fn fill_fraction(percent: Option<f64>) -> Option<f32> {
    percent
        .filter(|p| p.is_finite())
        .map(|p| (p / 100.0).clamp(0.0, 1.0) as f32)
}
