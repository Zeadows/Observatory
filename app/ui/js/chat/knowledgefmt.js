// S16: the words for knowledge collections: the Library page, the message box's Knowledge chip,
// "Knowledge used" under a reply and its part of "What was sent". Pure: no DOM, so it runs under
// `node --test`. Shapes are those of the contract doc, section "Stage S16".

import { formatBytes, formatInt } from '../settings/prefs.js';

export const plural = (n, one, many = `${one}s`) => `${formatInt(n)} ${n === 1 ? one : many}`;

/** The limits: [key, title, help, default, lowest, highest] (Rust: knowledge/limits.rs). */
export const LIMITS = [
  ['fileMib', 'Biggest file (MiB)', 'A bigger file is reported and not read.', 20, 1, 100],
  ['files', 'Files in a collection', 'Files over this are left out, and the collection says so.', 2000, 1, 10000],
  ['passages', 'Passages in a collection', 'A passage is about 1,000 characters.', 10000, 100, 50000],
  ['answerTokens', 'Tokens for each answer', 'The most tokens of passages sent with one question. Less is sent when the chat is nearly full.', 1500, 300, 6000],
];

/** A download size I can state before asking (Ollama's library lists it). Others: unknown. */
export const EMBEDDING_BYTES = { 'nomic-embed-text': 274_000_000 };

export const isRemoteModel = (name) => String(name ?? '').startsWith('@remote:');

// ---- the Library page --------------------------------------------------------------------

/** Under a collection's name: "3 sources · 41 files · 612 passages · 3.1 MB". */
export function collectionLine(c) {
  if (c.state !== 'ok') return c.reason ?? 'It can’t be read.';
  if (!c.sources) return 'Empty. Add files or a folder.';
  const bits = [plural(c.files, 'file'), plural(c.passages, 'passage'), `${formatBytes(c.bytes ?? 0)} on disk`];
  if (c.failed) bits.push(`${formatInt(c.failed)} failed`);
  return bits.join(' · ');
}

const FILE_ORDER = { failed: 0, missing: 1, changed: 2, noText: 3, indexed: 4 };

/** One file's state: { state, label, detail, tone }. A failure is said before a disk change. */
export function fileState(f) {
  if (f.state === 'failed') return { state: 'failed', label: 'Failed', detail: f.reason ?? 'It could not be read.', tone: 'bad' };
  if (f.disk === 'missing') return { state: 'missing', label: 'Missing', detail: 'Not on disk now. What was indexed is still used until you index again or remove it.', tone: 'warn' };
  if (f.disk === 'changed') return { state: 'changed', label: 'Changed on disk', detail: 'Index again to use the new text.', tone: 'warn' };
  if (f.state === 'noText') return { state: 'noText', label: 'No text found', detail: f.reason ?? 'It has no text to search. A scanned PDF needs a text layer.', tone: 'warn' };
  const bits = [plural(f.passages ?? 0, 'passage')];
  if (f.pages) bits.push(plural(f.pages, 'page'));
  if (!f.vectors) bits.push('keywords only');
  if (f.truncated) bits.push('only the first part was read');
  return { state: 'indexed', label: 'Indexed', detail: bits.join(' · '), tone: f.truncated ? 'warn' : 'ok' };
}

/** A source's files, the ones that need attention first. */
export function sortedFiles(files) {
  return (files ?? []).map((file) => ({ file, view: fileState(file) }))
    .sort((a, b) => FILE_ORDER[a.view.state] - FILE_ORDER[b.view.state] || a.file.label.localeCompare(b.file.label));
}

/** "38 indexed · 1 changed on disk · 2 failed". */
export function sourceLine(source) {
  const counts = {};
  for (const f of source.files ?? []) {
    const { state } = fileState(f);
    counts[state] = (counts[state] ?? 0) + 1;
  }
  const words = [['indexed', 'indexed'], ['changed', 'changed on disk'], ['missing', 'missing'], ['noText', 'without text'], ['failed', 'failed']];
  const bits = words.filter(([k]) => counts[k]).map(([k, w]) => `${formatInt(counts[k])} ${w}`);
  if (source.skippedTotal) bits.push(`${formatInt(source.skippedTotal)} skipped`);
  return bits.join(' · ') || 'Nothing indexed yet';
}

/** What is wrong with a whole source, or null. */
export function sourceProblem(source) {
  if (source.missing) return source.kind === 'folder' ? 'This folder is not on disk now.' : 'This file is not on disk now.';
  if (source.problem) return source.problem;
  if (source.partial) return source.partial;
  return null;
}

/** The running job in one line and as a percentage (null: unknown): { text, pct }. */
export function progressView(event) {
  switch (event?.type) {
    case 'file':
      return { text: `Reading ${formatInt(Math.min(event.done + 1, event.total))} of ${formatInt(event.total)}: ${event.label}`,
        pct: event.total ? Math.round((event.done / event.total) * 100) : null };
    case 'embedding':
      return { text: `Preparing passages for search: ${formatInt(event.done)} of ${formatInt(event.total)}`, pct: null };
    case 'choosing': return { text: 'Waiting for your choice in the file window…', pct: null };
    case 'pdf': return { text: `Reading the text of ${event.label}`, pct: null };
    case 'paused': return { text: event.paused ? 'Paused while Game mode is on' : 'Continuing…', pct: null };
    default: return { text: 'Looking for files…', pct: null };
  }
}

/** What a finished job did, in one or two sentences. */
export function summaryText(s) {
  const bits = [];
  if (s.indexed) bits.push(`${formatInt(s.indexed)} indexed`);
  if (s.unchanged) bits.push(`${formatInt(s.unchanged)} unchanged`);
  if (s.noText) bits.push(`${formatInt(s.noText)} without text`);
  if (s.failed) bits.push(`${formatInt(s.failed)} failed`);
  if (s.removed) bits.push(`${formatInt(s.removed)} no longer there`);
  if (s.skipped) bits.push(`${formatInt(s.skipped)} skipped`);
  const done = bits.length ? bits.join(', ') : 'no files found';
  return `${s.cancelled ? 'Stopped. What was indexed is kept' : 'Finished'}: ${done}.${s.note ? ` ${s.note}` : ''}`;
}

/** The answer to "Check for changes": { text, changes }. */
export function checkText(result) {
  const sum = { new: 0, changed: 0, missing: 0 };
  const problems = [];
  for (const s of result?.sources ?? []) {
    for (const k of Object.keys(sum)) sum[k] += s[k] ?? 0;
    if (s.problem) problems.push(s.problem);
  }
  const bits = [];
  if (sum.new) bits.push(`${formatInt(sum.new)} new`);
  if (sum.changed) bits.push(`${formatInt(sum.changed)} changed`);
  if (sum.missing) bits.push(`${formatInt(sum.missing)} missing`);
  const changes = bits.length > 0;
  const text = [changes ? `Found ${bits.join(', ')}.` : problems.length ? '' : 'Nothing changed since it was indexed.', ...new Set(problems)];
  return { text: text.filter(Boolean).join(' '), changes };
}

/** Embedding search on the page: { text, action: 'install' | 'localAi' | null }. */
export function embeddingView(e) {
  if (!e) return { text: 'Checking…', action: null };
  if (e.state === 'ready') return { text: `Passages are found by meaning and by keywords, with ${e.model} on this PC.`, action: null };
  if (e.state === 'missing') {
    return { text: `${e.model} is not installed, so passages are found by keywords only. Install it to find them by meaning too, then index again.`, action: 'install' };
  }
  if (e.state === 'unreachable') return { text: e.note ?? 'Ollama is not answering, so passages are found by keywords only.', action: 'localAi' };
  return { text: `${e.note ?? 'Passages are found by keywords only.'} Change it in Settings › Developer, under Workspace context.`, action: null };
}

// ---- the chip ----------------------------------------------------------------------------

/** The ids still there, in the saved order (`list` null: not read yet, so all are kept). */
export function keepExisting(ids, list) {
  if (!list) return [...(ids ?? [])];
  const there = new Set(list.map((c) => c.id));
  return (ids ?? []).filter((id) => there.has(id));
}

/**
 * The chip: { on, blocked, failed, label, title }. `failed` is why the collections could not be
 * read; it matters only where some are chosen.
 */
export function chipView(ids, list, { remote = false, failed = null } = {}) {
  const n = ids?.length ?? 0;
  if (!n) {
    return { on: false, blocked: false, failed: false, label: 'Knowledge',
      title: remote ? 'Knowledge: off. It works only with models on this PC.' : 'Knowledge: off. Choose collections this chat may search.' };
  }
  const names = ids.map((id) => list?.find((c) => c.id === id)?.name ?? 'a collection');
  const label = n === 1 && list ? names[0] : `Knowledge: ${n}`;
  return remote
    ? { on: true, blocked: true, failed: false, label, title: `Knowledge is on (${names.join(', ')}), but this model runs on another computer. Turn Knowledge off, or pick a model on this PC.` }
    : failed
      ? { on: true, blocked: false, failed: true, label, title: `Knowledge is on, but the collections could not be read. ${failed} Open this list to try again.` }
      : { on: true, blocked: false, failed: false, label, title: `Knowledge: this chat searches ${names.join(', ')}` };
}

/** Why Send is held back: passages never go to another computer. */
export const REMOTE_BLOCKER = 'Knowledge is on, and this model runs on another computer. Turn Knowledge off for this chat, or pick a model on this PC';

/** The chip's list: one row per collection. One that can't be read is there only to turn it off. */
export function chipOptions(ids, list) {
  return (list ?? []).filter((c) => c.state === 'ok' || ids.includes(c.id)).map((c) => ({
    id: c.id, main: c.name, selected: ids.includes(c.id),
    sub: c.state !== 'ok' ? 'It can’t be read. See Library › Knowledge.'
      : c.passages ? `${plural(c.files, 'file')} · ${plural(c.passages, 'passage')}` : 'Nothing indexed yet',
  }));
}

// ---- under a reply, and "What was sent" ----------------------------------------------------

/** "Handbook · guide.pdf · Setup · page 4". */
export function passageLine(p) {
  return [p.collection, p.file, p.heading, p.place].filter(Boolean).join(' · ');
}

const USED = {
  same: null,
  changed: 'The file changed since this answer',
  missing: 'The file is no longer on disk',
  unchecked: 'The file is not on this PC’s own drives now, so it was not checked',
  removed: 'No longer in the collection',
  collectionGone: 'The collection was deleted',
};

/** How a passage compares with its source now; null when it is the same or not known. */
export const usedState = (state) => USED[state] ?? null;

const matchText = (p) => [p.embeddingMatch && 'by meaning', p.keywordMatch && 'by keywords'].filter(Boolean).join(' and ');

/** A reply's knowledge record for the page, or null when knowledge was off. */
export function usedView(record) {
  if (!record || typeof record !== 'object') return null;
  const passages = Array.isArray(record.passages) ? record.passages : [];
  const names = (Array.isArray(record.collections) ? record.collections : []).map((c) => c.name).filter(Boolean);
  return {
    label: passages.length ? `Knowledge used: ${plural(passages.length, 'passage')}` : 'Knowledge used: none',
    names,
    note: typeof record.note === 'string' ? record.note : null,
    message: typeof record.message === 'string' ? record.message : null,
    sentChars: typeof record.sentChars === 'number' ? record.sentChars : null,
    budget: typeof record.budget === 'number' ? record.budget : null,
    passages: passages.map((p) => ({
      line: passageLine(p), title: p.file ?? 'A passage', text: p.text ?? '',
      detail: [p.heading, p.place, matchText(p) && `found ${matchText(p)}`, p.cut && 'cut to fit'].filter(Boolean).join(' · '),
      collection: p.collection ?? '',
    })),
  };
}
