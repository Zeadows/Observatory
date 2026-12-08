// Preview-only stand-in for the Tauri bridge (see bundle.py).
// MODE: 'live' | 'empty' | 'nogpu', optionally with flags joined by '+':
//   '15'    open the Monitor on the 15-minute window (the mock session is 10 min old)
//   'fit'   zoom the CPU and Memory charts to their readings
//   'hover' put the pointer on the CPU chart and focus nothing (shows the shared crosshair)
// Keep the shapes identical to SampleDto / HistoryDto in app/src-tauri/src/telemetry_bridge.rs.
(() => {
  const [MODE, ...FLAGS] = (window.__MOCK_MODE__ || 'live').split('+');
  const GIB = 1024 ** 3, MIB = 1024 ** 2;
  const SESSION_SECS = 600;
  try {
    localStorage.setItem('monitor.windowSecs', FLAGS.includes('15') ? '900' : '300');
    localStorage.setItem('monitor.fitCharts', JSON.stringify(FLAGS.includes('fit') ? ['chart-cpu', 'chart-ram'] : []));
  } catch { /* preview only */ }
  // Deterministic jitter so renders are repeatable.
  const noise = (a) => Math.sin(a * 12.9898) * 43758.5453 % 1;
  const pts = (windowSecs, f) => {
    if (MODE === 'empty') return [];
    const n = Math.min(windowSecs, SESSION_SECS) * 2;
    return Array.from({ length: n }, (_, i) => {
      const age = (n - 1 - i) * 0.5 + 0.2;
      return [age, (age > 150 && age < 160) ? null : Math.max(0, Math.min(100, f(age)))];
    });
  };
  const gpu = MODE === 'nogpu'
    ? { state: 'unavailable', reason: 'nvidia-smi was not found. GPU telemetry needs an NVIDIA driver.', name: null, count: 0, source: 'nvidia-smi · NVML query loop (1 s)' }
    : { state: 'running', reason: null, name: 'NVIDIA GeForce RTX 3080', count: 1, utilization_percent: 64, memory_used_bytes: 7420 * MIB,
        memory_total_bytes: 10240 * MIB, temperature_c: 66.2, power_watts: 241.7, source: 'nvidia-smi · NVML query loop (1 s)' };
  const sample = () => ({ cpu_percent: 23.4, memory_used_bytes: 16.2 * GIB, memory_total_bytes: 31.9 * GIB, age_ms: 120,
    cpu_source: 'sysinfo 0.37 · Windows PDH (100 − % Idle Time)', memory_source: 'sysinfo 0.37 · GlobalMemoryStatusEx (total − available)', gpu });
  const history = (w) => ({ window_secs: w,
    cpu: pts(w, (a) => 18 + 8 * Math.sin(a / 40) + 10 * noise(a) + (a > 300 && a < 306 ? 55 : 0)),
    ram: pts(w, (a) => 50.5 + 0.8 * Math.sin(a / 80) + 0.15 * noise(a)),
    gpu: MODE === 'nogpu' ? [] : pts(w, (a) => a < 90 ? 55 + 30 * Math.abs(Math.sin(a / 5)) + 8 * noise(a) : 3 + 2 * noise(a)),
    vram: MODE === 'nogpu' ? [] : pts(w, (a) => a < 95 ? 72.5 : 17.6) });
  window.__TAURI__ = {
    core: { invoke: async (cmd, args) => cmd === 'telemetry_snapshot' ? sample()
      : cmd === 'telemetry_history' ? history(args?.windowSecs ?? 300) : null },
    event: { listen: async () => () => {} },
  };
  if (FLAGS.includes('hover')) {
    // After the first history render, point at ~38 % across the CPU chart.
    setTimeout(() => {
      const svg = document.querySelector('#chart-cpu svg');
      if (!svg) return;
      const r = svg.getBoundingClientRect();
      svg.dispatchEvent(new PointerEvent('pointermove', { clientX: r.left + r.width * 0.38, clientY: r.top + 40, bubbles: true }));
    }, 30);
  }
})();
