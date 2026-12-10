//! Unit tests for the pure display rules in `observatory_core::readings`.

use observatory_core::readings::{Freshness, STALE_AFTER};
use observatory_core::telemetry::Snapshot;
use std::time::{Duration, Instant};

fn sampled(age: Duration, now: Instant) -> Snapshot {
    Snapshot {
        sampled_at: Some(now - age),
        ..Default::default()
    }
}

#[test]
fn freshness_classification() {
    let now = Instant::now() + Duration::from_secs(60); // room to subtract ages safely
    assert_eq!(Freshness::of(&Snapshot::default(), now), Freshness::NoData);
    let young = Duration::from_millis(400);
    assert_eq!(
        Freshness::of(&sampled(young, now), now),
        Freshness::Fresh(young)
    );
    let edge = STALE_AFTER - Duration::from_millis(1);
    assert!(!Freshness::of(&sampled(edge, now), now).is_stale());
    assert!(Freshness::of(&sampled(STALE_AFTER, now), now).is_stale());
    assert_eq!(STALE_AFTER, Duration::from_secs(3));
}

#[test]
fn a_sample_from_the_future_counts_as_zero_age() {
    let now = Instant::now();
    let future = Snapshot {
        sampled_at: Some(now + Duration::from_secs(1)),
        ..Default::default()
    };
    assert_eq!(
        Freshness::of(&future, now),
        Freshness::Fresh(Duration::ZERO)
    );
}

#[test]
fn freshness_descriptions() {
    assert_eq!(Freshness::NoData.describe(), "no measurements yet");
    assert_eq!(
        Freshness::Fresh(Duration::from_millis(440)).describe(),
        "updated 0.4 s ago"
    );
    assert_eq!(
        Freshness::Stale(Duration::from_millis(5250)).describe(),
        "Stale: last update 5.2 s ago"
    );
}

use observatory_core::readings::{
    BYTES_PER_GIB, DASH, cpu_percent, fill_fraction, format_gib, format_memory_usage,
    format_percent,
};

#[test]
fn percent_formatting() {
    assert_eq!(format_percent(Some(42.5)), "42.5 %");
    assert_eq!(format_percent(Some(0.0)), "0.0 %");
    assert_eq!(format_percent(Some(99.96)), "100.0 %");
    assert_eq!(format_percent(None), DASH);
    assert_eq!(format_percent(Some(f64::NAN)), DASH);
}

#[test]
fn gib_uses_binary_units() {
    assert_eq!(BYTES_PER_GIB, 1_073_741_824);
    assert_eq!(format_gib(Some(16 * BYTES_PER_GIB)), "16.0 GiB");
    // 1 GB (decimal) is only 0.93 GiB: a GB/GiB mix-up would show 1.0 here.
    assert_eq!(format_gib(Some(1_000_000_000)), "0.9 GiB");
    // A total just below 16 GiB rounds to one decimal place.
    assert_eq!(
        format_gib(Some(15 * BYTES_PER_GIB + 950_000_000)),
        "15.9 GiB"
    );
    assert_eq!(format_gib(Some(0)), "0.0 GiB");
    assert_eq!(format_gib(None), DASH);
}

#[test]
fn memory_usage_and_cpu_helpers() {
    let s = Snapshot {
        cpu_percent: Some(42.5),
        memory_used_bytes: Some(16 * BYTES_PER_GIB),
        memory_total_bytes: Some(64 * BYTES_PER_GIB),
        sampled_at: None,
        gpu: None,
    };
    assert_eq!(format_memory_usage(&s), "16.0 GiB of 64.0 GiB");
    assert_eq!(format_percent(s.memory_percent()), "25.0 %");
    assert_eq!(cpu_percent(&s), Some(42.5));
    let missing_total = Snapshot {
        memory_total_bytes: None,
        ..s
    };
    assert_eq!(format_memory_usage(&missing_total), DASH);
    assert_eq!(cpu_percent(&Snapshot::default()), None);
}

#[test]
fn progress_fill_is_clamped_and_optional() {
    assert_eq!(fill_fraction(Some(25.0)), Some(0.25));
    assert_eq!(fill_fraction(Some(150.0)), Some(1.0));
    assert_eq!(fill_fraction(Some(-5.0)), Some(0.0));
    assert_eq!(fill_fraction(None), None);
    assert_eq!(fill_fraction(Some(f64::NAN)), None);
}
