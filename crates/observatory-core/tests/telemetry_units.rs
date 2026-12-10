//! Measurement-unit and validation checks.
//!
//! On Windows the live sampler is compared with the operating system's own counters, read
//! directly through kernel32 (no sysinfo), so a unit or derivation error cannot hide behind
//! comparing sysinfo with itself (audit F9, F14).

use observatory_core::telemetry::{SAMPLE_INTERVAL, validated};

#[test]
fn sample_interval_respects_sysinfo_minimum() {
    assert!(SAMPLE_INTERVAL >= sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
    assert_eq!(SAMPLE_INTERVAL.as_millis(), 500);
}

#[test]
fn validation_rejects_impossible_readings() {
    let ok = validated(12.5, 8, 4, 16);
    assert_eq!(ok.cpu_percent, Some(12.5));
    assert_eq!(ok.memory_used_bytes, Some(4));
    assert_eq!(ok.memory_total_bytes, Some(16));
    assert_eq!(ok.sampled_at, None);

    for cpu in [f32::NAN, f32::INFINITY, -0.1, 100.1] {
        assert_eq!(validated(cpu, 8, 4, 16).cpu_percent, None, "cpu {cpu}");
    }
    assert_eq!(
        validated(50.0, 0, 4, 16).cpu_percent,
        None,
        "no CPUs detected"
    );
    for (used, total) in [(1, 0), (17, 16)] {
        let s = validated(50.0, 8, used, total);
        assert_eq!((s.memory_used_bytes, s.memory_total_bytes), (None, None));
    }
    assert_eq!(validated(0.0, 8, 0, 16).cpu_percent, Some(0.0));
    assert_eq!(validated(100.0, 8, 16, 16).memory_percent(), Some(100.0));
}

#[cfg(windows)]
mod windows_oracle {
    use observatory_core::telemetry::Sampler;
    use std::time::{Duration, Instant};

    #[repr(C)]
    #[derive(Default)]
    struct MemoryStatusEx {
        length: u32,
        memory_load: u32,
        total_phys: u64,
        avail_phys: u64,
        total_page_file: u64,
        avail_page_file: u64,
        total_virtual: u64,
        avail_virtual: u64,
        avail_extended_virtual: u64,
    }

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(buffer: *mut MemoryStatusEx) -> i32;
        fn GetSystemTimes(idle: *mut FileTime, kernel: *mut FileTime, user: *mut FileTime) -> i32;
    }

    fn os_memory() -> (u64, u64) {
        let mut status = MemoryStatusEx {
            length: std::mem::size_of::<MemoryStatusEx>() as u32,
            ..Default::default()
        };
        // SAFETY: `status` is a correctly sized, initialised MEMORYSTATUSEX.
        assert_ne!(unsafe { GlobalMemoryStatusEx(&mut status) }, 0);
        (status.total_phys, status.total_phys - status.avail_phys)
    }

    /// (idle, busy) CPU time in 100 ns units summed over all logical CPUs.
    fn os_cpu_times() -> (u64, u64) {
        let (mut idle, mut kernel, mut user) = Default::default();
        // SAFETY: three valid FILETIME out-pointers.
        assert_ne!(
            unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) },
            0
        );
        let v = |t: FileTime| (u64::from(t.high) << 32) | u64::from(t.low);
        // Kernel time includes idle time.
        (v(idle), v(kernel) + v(user) - v(idle))
    }

    fn wait_for_sample(sampler: &Sampler) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while sampler.snapshot().sampled_at.is_none() {
            assert!(Instant::now() < deadline, "no sample within 10 s");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn memory_is_reported_in_bytes_matching_the_os() {
        let sampler = Sampler::start();
        wait_for_sample(&sampler);
        let s = sampler.snapshot();
        let (os_total, os_used) = os_memory();
        assert_eq!(
            s.memory_total_bytes,
            Some(os_total),
            "total RAM differs from the OS"
        );
        let used = s.memory_used_bytes.unwrap();
        let tolerance = 1 << 30; // RAM in use can move between the two reads
        assert!(
            used.abs_diff(os_used) < tolerance,
            "used RAM {used} vs OS {os_used} bytes"
        );
        println!(
            "OS total {:.2} GiB, used {:.2} GiB; sampler used {:.2} GiB",
            os_total as f64 / (1u64 << 30) as f64,
            os_used as f64 / (1u64 << 30) as f64,
            used as f64 / (1u64 << 30) as f64
        );
    }

    #[test]
    fn cpu_percent_agrees_with_os_busy_time() {
        let sampler = Sampler::start();
        wait_for_sample(&sampler);
        let (idle0, busy0) = os_cpu_times();
        let mut readings = Vec::new();
        let mut last = sampler.snapshot().sampled_at;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(50));
            let s = sampler.snapshot();
            if s.sampled_at != last {
                last = s.sampled_at;
                readings.push(s.cpu_percent.expect("cpu reading") as f64);
            }
        }
        let (idle1, busy1) = os_cpu_times();
        let busy = (busy1 - busy0) as f64;
        let os_percent = 100.0 * busy / (busy + (idle1 - idle0) as f64);
        let sampler_percent = readings.iter().sum::<f64>() / readings.len() as f64;
        println!(
            "OS busy {os_percent:.1} %, sampler mean {sampler_percent:.1} % over {} samples",
            readings.len()
        );
        assert!(
            readings.len() >= 4,
            "only {} samples in 3 s",
            readings.len()
        );
        assert!(
            (os_percent - sampler_percent).abs() < 15.0,
            "sampler {sampler_percent:.1} % vs OS {os_percent:.1} %"
        );
    }
}
