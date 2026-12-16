// Pure text for Settings › Data › "Undo records and search vectors" (review M3), no DOM.
// Tested by tests/recovery.test.js. Shapes are those of `recovery_get` (data/recovery.rs).

import { formatBytes, formatInt } from './prefs.js';

const plural = (n, one, many) => `${formatInt(n)} ${n === 1 ? one : many}`;

/** The card's explanation: where these live, what deleting a chat does, what backups leave out. */
export const RECOVERY_EXPLAIN = 'Kept on this PC beside your chats, not inside them. Deleting a chat or emptying the trash leaves them here. Backups don’t include them, so after restoring a backup (or on another PC) Undo isn’t available for changes made before.';

/** Under "Undo records": what they are and how long they are kept. */
export function checkpointsHelp(c) {
  const limit = c ? ` At most ${formatBytes(c.maxBytes)} or ${formatInt(c.maxReplies)} replies are kept; the oldest go first.` : '';
  return `Copies of your files from before the model changed them, so each change can be undone.${limit}`;
}

export const VECTORS_HELP = 'Numbers worked out from a workspace’s files for local search. They are rebuilt from your files when needed, so deleting them doesn’t affect Undo.';

/** The heading line of a store: "12 MB · 3 folders", or that nothing is kept. */
export function storeSummary(bytes, rows, empty) {
  if (!rows?.length) return empty;
  return `${formatBytes(bytes)} · ${plural(rows.length, 'folder', 'folders')}`;
}

/** A row's folder label. */
export function folderLabel(row) {
  return row.folder || 'A folder no longer in your workspace list';
}

const day = (iso) => {
  const at = new Date(iso);
  return Number.isNaN(at.getTime()) ? null : at.toLocaleDateString('en-GB');
};

/** The detail line of one folder's Undo records. */
export function checkpointDetail(row) {
  const parts = [formatBytes(row.bytes), `changes from ${plural(row.replies, 'reply', 'replies')}`];
  const from = row.oldest && day(row.oldest);
  const to = row.newest && day(row.newest);
  if (from && to) parts.push(from === to ? `on ${from}` : `${from} to ${to}`);
  if (row.folder && !row.inList) parts.push('not in your workspace list now');
  if (row.writing) parts.push(`${plural(row.writing, 'change', 'changes')} still being saved (kept)`);
  return parts.join(' · ');
}

/** The detail line of one folder's search vectors. */
export function vectorDetail(row) {
  const parts = [formatBytes(row.bytes)];
  if (row.folder && !row.inList) parts.push('not in your workspace list now');
  return parts.join(' · ');
}

/** What a finished cleanup says. */
export function checkpointsCleaned(r) {
  const parts = [`Deleted Undo records of ${plural(r.replies, 'reply', 'replies')} (${formatBytes(r.bytes)}).`];
  if (r.keptWriting) parts.push(`${plural(r.keptWriting, 'record was', 'records were')} still being saved and kept.`);
  if (r.failed) parts.push(`${plural(r.failed, 'record', 'records')} couldn’t be deleted; try again later.`);
  return parts.join(' ');
}

export function vectorsCleaned(r) {
  return r.bytes ? `Deleted search vectors (${formatBytes(r.bytes)}).` : 'Those search vectors were already gone.';
}
