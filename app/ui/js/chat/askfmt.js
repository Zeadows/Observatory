// Words for the "Ask before each lookup" card. Pure: runs under `node --test`.

import { TOOL_LABEL } from './toolfmt.js';

const ARG_LABEL = { path: 'Path', query: 'Text to find', pattern: 'File name pattern', max_results: 'At most' };

/** The tool's plain name ("Read file"). */
export function askToolLabel(tool) {
  return TOOL_LABEL[tool] || String(tool ?? 'Lookup');
}

/** The arguments as [label, value] rows, in the order the model sent them. */
export function askArgRows(args) {
  if (!args || typeof args !== 'object' || Array.isArray(args)) return [];
  return Object.entries(args).map(([k, v]) => [
    ARG_LABEL[k] || k,
    typeof v === 'string' ? v : JSON.stringify(v),
  ]);
}

/** Seconds left before no answer counts as Deny (never below 0). */
export function secondsLeft(askedAt, timeoutSecs, now = Date.now()) {
  const at = new Date(askedAt ?? '').getTime();
  const total = Number.isFinite(timeoutSecs) && timeoutSecs > 0 ? timeoutSecs : 300;
  if (!Number.isFinite(at)) return total;
  return Math.max(0, Math.round(total - (now - at) / 1000));
}

/** "Counts as Deny in 4:05". */
export function countdownText(secs) {
  if (secs <= 0) return 'Counting as Deny now…';
  const m = Math.floor(secs / 60);
  const s = String(secs % 60).padStart(2, '0');
  return `No answer counts as Deny in ${m}:${s}`;
}
