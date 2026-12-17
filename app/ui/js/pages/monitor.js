// Monitor page. Live values arrive as `telemetry` events from the Rust core; the history
// charts are refreshed once a second with the `telemetry_history` command. Nothing is drawn
// while the page is not shown or the window is hidden; it catches up when it becomes visible.
// The topbar status (shell.setStatus) shows how fresh the readings are, on this page only.

import {
  DASH, percentValue, gibValue, memoryPercent, fill, freshness, stats, gpuView, vramPercent,
  windowLabel, historyErrorText,
} from '../format.js';
import { TimeChart } from '../chart.js';
import { setStatus } from '../shell.js';
import { $, setText } from '../dom.js';

const MAX_GAP_SECS = 2; // 4 × the 500 ms sample interval
const HISTORY_REFRESH_MS = 1000;
export const WINDOWS = [60, 300, 900];
const WINDOW_KEY = 'monitor.windowSecs';
const FIT_KEY = 'monitor.fitCharts';
const CHARTS = [
  // [card id, history key, series colour, accessible name]
  ['chart-cpu', 'cpu', 1, 'CPU usage'],
  ['chart-ram', 'ram', 2, 'Memory usage'],
  ['chart-gpu', 'gpu', 3, 'GPU usage'],
  ['chart-vram', 'vram', 4, 'VRAM usage'],
];

function setCard(card, percent, text = percentValue(percent)) {
  setText($('[data-value]', card), text);
  const f = fill(percent);
  // A transform animates on the compositor; animating width forced layout on every frame.
  const transform = `scaleX(${f === null ? 0 : f.toFixed(3)})`;
  const bar = $('[data-bar]', card);
  if (bar.style.transform !== transform) bar.style.transform = transform;
}

function savedFit() {
  try {
    const ids = JSON.parse(localStorage.getItem(FIT_KEY) ?? '[]');
    return new Set(Array.isArray(ids) ? ids : []);
  } catch {
    return new Set();
  }
}

function savedWindow() {
  try {
    const v = Number(localStorage.getItem(WINDOW_KEY));
    return WINDOWS.includes(v) ? v : 300;
  } catch {
    return 300;
  }
}

/**
 * Starts the Monitor page against the Tauri bridge. Returns
 * { setActive(bool), setWindow(secs), actions, selfTest } for the shell.
 */
export async function startMonitor(tauri, { onError, autoReport = true }) {
  const page = $('.page[data-page="monitor"]'); // not .content, which carries data-page too
  let active = false;
  let windowSecs = savedWindow();
  let lastSample = null;
  let samplesReceived = 0;
  let chartPoints = 0;
  let reported = false;
  let historyFailed = false;

  const visible = () => active && !document.hidden;

  // One crosshair for all four charts: hovering CPU at 14:32:05 shows that moment on RAM,
  // GPU and VRAM too. Pointer moves are coalesced to one update per frame.
  const charts = new Map();
  let pendingHover;
  let hoverFrame = 0;
  function onHover(age, source) {
    pendingHover = { age, source };
    if (hoverFrame) return;
    hoverFrame = requestAnimationFrame(() => {
      hoverFrame = 0;
      for (const chart of charts.values()) {
        chart.showHover(pendingHover.age, chart === pendingHover.source);
      }
    });
  }
  const fitIds = savedFit();
  for (const [id, , series, name] of CHARTS) {
    const card = $(`#${id}`);
    const chart = new TimeChart($('[data-chart]', card), { series, label: name, onHover });
    charts.set(id, chart);
    const button = $('.chart-fit', card);
    const applyFit = (on) => {
      chart.setFit(on);
      button.setAttribute('aria-pressed', String(on));
      button.title = on ? 'Show the full 0–100 % scale' : 'Zoom the scale to the readings';
    };
    applyFit(fitIds.has(id));
    button.addEventListener('click', () => {
      const on = !fitIds.has(id);
      if (on) fitIds.add(id); else fitIds.delete(id);
      try { localStorage.setItem(FIT_KEY, JSON.stringify([...fitIds])); } catch { /* preference only */ }
      applyFit(on);
    });
  }

  function renderStatus(sample) {
    const fresh = freshness(sample);
    const { age, ...status } = fresh;
    setStatus('monitor', { ...status, title: age ? `${age} (CPU, memory and GPU)` : 'How old the newest CPU, memory and GPU reading is' });
    return fresh;
  }

  function renderSample(sample) {
    const fresh = renderStatus(sample);
    if (!visible()) return;

    const cpu = $('#card-cpu');
    const ram = $('#card-ram');
    setCard(cpu, sample.cpu_percent);
    setCard(ram, memoryPercent(sample));
    setText($('[data-detail]', ram),
      sample.memory_used_bytes != null && sample.memory_total_bytes != null
        ? `${gibValue(sample.memory_used_bytes)} of ${gibValue(sample.memory_total_bytes)} GiB`
        : DASH);

    const gpuCard = $('#card-gpu');
    const vramCard = $('#card-vram');
    const g = gpuView(sample.gpu);
    setCard(gpuCard, g.available ? sample.gpu.utilization_percent : null, g.gpuValue);
    setCard(vramCard, g.available ? vramPercent(sample.gpu) : null, g.vramValue);
    setText($('[data-detail]', gpuCard), g.gpuDetail);
    setText($('#gpu-temperature'), g.temperature);
    setText($('#gpu-power'), g.power);
    setText($('[data-detail]', vramCard), g.vramDetail);
    for (const card of [gpuCard, vramCard]) {
      card.classList.toggle('na', !g.available);
      if (card.title !== g.title) card.title = g.title;
    }

    for (const card of [cpu, ram, gpuCard, vramCard]) {
      card.classList.toggle('stale', fresh.state === 'stale');
    }
    setText($('#src-cpu'), sample.cpu_source);
    setText($('#src-ram'), sample.memory_source);
    setText($('#src-gpu'), sample.gpu?.source ?? DASH);
  }

  function renderHistory(history) {
    chartPoints = 0;
    const gpuEmpty = lastSample?.gpu?.state === 'unavailable' ? 'No GPU readings' : undefined;
    for (const [id, key] of CHARTS) {
      const card = $(`#${id}`);
      const points = history[key];
      const drawn = charts.get(id).update({
        points,
        windowSecs: history.window_secs,
        maxGapSecs: MAX_GAP_SECS,
        emptyText: key === 'gpu' || key === 'vram' ? gpuEmpty : undefined,
      });
      chartPoints += drawn;
      // Nothing to zoom on an empty chart (review 05 M3): Fit waits for readings.
      const fit = $('.chart-fit', card);
      if (fit.disabled !== !drawn) {
        fit.disabled = !drawn;
        fit.title = drawn ? (fit.getAttribute('aria-pressed') === 'true' ? 'Show the full 0–100 % scale' : 'Zoom the scale to the readings') : 'Nothing to zoom yet: no readings in this window';
      }
      const s = stats(points);
      setText($('[data-stats]', card), s
        ? `min ${percentValue(s.min)} · avg ${percentValue(s.mean)} · max ${percentValue(s.max)} %`
        : '');
    }
  }

  async function refreshHistory() {
    if (!visible()) return;
    try {
      renderHistory(await tauri.core.invoke('telemetry_history', { windowSecs }));
      if (historyFailed) {
        historyFailed = false;
        onError(null); // it works again: the banner goes
      }
    } catch (err) {
      historyFailed = true;
      onError(historyErrorText(err));
    }
  }

  function renderWindowPicker() {
    setText($('#trend-title'), windowLabel(windowSecs));
    for (const button of page.querySelectorAll('[data-window]')) {
      button.setAttribute('aria-pressed', String(Number(button.dataset.window) === windowSecs));
    }
    for (const axis of page.querySelectorAll('[data-axis-start]')) {
      setText(axis, `−${windowSecs / 60} min`);
    }
  }

  function setWindow(secs) {
    if (!WINDOWS.includes(secs)) return;
    windowSecs = secs;
    try { localStorage.setItem(WINDOW_KEY, String(secs)); } catch { /* preference only */ }
    renderWindowPicker();
    refreshHistory();
  }

  /** Whether the page has rendered enough live data for the headless self-test to report. */
  function reportReady() {
    if (samplesReceived < 3 || chartPoints < 2) return false;
    // Give nvidia-smi a moment so the report shows the GPU result, not "Starting…".
    return !(lastSample?.gpu?.state === 'starting' && samplesReceived < 10);
  }

  /** What the Monitor shows, as the self-test report carries it. */
  function reportFields() {
    return {
      samples_received: samplesReceived,
      cpu_text: $('#card-cpu [data-value]').textContent,
      ram_text: $('#card-ram [data-detail]').textContent,
      gpu_text: `${$('#card-gpu [data-value]').textContent} · ${$('#card-gpu [data-detail]').textContent}`,
      vram_text: $('#card-vram [data-detail]').textContent,
      chart_points: chartPoints,
    };
  }

  /** Reports what the page rendered; only acted on in the app's headless self-test mode. */
  function maybeReport() {
    if (!autoReport || reported || !reportReady()) return;
    reported = true;
    tauri.core.invoke('selftest_report', { report: reportFields() }).catch(() => {});
  }

  page.querySelector('#window-picker').addEventListener('click', (event) => {
    const button = event.target.closest('[data-window]');
    if (button) setWindow(Number(button.dataset.window));
  });
  renderWindowPicker();

  lastSample = await tauri.core.invoke('telemetry_snapshot');
  renderSample(lastSample);
  await tauri.event.listen('telemetry', (event) => {
    samplesReceived += 1;
    lastSample = event.payload;
    renderSample(lastSample);
    if (visible()) maybeReport();
  });
  setInterval(async () => {
    // Age keeps growing between samples; re-render so a stalled sampler shows as stale.
    if (lastSample) {
      lastSample = { ...lastSample, age_ms: (lastSample.age_ms ?? 0) + HISTORY_REFRESH_MS };
      renderSample(lastSample);
    }
    await refreshHistory();
    if (visible()) maybeReport();
  }, HISTORY_REFRESH_MS);

  function catchUp() {
    if (!visible()) return;
    if (lastSample) renderSample(lastSample);
    refreshHistory();
  }
  document.addEventListener('visibilitychange', catchUp);

  return {
    /** For the chat self-test (js/selftest.js), which reports once, after its own steps. */
    selftest: { ready: reportReady, fields: reportFields },
    setActive(on) {
      active = on;
      catchUp();
    },
    actions: WINDOWS.map((secs) => ({
      id: `monitor:window:${secs}`,
      label: `Monitor: show ${windowLabel(secs).toLowerCase()}`,
      hint: 'Change the history window of the Monitor charts',
      route: 'monitor',
      run: () => setWindow(secs),
    })),
  };
}
