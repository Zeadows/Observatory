// S10: the words of the Monitor strip (Chat page) and of the pop-out Monitor's summary line.
// Each part is { text, title, state }: `text` is short (the strip is one line), `title` says
// the whole thing (hover, and what a screen reader reads on demand), `state` is 'ok', 'wait',
// 'off' or 'stale' for the dot and the dimming. Pure: runs under `node --test`.

import { DASH, percentValue, gibValue, freshness, shortGpuName } from './format.js';
import { rate } from './chat/chatfmt.js';
import { vramText } from './pages/loadedfmt.js';
import { plainError } from './errorfmt.js';

const finite = (v) => typeof v === 'number' && Number.isFinite(v);

/** GPU use from a telemetry sample (SampleDto). */
export function gpuPart(sample) {
  const gpu = sample?.gpu;
  if (!sample || !gpu || gpu.state === 'starting') {
    return { text: 'GPU …', title: 'Looking for an NVIDIA GPU', state: 'wait' };
  }
  if (gpu.state !== 'running') {
    return { text: 'No GPU reading', title: gpu.reason || 'No GPU readings', state: 'off' };
  }
  const stale = freshness(sample).state === 'stale';
  const name = shortGpuName(gpu.name) ?? 'GPU';
  const pct = percentValue(gpu.utilization_percent);
  return {
    text: `GPU ${pct === DASH ? DASH : `${Math.round(gpu.utilization_percent)} %`}`,
    title: `${name}: ${pct === DASH ? 'use not reported' : `${pct} % busy`}${stale ? ' (reading is stale)' : ''}`,
    state: stale ? 'stale' : 'ok',
  };
}

/** VRAM used of total from a telemetry sample; null when there is no GPU reading (not shown). */
export function vramPart(sample) {
  const gpu = sample?.gpu;
  if (gpu?.state !== 'running') return null;
  const used = gpu.memory_used_bytes;
  const total = gpu.memory_total_bytes;
  if (!finite(used) || !finite(total) || total <= 0) {
    return { text: `VRAM ${DASH}`, title: 'Graphics memory not reported', state: 'off' };
  }
  const stale = freshness(sample).state === 'stale';
  return {
    text: `VRAM ${gibValue(used)} / ${gibValue(total)} GiB`,
    title: `Graphics memory: ${gibValue(used)} GiB used of ${gibValue(total)} GiB (${Math.round((used / total) * 100)} %)${stale ? ', reading is stale' : ''}`,
    state: stale ? 'stale' : 'ok',
  };
}

/**
 * The loaded models from the shared source's state ({ known, models, error }): the first name
 * and "+N" for the rest; the title lists each with where it sits.
 */
export function modelsPart(loaded) {
  if (!loaded?.known) return { text: 'Models …', title: 'Asking Ollama which models are loaded', state: 'wait' };
  if (loaded.error) {
    return {
      text: 'Ollama not answering',
      title: `Couldn't ask Ollama which models are loaded. ${plainError(loaded.error)} This checks again every 5 s.`,
      state: 'off',
    };
  }
  const models = Array.isArray(loaded.models) ? loaded.models : [];
  if (!models.length) {
    return { text: 'No model loaded', title: 'No models are loaded. Ollama loads one when it is sent a message.', state: 'off' };
  }
  const [first, ...rest] = models;
  const lines = models.map((m) => `${m.name}: ${vramText(m)}`);
  return {
    text: rest.length ? `${first.name} +${rest.length}` : first.name,
    title: `Loaded in Ollama now:\n${lines.join('\n')}`,
    state: 'ok',
  };
}

/** "3 min ago" from a time in ms. */
export function agoText(at, now = Date.now()) {
  if (!finite(at)) return '';
  const secs = Math.max(0, Math.round((now - at) / 1000));
  if (secs < 10) return 'just now';
  if (secs < 60) return `${secs} s ago`;
  const mins = Math.round(secs / 60);
  if (mins < 60) return `${mins} min ago`;
  return `${Math.round(mins / 60)} h ago`;
}

/** The generation speed (genspeed.js `current()`): live estimate, or the last reply's figure. */
export function speedPart(speed, now = Date.now()) {
  const r = speed ? rate(speed.tokensPerSec) : null;
  if (!r) {
    return { text: `${DASH} tok/s`, title: 'Generation speed: no reply written yet in this session', state: 'off' };
  }
  const model = speed.model ? ` (${speed.model})` : '';
  if (speed.live) {
    return {
      text: `≈ ${r}`,
      title: `Writing now${model}: about ${r}, counted from the pieces streamed so far. Ollama’s exact figure replaces it when the reply ends.`,
      state: 'ok',
    };
  }
  const how = speed.exact ? 'by Ollama’s count' : 'estimated (Ollama gave no figure)';
  return {
    text: `${r} last`,
    title: `Last reply${model}: ${r}, ${how}, ${agoText(speed.at, now)}.`,
    state: 'ok',
  };
}

/** The strip's accessible name: what it is, and that it doesn't speak by itself. */
export const STRIP_LABEL = 'Monitor strip: GPU, graphics memory, loaded models and generation speed';
