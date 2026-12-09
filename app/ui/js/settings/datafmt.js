// Pure text helpers for Settings > Usage and Settings > Data (no DOM), tested by
// tests/data.test.js. Shapes are those of usage_get and import_preview / import_run in
// docs/architecture/2026-12-09-phase2c-chat-contract.md (sections 2d-5 and "Stage S3": the
// smart import's chat categories new / identical / appended / copies, and progress).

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

/** The rows of one model's totals (or the all-models totals), label → value. */
export function modelRows(m) {
  const rows = [
    ['Replies saved', `${formatInt(m.replies)}${m.chats ? ` in ${formatInt(m.chats)} ${m.chats === 1 ? 'chat' : 'chats'}` : ''}`],
    ['Tokens read', formatInt(m.prompt_tokens)],
    ['Tokens written', formatInt(m.output_tokens)],
    ['Time writing', durationText(m.eval_ms)],
    ['Time in total', durationText(m.total_ms)],
    ['Average speed', m.tokens_per_sec ? `${m.tokens_per_sec} tokens a second` : '–'],
  ];
  const odd = [];
  if (m.stopped) odd.push(`${formatInt(m.stopped)} stopped`);
  if (m.failed) odd.push(`${formatInt(m.failed)} failed`);
  if (m.replies > m.counted) odd.push(`${formatInt(m.replies - m.counted)} without Ollama's counts`);
  if (odd.length) rows.push(['Not counted', odd.join(' · ')]);
  return rows;
}

/** "Since 14:02" for the side chat's in-memory counts. */
export function sinceText(iso) {
  const at = new Date(iso);
  return Number.isNaN(at.getTime()) ? '' : `since ${at.toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit' })}`;
}

// ---- import from LOCAL -----------------------------------------------------------------

/**
 * S9: LOCAL is a Windows app, so on Linux the import shows only when a LOCAL data folder is
 * set (`localDataFolder` in settings.json, say from a Windows backup).
 */
export function localImportShown(linux, settings) {
  return !linux || (typeof settings?.localDataFolder === 'string' && settings.localDataFolder.trim() !== '');
}

/** What happens to one setting, in words. */
export const ACTION_TEXT = {
  same: 'Already the same',
  import: 'Will be copied from LOCAL',
  keep: 'Kept as it is here',
  'use-local': "Replaced by LOCAL's",
  skip: 'Skipped',
};
/** The same, after an import ran. */
export const ACTION_DONE = {
  same: 'Already the same',
  import: 'Copied from LOCAL',
  keep: 'Kept as it was here',
  'use-local': "Replaced by LOCAL's",
  skip: 'Skipped',
};

const plural = (n, one, many = `${one}s`) => `${formatInt(n)} ${n === 1 ? one : many}`;

/** The headline: what the run did or would do. */
export function reportHeadline(report) {
  const t = report.totals;
  const verb = report.dry_run ? 'would be imported' : 'imported';
  const parts = [`${formatInt(t.imported)} ${verb}`, `${formatInt(t.existing)} already here`];
  if (t.damaged) parts.push(`${formatInt(t.damaged)} damaged`);
  return parts.join(' · ');
}

/** A short line for one part (chats or attached files). */
export function partSummary(part, kind) {
  if (part.error) return `Couldn't be read: ${part.error}`;
  if (!part.found) return `None found (no ${kind === 'chats' ? 'chats' : 'uploads'} folder)`;
  if (kind === 'chats' && Array.isArray(part.new)) return chatSummary(part);
  const noun = kind === 'chats' ? 'chat' : 'file';
  const bits = [
    plural(part.imported.length, noun),
    `${formatInt(part.existing.length)} already here`,
  ];
  if (part.damaged.length) bits.push(`${formatInt(part.damaged.length)} damaged`);
  const unsent = part.unsent?.length ?? 0;
  const ignored = part.ignored?.length ?? 0;
  if (unsent) bits.push(`${formatInt(unsent)} never sent`);
  if (ignored) bits.push(`${formatInt(ignored)} other ${ignored === 1 ? 'item' : 'items'} ignored`);
  const copies = part.copies?.length ?? 0;
  if (copies) bits.push(`${plural(copies, 'copy', 'copies')} for separate chats`);
  return bits.join(' · ');
}

/** The chats part of a smart import (S3): what happened to each kind. */
function chatSummary(part) {
  const bits = [`${formatInt(part.new.length)} new`];
  if (part.appended.length) bits.push(`${formatInt(part.appended.length)} with newer messages`);
  if (part.copies.length) bits.push(`${plural(part.copies.length, 'separate copy', 'separate copies')}`);
  bits.push(`${formatInt(part.identical.length)} already here`);
  if (part.damaged.length) bits.push(`${formatInt(part.damaged.length)} damaged`);
  const ignored = part.ignored?.length ?? 0;
  if (ignored) bits.push(`${formatInt(ignored)} other ${ignored === 1 ? 'item' : 'items'} ignored`);
  if (part.notDone) bits.push(`${formatInt(part.notDone)} not imported`);
  return bits.join(' · ');
}

/** Every chat of a smart import with what happened to it (see partFiles). */
function chatFiles(part, dryRun) {
  const will = (now, later) => (dryRun ? later : now);
  const messages = (n) => plural(n, 'newer message');
  return [
    ...part.new.map((c) => ({ file: c.file, status: 'imported', reason: will('New: copied as it is', 'New: will be copied as it is') })),
    ...part.appended.map((c) => ({
      file: c.file,
      status: 'appended',
      reason: `${c.copy ? 'Imported before as a separate copy' : 'The chat here is the start of LOCAL’s'}: ${will(`${messages(c.messages)} added`, `${messages(c.messages)} will be added`)}`,
    })),
    ...part.copies.map((c) => ({
      file: c.file,
      status: 'copy',
      reason: `The chat here went another way: ${will('imported', 'will be imported')} as a separate chat, “${c.as}”`,
    })),
    ...part.identical.map((c) => ({ file: c.file, status: 'existing', reason: `${c.reason}: left alone` })),
    ...part.damaged.map((d) => ({ file: d.file, status: 'damaged', reason: `Not copied: ${d.reason}` })),
    ...(part.ignored ?? []).map((file) => ({ file, status: 'ignored', reason: "Not part of LOCAL's data: ignored" })),
  ];
}

/**
 * Every file of a part with what happened to it, for the full list:
 * [{ file, status: 'imported' | 'existing' | 'damaged' | 'unsent' | 'ignored', reason }].
 */
export function partFiles(part, dryRun) {
  if (!part?.found || part.error) return [];
  if (Array.isArray(part.new)) return chatFiles(part, dryRun);
  return [
    ...part.imported.map((file) => ({ file, status: 'imported', reason: dryRun ? 'Will be copied' : 'Copied' })),
    ...part.existing.map((file) => ({ file, status: 'existing', reason: 'Already here: left alone' })),
    ...part.damaged.map((d) => ({ file: d.file, status: 'damaged', reason: `Not copied: ${d.reason}` })),
    ...(part.unsent ?? []).map((file) => ({ file, status: 'unsent', reason: 'Never sent in a chat: not copied' })),
    ...(part.ignored ?? []).map((file) => ({ file, status: 'ignored', reason: "Not part of LOCAL's data: ignored" })),
  ];
}

/** The settings part's short line. */
export function settingsSummary(s, dryRun) {
  if (s.error) return `settings.json ${s.error}`;
  if (!s.found) return 'None found (no settings.json)';
  if (s.skipped) return `${s.skipped} Nothing in your settings changed.`;
  const moving = s.changes.filter((c) => c.action === 'import' || c.action === 'use-local').length;
  const conflicts = s.changes.filter((c) => c.action === 'keep' || c.action === 'use-local').length;
  const bits = [`${plural(moving, 'setting')} ${dryRun ? 'to change' : 'changed'}`];
  if (conflicts) bits.push(`${plural(conflicts, 'conflict')}`);
  const same = s.changes.filter((c) => c.action === 'same').length;
  if (same) bits.push(`${formatInt(same)} already the same`);
  return bits.join(' · ');
}

/** The settings rows: label, what happens, and both values. */
export function settingsRows(s, dryRun) {
  const words = dryRun ? ACTION_TEXT : ACTION_DONE;
  return (s?.changes ?? []).map((c) => ({
    label: c.label,
    action: c.action,
    text: words[c.action] ?? c.action,
    detail: c.detail,
    conflict: c.action === 'keep' || c.action === 'use-local',
  }));
}

/** Whether a dry run found anything an import would change. */
export function hasWork(report) {
  return report.totals.imported > 0;
}

/** The progress line while an import runs: "Backing up your data first…", "Chats: 3 of 12". */
export function progressText(ev) {
  if (!ev) return 'Working…';
  if (ev.phase === 'backup') return 'Backing up your data first…';
  if (ev.phase === 'settings') return 'Settings…';
  const what = ev.phase === 'uploads' ? 'Attached files' : 'Chats';
  return `${what}: ${formatInt(ev.done)} of ${formatInt(ev.total)}`;
}

/** What to add after an import: the automatic backup and whether it was cancelled. */
export function runNotes(report) {
  const notes = [];
  if (report.cancelled) {
    const n = report.chats?.notDone ?? 0;
    notes.push({ kind: 'warn', text: `The import was cancelled. Every chat imported so far is complete${n ? `; ${plural(n, 'chat was', 'chats were')} not imported` : ''}. Import again to bring in the rest.` });
  }
  if (report.chats?.error) notes.push({ kind: 'error', text: `The import stopped: ${report.chats.error}` });
  if (report.backup) notes.push({ kind: 'info', text: `Your data was backed up first, to ${report.backup} in the automatic backups folder.` });
  return notes;
}
