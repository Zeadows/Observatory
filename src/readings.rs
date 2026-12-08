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
