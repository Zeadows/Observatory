use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread;
use std::time::{Duration, Instant};
use sysinfo::System;

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub cpu_percent: Option<f32>,
    pub memory_used_bytes: Option<u64>,
    pub memory_total_bytes: Option<u64>,
    pub sampled_at: Option<Instant>,
}

impl Snapshot {
    pub fn memory_percent(&self) -> Option<f64> {
        let used = self.memory_used_bytes?;
        let total = self.memory_total_bytes?;

        if total == 0 || used > total {
            return None;
        }

        Some(used as f64 / total as f64 * 100.0)
    }
}

pub struct Sampler {
    latest: Arc<Mutex<Snapshot>>,
    running: Arc<AtomicBool>,
}

impl Clone for Sampler {
    fn clone(&self) -> Self {
        let latest = Arc::clone(&self.latest);
        let running = Arc::clone(&self.running);
        
        // Cloned instances share the same underlying worker and state
        Self { latest, running }
    }
}

impl Sampler {
    pub fn start() -> Self {
        let latest = Arc::new(Mutex::new(Snapshot::default()));
        let running = Arc::new(AtomicBool::new(true));

        let shared = Arc::clone(&latest);
        let active = Arc::clone(&running);

        let worker = thread::spawn(move || {
            let mut system = System::new();

            let interval = Duration::from_millis(500)
                .max(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);

            system.refresh_cpu_usage();

            thread::park_timeout(interval);

            while active.load(Ordering::Acquire) {
                system.refresh_cpu_usage();
                system.refresh_memory();

                let cpu = system.global_cpu_usage();
                let used = system.used_memory();
                let total = system.total_memory();

                let valid_cpu = !system.cpus().is_empty()
                    && cpu.is_finite()
                    && (0.0..=100.0).contains(&cpu);

                let valid_memory = total > 0 && used <= total;

                let snapshot = Snapshot {
                    cpu_percent: valid_cpu.then_some(cpu),
                    memory_used_bytes: valid_memory.then_some(used),
                    memory_total_bytes: valid_memory.then_some(total),
                    sampled_at: Some(Instant::now()),
                };

                {
                    let mut guard = shared.lock().unwrap();
                    *guard = snapshot;
                }

                thread::park_timeout(interval);
            }
        });

        Self { latest, running }
    }

    pub fn snapshot(&self) -> Snapshot {
        self.latest.lock().unwrap().clone()
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Release);
        
        // Wake up the worker thread by unlocking briefly
        let _guard = self.latest.lock();
        
        // Sleep briefly to let the loop check the running flag before dropping guard
        std::thread::sleep(Duration::from_millis(1));
    }
}
