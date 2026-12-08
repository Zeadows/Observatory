//! Unit tests for the pure display rules in `observatory::readings`.

use observatory::readings::{Freshness, STALE_AFTER};
use observatory::telemetry::Snapshot;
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
