// Preview-only stand-in for the Tauri bridge (see bundle.py). MODE: 'live' | 'empty' | 'nogpu'.
// Keep the shapes identical to SampleDto / HistoryDto in app/src-tauri/src/telemetry_bridge.rs.
(() => {
  const MODE = window.__MOCK_MODE__ || 'live';
  const GIB = 1024 ** 3, MIB = 1024 ** 2;
  const pts = (f) => MODE === 'empty' ? [] : Array.from({ length: 560 }, (_, i) => {
    const age = (559 - i) * 0.5 + 0.2;
    return [age, (age > 150 && age < 160) ? null : f(age)];
  });
  const gpu = MODE === 'nogpu'
    ? { state: 'unavailable', reason: 'nvidia-smi was not found. GPU telemetry needs an NVIDIA driver.', name: null, count: 0, source: 'nvidia-smi · NVML query loop (1 s)' }
    : { state: 'running', reason: null, name: 'NVIDIA GeForce RTX 3080', count: 1, utilization_percent: 64, memory_used_bytes: 7420 * MIB,
        memory_total_bytes: 10240 * MIB, temperature_c: 66.2, power_watts: 241.7, source: 'nvidia-smi · NVML query loop (1 s)' };
  const sample = () => ({ cpu_percent: 23.4, memory_used_bytes: 16.2 * GIB, memory_total_bytes: 31.9 * GIB, age_ms: 120,
    cpu_source: 'sysinfo 0.37 · Windows PDH (100 − % Idle Time)', memory_source: 'sysinfo 0.37 · GlobalMemoryStatusEx (total − available)', gpu });
  const none = () => [];
  window.__TAURI__ = {
    core: { invoke: async (cmd) => cmd === 'telemetry_snapshot' ? sample()
      : cmd === 'telemetry_history' ? { window_secs: 300,
          cpu: pts((a) => 20 + 12 * Math.sin(a / 9) + 6 * Math.sin(a / 2.3)),
          ram: pts((a) => 50.5 + 0.8 * Math.sin(a / 40)),
          gpu: MODE === 'nogpu' ? none() : pts((a) => a < 90 ? 60 + 25 * Math.abs(Math.sin(a / 5)) : 3),
          vram: MODE === 'nogpu' ? none() : pts((a) => a < 95 ? 72.5 : 17.6) } : null },
    event: { listen: async () => () => {} },
  };
})();
