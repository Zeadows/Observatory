// Display rules for telemetry, mirroring observatory-core's `readings` module.
// Pure functions only, so they run under `node --test` with no browser or Tauri.

import { failedTo } from './errorfmt.js';

/** The Monitor's banner when the chart history cannot be read (it clears once it works again). */
export function historyErrorText(err) {
  return `${failedTo('load the chart history', err)} The cards above still show live values, and the charts try again every second.`;
}

/** Shown wherever a value is unavailable. Never show 0 for missing data. */
export const DASH = '—';

/** Measurements older than this are stale (same rule as readings::STALE_AFTER). */
export const STALE_AFTER_MS = 3000;

const BYTES_PER_GIB = 1024 ** 3;

const finite = (v) => typeof v === 'number' && Number.isFinite(v);

/** `42.5` → "42.5", missing → DASH. The unit is rendered separately. */
export function percentValue(p) {
  return finite(p) ? p.toFixed(1) : DASH;
}

/** Bytes → "16.0" GiB, missing → DASH. */
export function gibValue(bytes) {
  return finite(bytes) ? (bytes / BYTES_PER_GIB).toFixed(1) : DASH;
}

const SIZE_UNITS = ['KiB', 'MiB', 'GiB', 'TiB'];

// KiB as whole numbers; MiB and up with one decimal below 100 ("4.8 GiB", "39.1 MiB", "120 GiB").
const sizeNumber = (unit, v) => (unit === 0 || v >= 99.95 ? String(Math.round(v)) : v.toFixed(1));

/**
 * The one size formatter: every size the app shows (models, files, folders, VRAM) goes through
 * here, in binary units like the Monitor (1 KiB = 1,024 bytes; 1 GiB = 1,024³).
 * 512 → "512 bytes", 14_436 → "14 KiB", 5.2e9 → "4.8 GiB". Missing or negative → `missing`.
 */
export function bytesText(bytes, missing = DASH) {
  if (!finite(bytes) || bytes < 0) return missing;
  if (bytes < 1024) {
    const n = Math.round(bytes);
    return `${n} ${n === 1 ? 'byte' : 'bytes'}`;
  }
  let v = bytes / 1024;
  let unit = 0;
  // Step up when the rounded number would read 1024 or more ("1.0 MiB", never "1024 KiB").
  while (unit < SIZE_UNITS.length - 1 && Number(sizeNumber(unit, v)) >= 1024) {
    v /= 1024;
    unit += 1;
  }
  return `${sizeNumber(unit, v)} ${SIZE_UNITS[unit]}`;
}

/** RAM used as a percentage of total, or null if either is missing or invalid. */
export function memoryPercent(sample) {
  const used = sample?.memory_used_bytes;
  const total = sample?.memory_total_bytes;
  if (!finite(used) || !finite(total) || total <= 0 || used > total) return null;
  return (used / total) * 100;
}

/** 0–1 fill fraction for a percentage, or null when unavailable. */
export function fill(p) {
  return finite(p) ? Math.min(1, Math.max(0, p / 100)) : null;
}

/** Freshness of a sample: { state: 'none' | 'fresh' | 'stale', text }. */
export function freshness(sample) {
  const age = sample?.age_ms;
  if (!finite(age)) return { state: 'none', text: 'Waiting for the first measurement' };
  const secs = (age / 1000).toFixed(1);
  return age >= STALE_AFTER_MS
    ? { state: 'stale', text: `Stale · last update ${secs} s ago` }
    : { state: 'fresh', text: 'Live', age: `Newest reading ${secs} s ago` };
}

/**
 * Splits `[ageSecs, value|null]` pairs (oldest first) into drawable runs, breaking at missing
 * values and at gaps longer than `maxGapSecs` (same rule as history::segments).
 */
export function segments(points, maxGapSecs) {
  const runs = [];
  let current = [];
  for (const [age, value] of points) {
    if (!finite(value)) {
      if (current.length) runs.push(current);
      current = [];
      continue;
    }
    const last = current[current.length - 1];
    if (last && Math.abs(last[0] - age) > maxGapSecs) {
      runs.push(current);
      current = [];
    }
    current.push([age, value]);
  }
  if (current.length) runs.push(current);
  return runs;
}

/** Min / mean / max of the available values, or null. */
export function stats(points) {
  const values = points.map(([, v]) => v).filter(finite);
  if (!values.length) return null;
  const sum = values.reduce((a, b) => a + b, 0);
  return { min: Math.min(...values), mean: sum / values.length, max: Math.max(...values), samples: values.length };
}

/** "NVIDIA GeForce Example 100" → "Example 100"; keeps other names as they are. */
export function shortGpuName(name) {
  if (typeof name !== 'string' || !name.trim()) return null;
  return name.replace(/^NVIDIA\s+/i, '').replace(/^GeForce\s+/i, '').trim();
}

/** VRAM used as a percentage of total, or null (same rule as gpu::GpuReading::memory_percent). */
export function vramPercent(gpu) {
  return memoryPercent({ memory_used_bytes: gpu?.memory_used_bytes, memory_total_bytes: gpu?.memory_total_bytes });
}

/**
 * What the GPU and VRAM cards show for a `gpu` object from the core (see SampleDto.gpu).
 * Returns { available, gpuValue, gpuDetail, vramValue, vramDetail, title }.
 */
export function gpuView(gpu) {
  const state = gpu?.state ?? 'starting';
  if (state !== 'running') {
    const starting = state === 'starting';
    return {
      available: false,
      temperature: starting ? 'Waiting for a reading' : 'Not available',
      power: starting ? 'Waiting for a reading' : 'Not available',
      gpuValue: starting ? 'Starting…' : 'Unavailable',
      gpuDetail: starting ? 'Looking for an NVIDIA GPU' : (gpu?.reason || 'No GPU readings'),
      vramValue: DASH,
      // The VRAM card says why it is empty too (review 05 M4), not a bare dash.
      vramDetail: starting ? 'Looking for an NVIDIA GPU' : `No VRAM readings: ${gpu?.reason || 'no GPU found'}`,
      title: gpu?.reason ?? '',
    };
  }
  const name = shortGpuName(gpu.name) ?? 'GPU';
  const others = gpu.count > 1 ? ` (1 of ${gpu.count})` : '';
  return {
    available: true,
    gpuValue: percentValue(gpu.utilization_percent),
    gpuDetail: name + others,
    temperature: finite(gpu.temperature_c) ? Math.round(gpu.temperature_c) + ' °C' : 'Not available',
    power: finite(gpu.power_watts) ? Math.round(gpu.power_watts) + ' W' : 'Not available',
    vramValue: percentValue(vramPercent(gpu)),
    vramDetail: finite(gpu.memory_used_bytes) && finite(gpu.memory_total_bytes)
      ? `${gibValue(gpu.memory_used_bytes)} of ${gibValue(gpu.memory_total_bytes)} GiB`
      : DASH,
    title: gpu.name ?? '',
  };
}

/** 60 → "Last minute", 300 → "Last 5 minutes". */
export function windowLabel(secs) {
  const minutes = Math.round(secs / 60);
  return minutes === 1 ? 'Last minute' : `Last ${minutes} minutes`;
}
