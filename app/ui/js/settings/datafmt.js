// Pure text helpers for Settings > Usage (no DOM), tested by tests/data.test.js. Shapes are
// those of usage_get in docs/architecture/2026-12-09-phase2c-chat-contract.md (section 2d-5).

import { formatBytes, formatInt } from './prefs.js';
import { isServerId } from '../chat/chatfmt.js';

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

const plural = (n, one, many) => `${formatInt(n)} ${n === 1 ? one : many}`;

/**
 * Review (2026-12-17): replies with no counts at all that may still have reached Ollama. Older
 * answers have no `unmeasured_replies`: every reply without counts is one then.
 */
const unmeasuredReplies = (m) => m.unmeasured_replies ?? Math.max(0, (m.replies ?? 0) - (m.counted ?? 0));

/**
 * Replies tried but never answered by Ollama: no counts came back, so there is nothing to add.
 * Not a gap in the totals, so it has its own wording (review 2026-12-17).
 */
export function unansweredText(m) {
  const n = m?.unanswered_replies ?? 0;
  return n ? `${plural(n, 'reply', 'replies')} got no answer from Ollama, so ${n === 1 ? 'it has' : 'they have'} no counts to add.` : '';
}

/** Whether some of these totals were not measured (so they are incomplete, not zero). */
export function isIncomplete(m) {
  return !!(m && (m.input_unmeasured || m.output_unmeasured || m.time_unmeasured || m.eval_unmeasured
    || m.speed_left_out || m.speed_approximate || unmeasuredReplies(m)));
}

/** F9: "Time writing" has its own coverage; older totals only know Ollama's total time. */
export const evalUnmeasured = (m) => m.eval_unmeasured ?? m.time_unmeasured;

/**
 * Final review F9: the speed, said as exactly as it was measured. Each request's output goes
 * with its own writing time; requests that sent no writing time are left out (and said), and
 * older replies whose requests can't be paired make it approximate.
 */
export function speedText(m) {
  if (!m?.tokens_per_sec) return m?.speed_left_out ? `– · ${plural(m.speed_left_out, 'request', 'requests')} sent no writing time` : '–';
  const parts = [`${m.speed_approximate ? 'about ' : ''}${m.tokens_per_sec} tokens a second`];
  if (m.speed_left_out) parts.push(`${plural(m.speed_left_out, 'request', 'requests')} without a writing time left out`);
  if (m.speed_approximate) parts.push(`approximate: ${plural(m.speed_approximate, 'older reply', 'older replies')} saved only totals for several requests`);
  return parts.join(' · ');
}

/** The table's speed cell: the number, marked when it is approximate or leaves requests out. */
export function speedCell(m) {
  if (!m?.tokens_per_sec) return '–';
  if (m.speed_approximate) return `~${m.tokens_per_sec}`;
  return cellText(`${m.tokens_per_sec}`, m.speed_left_out);
}

/** A total, with how many requests it leaves out: "4,500 · 1 request not measured". */
function measured(value, missing) {
  return missing ? `${value} · ${plural(missing, 'request', 'requests')} not measured` : value;
}

/** A table cell: the number, marked when it leaves something out. */
export function cellText(value, missing) {
  return missing ? `${value} (incomplete)` : value;
}

/**
 * The rows of one model's totals (or the all-models totals), label → value. Tokens and times
 * add up every request a reply made (review M1), for every version kept. A count that didn't
 * come back is "not measured", never zero, and input, output and time are each said apart.
 */
export function modelRows(m) {
  const server = isServerId(m.model);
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
  if (m.requests && m.requests !== m.counted) rows.push([`Requests to ${server ? 'your server' : 'Ollama'}`, formatInt(m.requests)]);
  rows.push(
    ['Tokens read', measured(formatInt(m.prompt_tokens), m.input_unmeasured)],
    ['Tokens written', measured(formatInt(m.output_tokens), m.output_unmeasured)],
    ['Time writing', measured(durationText(m.eval_ms), evalUnmeasured(m))],
    [server ? 'Time on your server' : 'Time in Ollama', measured(durationText(m.total_ms), m.time_unmeasured)],
  );
  // Separate from Ollama's own time: the whole reply, tools included. F9: it starts once the
  // model is chosen and the question saved, so it isn't called "Send to end".
  if (m.elapsed_replies) {
    const older = (m.replies ?? 0) - m.elapsed_replies;
    rows.push(['Reply time, tools included', older > 0
      ? `${durationText(m.elapsed_ms)} · ${plural(older, 'older reply', 'older replies')} not included`
      : durationText(m.elapsed_ms)]);
  }
  rows.push(['Average speed', speedText(m)]);
  if (m.hidden) rows.push(['Earlier versions', `${plural(m.hidden, 'reply', 'replies')} not shown in the chat (kept by Try again or an edit), counted too`]);
  if (m.summaries) rows.push(['Summaries', `${plural(m.summaries, 'summary', 'summaries')} written to compact chats, counted too (summaries that failed or were removed are not). Their tokens are counted; their times aren’t saved, so the times leave them out`]);
  if (m.legacy) rows.push(['Older replies', `${plural(m.legacy, 'reply', 'replies')} saved before every request was recorded: only the last request counts, so totals may be low`]);
  const unknown = unmeasuredReplies(m);
  if (unknown) rows.push(['Not counted', `${plural(unknown, 'reply', 'replies')} without ${server ? 'token' : "Ollama's"} counts`]);
  if (m.unanswered_replies) rows.push(['No answer', unansweredText(m)]);
  return rows;
}

/**
 * The line under "Tokens and time per model": where the numbers come from and, when some chat
 * files could not be read or some counts were not measured, that the totals are incomplete
 * (review M2, and 2026-12-17).
 */
export function repliesSourceText(r) {
  const files = (n, what) => `${formatInt(n)} ${what}${n === 1 ? ' file' : ' files'}`;
  const skipped = [];
  if (r.damaged_files) skipped.push(files(r.damaged_files, 'damaged'));
  if (r.too_large_files) skipped.push(files(r.too_large_files, 'oversized'));
  if (r.unreadable_files) skipped.push(files(r.unreadable_files, 'unreadable'));
  const read = `Added up from the counts that came back for every request that was answered, for every saved reply, including earlier versions, and for every compaction summary kept: ${files(r.chat_files, 'chat')} in ${r.folder}`;
  const tail = skipped.length ? `, ${skipped.join(', ')} skipped.` : '.';
  const unmeasured = isIncomplete(r.totals)
    ? ' Some requests came back without counts (often a stopped reply), so those totals are incomplete, not zero.'
    : '';
  const unanswered = unansweredText(r.totals);
  const extra = unanswered ? ` ${unanswered}` : '';
  return r.complete === false || unmeasured ? `Incomplete. ${read}${tail}${unmeasured}${extra}` : `${read}${tail}${extra}`;
}

/** "Since 14:02" for the side chat's in-memory counts. */
export function sinceText(iso) {
  const at = new Date(iso);
  return Number.isNaN(at.getTime()) ? '' : `since ${at.toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit' })}`;
}
