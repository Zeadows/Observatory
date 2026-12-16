// Pure text helpers for Settings > Usage (no DOM), tested by tests/data.test.js. Shapes are
// those of usage_get in docs/architecture/2026-12-09-phase2c-chat-contract.md (section 2d-5).

import { formatBytes, formatInt } from './prefs.js';

/** Long totals: 1500 → "1.5 s", 75_000 → "1 min 15 s", 7_380_000 → "2 h 3 min". */
export function durationText(ms) {
  if (typeof ms !== 'number' || !Number.isFinite(ms) || ms < 0) return '–';
  const s = ms / 1000;
  if (s < 60) return `${s < 10 ? s.toFixed(1) : Math.round(s)} s`;
  const totalMin = Math.floor(s / 60);
  if (totalMin < 60) {
    const rest = Math.round(s - totalMin * 60);
    return rest ? `${totalMin} min ${rest} s` : `${totalMin} min`;
  }
  const h = Math.floor(totalMin / 60);
  const m = totalMin - h * 60;
  return m ? `${h} h ${m} min` : `${h} h`;
}

/** A folder's size line: "12 MB · 34 files", or why there is none. */
export function folderText(folder) {
  if (!folder) return 'unknown';
  if (!folder.exists) return 'Not there (nothing stored yet)';
  const files = `${formatInt(folder.files)} ${folder.files === 1 ? 'file' : 'files'}`;
  return `${formatBytes(folder.bytes)} · ${files}`;
}

/**
 * The folder holding a file, for "Open folder" next to a file's path:
 * "C:\data\settings.json" → "C:\data", "C:\settings.json" → "C:\". Null when there is none.
 */
export function parentFolder(path) {
  // Trailing separators dropped by hand (`/[\\/]+$/` is quadratic on a long inner run).
  const raw = String(path ?? '');
  let end = raw.length;
  while (end > 0 && (raw[end - 1] === '\\' || raw[end - 1] === '/')) end--;
  const p = raw.slice(0, end);
  const at = Math.max(p.lastIndexOf('\\'), p.lastIndexOf('/'));
  if (at < 0) return null;
  const parent = p.slice(0, at);
  return /^[A-Za-z]:$/.test(parent) ? `${parent}\\` : parent || null;
}

/** When the numbers were measured, and whether they came from the one-minute cache. */
export function measuredText(usage, now = Date.now()) {
  if (!usage?.measured_at) return '';
  const at = new Date(usage.measured_at);
  const time = Number.isNaN(at.getTime()) ? usage.measured_at : at.toLocaleTimeString('en-GB');
  const age = Math.max(0, Math.round(usage.age_seconds ?? (now - at.getTime()) / 1000));
  if (!usage.from_cache) return `Measured just now (${time}).`;
  return `Measured ${age < 5 ? 'a moment' : `${age} s`} ago (${time}). Results are kept for ${usage.cache_seconds ?? 60} s; Measure again reads the folders now.`;
}

/**
 * The rows of one model's totals (or the all-models totals), label → value. Tokens and times
 * add up every request a reply made (review M1), for every version kept.
 */
export function modelRows(m) {
  const plural = (n, one, many) => `${formatInt(n)} ${n === 1 ? one : many}`;
  const rows = [
    ['Replies saved', `${formatInt(m.replies)}${m.chats ? ` in ${plural(m.chats, 'chat', 'chats')}` : ''}`],
  ];
  if (m.stopped || m.failed) {
    const done = m.completed ?? m.replies - (m.stopped ?? 0) - (m.failed ?? 0);
    const parts = [`${formatInt(done)} finished`];
    if (m.stopped) parts.push(`${formatInt(m.stopped)} stopped`);
    if (m.failed) parts.push(`${formatInt(m.failed)} failed`);
    rows.push(['Outcome', parts.join(' · ')]);
  }
  if (m.requests && m.requests !== m.counted) rows.push(['Requests to Ollama', formatInt(m.requests)]);
  rows.push(
    ['Tokens read', formatInt(m.prompt_tokens)],
    ['Tokens written', formatInt(m.output_tokens)],
    ['Time writing', durationText(m.eval_ms)],
    ['Time in total', durationText(m.total_ms)],
    ['Average speed', m.tokens_per_sec ? `${m.tokens_per_sec} tokens a second` : '–'],
  );
  if (m.hidden) rows.push(['Earlier versions', `${plural(m.hidden, 'reply', 'replies')} not shown in the chat (kept by Regenerate or an edit), counted too`]);
  if (m.summaries) rows.push(['Summaries', `${plural(m.summaries, 'summary', 'summaries')} written to compact chats, counted too (summaries that failed or were removed are not)`]);
  if (m.legacy) rows.push(['Older replies', `${plural(m.legacy, 'reply', 'replies')} saved before every request was recorded: only the last request counts, so totals may be low`]);
  if (m.replies > m.counted) rows.push(['Not counted', `${plural(m.replies - m.counted, 'reply', 'replies')} without Ollama's counts`]);
  return rows;
}

/**
 * The line under "Tokens and time per model": where the numbers come from and, when some chat
 * files could not be read, that the totals are incomplete (review M2).
 */
export function repliesSourceText(r) {
  const files = (n, what) => `${formatInt(n)} ${what}${n === 1 ? ' file' : ' files'}`;
  const skipped = [];
  if (r.damaged_files) skipped.push(files(r.damaged_files, 'damaged'));
  if (r.too_large_files) skipped.push(files(r.too_large_files, 'oversized'));
  if (r.unreadable_files) skipped.push(files(r.unreadable_files, 'unreadable'));
  const read = `Added up from the counts Ollama sent for every request of every saved reply, including earlier versions, and for every compaction summary kept: ${files(r.chat_files, 'chat')} in ${r.folder}`;
  const tail = skipped.length ? `, ${skipped.join(', ')} skipped.` : '.';
  return r.complete === false ? `Incomplete. ${read}${tail}` : `${read}${tail}`;
}

/** "Since 14:02" for the side chat's in-memory counts. */
export function sinceText(iso) {
  const at = new Date(iso);
  return Number.isNaN(at.getTime()) ? '' : `since ${at.toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit' })}`;
}
