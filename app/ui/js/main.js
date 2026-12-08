// Monitor page. Live values arrive as `telemetry` events from the Rust core; the history
// chart is refreshed once a second with the `telemetry_history` command.

import {
  DASH, percentValue, gibValue, memoryPercent, fill, freshness, stats,
} from './format.js';
import { drawPercentChart } from './chart.js';

const tauri = window.__TAURI__;
const WINDOW_SECS = 300;
const MAX_GAP_SECS = 2; // 4 × the 500 ms sample interval
const HISTORY_REFRESH_MS = 1000;

const $ = (sel, root = document) => root.querySelector(sel);

/** Writes text only when it changed, so an idle page does no layout work. */
function setText(node, text) {
  if (node.textContent !== text) node.textContent = text;
}

function setCard(card, percent) {
  setText($('[data-value]', card), percentValue(percent));
  const f = fill(percent);
  // A transform animates on the compositor; animating width forced layout on every frame.
  const transform = `scaleX(${f === null ? 0 : f.toFixed(3)})`;
  const bar = $('[data-bar]', card);
  if (bar.style.transform !== transform) bar.style.transform = transform;
}

let lastSample = null;
let samplesReceived = 0;
let chartPoints = 0;
let reported = false;

function renderSample(sample) {
  lastSample = sample;
  const fresh = freshness(sample);
  const status = $('#status');
  if (status.dataset.state !== fresh.state) status.dataset.state = fresh.state;
  setText($('#status-text'), fresh.text);

  const cpu = $('#card-cpu');
  const ram = $('#card-ram');
  setCard(cpu, sample.cpu_percent);
  setCard(ram, memoryPercent(sample));
  setText($('[data-detail]', ram),
    sample.memory_used_bytes != null && sample.memory_total_bytes != null
      ? `${gibValue(sample.memory_used_bytes)} of ${gibValue(sample.memory_total_bytes)} GiB`
      : DASH);
  for (const card of [cpu, ram]) card.classList.toggle('stale', fresh.state === 'stale');
  setText($('#src-cpu'), sample.cpu_source);
  setText($('#src-ram'), sample.memory_source);
}

function renderHistory(history) {
  chartPoints = 0;
  for (const [id, points, series, name] of [
    ['#chart-cpu', history.cpu, 1, 'CPU usage, last 5 minutes'],
    ['#chart-ram', history.ram, 2, 'Memory usage, last 5 minutes'],
  ]) {
    const card = $(id);
    chartPoints += drawPercentChart($('[data-chart]', card), points, {
      windowSecs: history.window_secs,
      maxGapSecs: MAX_GAP_SECS,
      series,
      label: name,
    });
    const s = stats(points);
    setText($('[data-stats]', card), s
      ? `min ${percentValue(s.min)} · avg ${percentValue(s.mean)} · max ${percentValue(s.max)} %`
      : '');
  }
}

function showError(message) {
  const banner = $('#error');
  banner.textContent = message;
  banner.hidden = false;
}

async function refreshHistory() {
  try {
    renderHistory(await tauri.core.invoke('telemetry_history', { windowSecs: WINDOW_SECS }));
  } catch (err) {
    showError(`Could not load history: ${err}`);
  }
}

/** Reports what the page rendered; only acted on in the app's headless self-test mode. */
function maybeReport() {
  if (reported || samplesReceived < 3 || chartPoints < 2) return;
  reported = true;
  tauri.core.invoke('selftest_report', {
    report: {
      samples_received: samplesReceived,
      cpu_text: $('#card-cpu [data-value]').textContent,
      ram_text: $('#card-ram [data-detail]').textContent,
      chart_points: chartPoints,
    },
  }).catch(() => {});
}

async function start() {
  if (!tauri?.core) {
    showError('Observatory core is not connected. Open this page through the Observatory app.');
    return;
  }
  renderSample(await tauri.core.invoke('telemetry_snapshot'));
  await tauri.event.listen('telemetry', (event) => {
    samplesReceived += 1;
    renderSample(event.payload);
    maybeReport();
  });
  await refreshHistory();
  setInterval(async () => {
    await refreshHistory();
    // Age keeps growing between samples; re-render so a stalled sampler shows as stale.
    if (lastSample) renderSample({ ...lastSample, age_ms: (lastSample.age_ms ?? 0) + HISTORY_REFRESH_MS });
    maybeReport();
  }, HISTORY_REFRESH_MS);
}

start().catch((err) => showError(`Startup failed: ${err}`));
