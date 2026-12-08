//! In-session metric history: a bounded ring buffer of [`Snapshot`]s recorded by the
//! sampler thread, plus pure helpers that turn it into chart series and summaries.
//!
//! Nothing here is saved to disk; history starts empty every time the app starts.
//! Everything is pure (the caller passes `now`), so every rule is unit-tested in
//! `tests/history.rs`.

use crate::telemetry::Snapshot;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// 15 minutes at the 500 ms sample interval; under 120 KB of memory.
pub const HISTORY_CAPACITY: usize = 15 * 60 * 2;

/// The most recent stamped snapshots, oldest first, never more than `capacity`.
#[derive(Clone, Debug)]
pub struct History {
    samples: VecDeque<Snapshot>,
    capacity: usize,
}

impl Default for History {
    fn default() -> Self {
        Self::with_capacity(HISTORY_CAPACITY)
    }
}

impl History {
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            samples: VecDeque::with_capacity(capacity),
            capacity,
        }
    }

    /// Appends `snapshot`, dropping the oldest when full. Snapshots that were never
    /// sampled (`sampled_at == None`) are ignored.
    pub fn push(&mut self, snapshot: Snapshot) {
        if snapshot.sampled_at.is_none() || self.capacity == 0 {
            return;
        }
        if self.samples.len() == self.capacity {
            self.samples.pop_front();
        }
        self.samples.push_back(snapshot);
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Oldest first.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Snapshot> {
        self.samples.iter()
    }

    /// One point per sample taken within `window` before `now`, oldest first. `value`
    /// extracts the metric; an unavailable reading stays in the series as `None` so charts
    /// can show the gap.
    pub fn series(
        &self,
        now: Instant,
        window: Duration,
        value: impl Fn(&Snapshot) -> Option<f64>,
    ) -> Vec<Point> {
        self.samples
            .iter()
            .filter_map(|s| {
                let age = now.saturating_duration_since(s.sampled_at?);
                (age <= window).then(|| Point {
                    age_secs: age.as_secs_f64(),
                    value: value(s),
                })
            })
            .collect()
    }
}

/// One chart point: how many seconds before "now" it was sampled, and its value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub age_secs: f64,
    pub value: Option<f64>,
}

/// Summary of the available values in a series.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stats {
    pub min: f64,
    pub mean: f64,
    pub max: f64,
    /// Number of available (non-`None`) values.
    pub samples: usize,
}

/// Min / mean / max of the available values, or `None` when there are none.
pub fn stats(points: &[Point]) -> Option<Stats> {
    let values = points
        .iter()
        .filter_map(|p| p.value.filter(|v| v.is_finite()));
    let (mut min, mut max, mut sum, mut samples) = (f64::INFINITY, f64::NEG_INFINITY, 0.0, 0);
    for v in values {
        min = min.min(v);
        max = max.max(v);
        sum += v;
        samples += 1;
    }
    (samples > 0).then(|| Stats {
        min,
        mean: sum / samples as f64,
        max,
        samples,
    })
}

/// Splits a series into continuous `(age_secs, value)` runs for drawing. A run ends at a
/// missing value or where consecutive samples are more than `max_gap_secs` apart, so a
/// chart never draws a line across time when nothing was measured.
pub fn segments(points: &[Point], max_gap_secs: f64) -> Vec<Vec<(f64, f64)>> {
    let mut runs: Vec<Vec<(f64, f64)>> = Vec::new();
    let mut current: Vec<(f64, f64)> = Vec::new();
    for p in points {
        match p.value.filter(|v| v.is_finite()) {
            Some(v) => {
                if let Some(&(last_age, _)) = current.last()
                    && (last_age - p.age_secs).abs() > max_gap_secs
                {
                    runs.push(std::mem::take(&mut current));
                }
                current.push((p.age_secs, v));
            }
            None => {
                if !current.is_empty() {
                    runs.push(std::mem::take(&mut current));
                }
            }
        }
    }
    if !current.is_empty() {
        runs.push(current);
    }
    runs
}
