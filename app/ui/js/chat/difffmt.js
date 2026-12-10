// H2: words and line kinds for changes the model made or wants to make (the diff, the change
// chips, the ask card and the reply's Changes row). Pure: runs under `node --test`.
//
// The diff itself is made in Rust (`dev/diff.rs`, our own line diff); here it is only split
// into lines and named. Nothing here changes a file: undo goes through `chat_undo`, and Rust
// refuses it wherever a file changed since.

import { baseName } from './toolfmt.js';

/**
 * A unified diff's lines as [{ kind, text }]: `add` (+), `del` (-), `hunk` (@@ … @@), `note`
 * (a line Rust adds, such as "… cut here") or `ctx` (unchanged). Rust writes no `---`/`+++`
 * file header, so a removed line that starts with "--" is still a removed line.
 */
export function diffRows(text) {
  if (typeof text !== 'string' || !text) return [];
  const rows = [];
  for (const line of text.replace(/\r\n/g, '\n').split('\n')) {
    if (line.startsWith('@@')) rows.push({ kind: 'hunk', text: line });
    else if (line.startsWith('+')) rows.push({ kind: 'add', text: line });
    else if (line.startsWith('-')) rows.push({ kind: 'del', text: line });
    else if (line.startsWith('…') || line.startsWith('\\')) rows.push({ kind: 'note', text: line });
    else rows.push({ kind: 'ctx', text: line });
  }
  while (rows.length && rows[rows.length - 1].kind === 'ctx' && !rows[rows.length - 1].text) rows.pop();
  return rows;
}

const KIND = {
  create: 'New file',
  modify: 'Edit',
  overwrite: 'Replaces the whole file',
  mkdir: 'New folder',
  delete: 'Delete',
  rmdir: 'Delete empty folder',
  move: 'Move',
};

/** What kind of change it is, in words ("New file", "Move"). */
export function changeKindText(change) {
  if (change?.overwrite) return KIND.overwrite;
  return KIND[change?.kind] ?? 'Change';
}

/** "+3 −1" for a change with a diff ('' when it has none). */
export function changeCountsText(change) {
  const d = change?.diff;
  if (!d || (typeof d.added !== 'number' && typeof d.removed !== 'number')) return '';
  return `+${d.added ?? 0} −${d.removed ?? 0}`;
}

/** The ask card's heading: "Allow this change? Edit app.py". */
export function changeAskTitle(change, label) {
  const name = baseName(change?.path ?? '');
  return `Allow this change? ${label}${name ? ` ${name}` : ''}`;
}

/** The ask card's rows ([label, value]): what, where, where to, and new folders. */
export function changeAskRows(change) {
  if (!change || typeof change !== 'object') return [];
  const rows = [['Change', [changeKindText(change), changeCountsText(change)].filter(Boolean).join(' · ')]];
  if (change.path) rows.push(['File', String(change.path)]);
  if (change.to) rows.push(['Moves to', String(change.to)]);
  const made = Array.isArray(change.newFolders) ? change.newFolders.filter((f) => typeof f === 'string') : [];
  if (made.length) rows.push([made.length === 1 ? 'Also creates folder' : 'Also creates folders', made.join('; ')]);
  if (change.note) rows.push(['Note', String(change.note)]);
  return rows;
}

/** The diff's own note when it was cut ('' when whole). */
export function diffCutText(change) {
  return change?.diff?.truncated ? 'The diff is long, so only part of it is shown.' : '';
}

/** A change chip's state: 'undone', 'partly', 'applied' or 'refused'. */
export function changeState(l) {
  const c = l?.change;
  if (!c || c.applied !== true) return 'refused';
  if (c.undone === true) return 'undone';
  if (Array.isArray(c.undoneSteps) && c.undoneSteps.length) return 'partly';
  return 'applied';
}

/** A change chip's text: the core's summary, marked when undone. */
export function changeChipText(l, refusedText) {
  const state = changeState(l);
  if (state === 'refused') return refusedText;
  const base = l?.summary || changeKindText(l?.change);
  if (state === 'undone') return `${base} (undone)`;
  if (state === 'partly') return `${base} (partly undone)`;
  return base;
}

/** The steps of a change that can still be undone (made, not yet undone). */
export function undoableSteps(l) {
  const c = l?.change;
  if (!c || c.applied !== true || c.undone === true) return [];
  const done = new Set(Array.isArray(c.undoneSteps) ? c.undoneSteps : []);
  return (Array.isArray(c.steps) ? c.steps : []).filter((s) => Number.isInteger(s) && !done.has(s));
}

/**
 * The reply's Changes row: { count, undoable, text } or null when it made no change. `count`
 * is the changes made; `undoable` how many can still be undone.
 */
export function replyChanges(msg) {
  const made = (Array.isArray(msg?.lookups) ? msg.lookups : []).filter((l) => l?.change?.applied === true);
  if (!made.length) return null;
  const undoable = made.filter((l) => undoableSteps(l).length).length;
  const n = made.length;
  const what = `${n} change${n === 1 ? '' : 's'} to your files`;
  const text = undoable === 0 ? `${what}, all undone` : undoable < n ? `${what}, ${n - undoable} undone` : what;
  return { count: n, undoable, text };
}

/** A diff counts as large past this many changed lines (or when Rust cut it). */
export const LARGE_DIFF_LINES = 200;

const LETTER = {
  create: ['A', 'Added'],
  mkdir: ['A', 'Added'],
  modify: ['M', 'Changed'],
  delete: ['D', 'Deleted'],
  rmdir: ['D', 'Deleted'],
  move: ['R', 'Moved'],
};

/**
 * The Changes list: one row per change the reply made, in the order made:
 * { lookup, letter, letterTitle, name, folder, counts, large, state }. `folder` is the path
 * without the name ('' when there is none); a move names where it went.
 */
export function changeFileRows(msg) {
  const made = (Array.isArray(msg?.lookups) ? msg.lookups : []).filter((l) => l?.change?.applied === true);
  return made.map((l) => {
    const c = l.change;
    const [letter, letterTitle] = c.overwrite ? ['M', 'Replaced'] : LETTER[c.kind] ?? ['M', 'Changed'];
    const path = String(c.path ?? '');
    const name = baseName(path);
    const cut = path.length - name.length;
    const folder = cut > 0 ? path.slice(0, cut).replace(/[\\/]+$/, '') : '';
    const d = c.diff ?? {};
    const lines = (Number(d.added) || 0) + (Number(d.removed) || 0);
    return {
      lookup: l,
      letter,
      letterTitle: c.kind === 'move' && c.to ? `${letterTitle} to ${c.to}` : letterTitle,
      name,
      folder,
      counts: changeCountsText(c),
      large: d.truncated === true || lines > LARGE_DIFF_LINES,
      state: changeState(l),
    };
  });
}

/**
 * What an undo did, in words: { text, kind } where kind is 'ok', 'partial' or 'none'. The
 * refusals keep Rust's reasons (they say why the file was left alone).
 */
export function undoResultText(report) {
  const undone = Array.isArray(report?.undone) ? report.undone.length : 0;
  const refused = Array.isArray(report?.refused) ? report.refused : [];
  const reasons = refused.map((r) => String(r?.reason ?? '')).filter(Boolean);
  const did = undone ? `Undid ${undone} change${undone === 1 ? '' : 's'}.` : 'Nothing was undone.';
  if (!reasons.length) return { text: did, kind: undone ? 'ok' : 'none' };
  return { text: `${did} ${reasons.join(' ')}`, kind: undone ? 'partial' : 'none' };
}
