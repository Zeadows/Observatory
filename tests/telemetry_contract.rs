#[path = "../src/telemetry.rs"]
mod telemetry;

use telemetry::{Sampler, Snapshot};
use std::time::{Duration, Instant};

#[test]
fn unavailable_is_not_zero() {
    let s = Snapshot::default();

    assert!(s.cpu_percent.is_none());
    assert!(s.memory_percent().is_none());
    assert!(s.sampled_at.is_none());
}

#[test]
fn memory_calculation() {
    let s = Snapshot {
        memory_used_bytes: Some(8),
        memory_total_bytes: Some(32),
        ..Default::default()
    };

    assert_eq!(s.memory_percent(), Some(25.0));
}

#[test]
fn invalid_memory_is_rejected() {
    for (used, total) in [(1, 0), (33, 32)] {
        let s = Snapshot {
            memory_used_bytes: Some(used),
            memory_total_bytes: Some(total),
            ..Default::default()
        };

        assert!(s.memory_percent().is_none());
    }
}

#[test]
fn native_sampler_produces_fresh_measurements() {
    let sampler = Sampler::start();
    let deadline = Instant::now() + Duration::from_secs(10);

    let mut previous = None;

    loop {
        let s = sampler.snapshot();

        if let (Some(cpu), Some(used), Some(total), Some(at)) = (
            s.cpu_percent,
            s.memory_used_bytes,
            s.memory_total_bytes,
            s.sampled_at
        ) {
            assert!(cpu.is_finite());
            assert!((0.0..=100.0).contains(&cpu));
            assert!(total > 0);
            assert!(used <= total);
            assert!(at.elapsed() < Duration::from_secs(3));

            if let Some(first) = previous {
                if at > first {
                    return;
                }
            } else {
                previous = Some(at);
            }
        }

        assert!(Instant::now() < deadline,
            "Sampler did not produce successive valid measurements");

        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn native_memory_uses_correct_units() {
    let mut reference = sysinfo::System::new();
    reference.refresh_memory();

    let sampler = Sampler::start();
    let deadline = Instant::now() + Duration::from_secs(10);

    loop {
        if let Some(total) = sampler.snapshot().memory_total_bytes {
            assert_eq!(total, reference.total_memory());

            println!(
                "Detected RAM: {:.2} GiB",
                total as f64 / 1073741824.0
            );

            return;
        }

        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(100));
    }
}
