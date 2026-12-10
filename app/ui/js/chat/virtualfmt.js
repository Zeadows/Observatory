// S6a: the maths of the virtualised chat list (chat/list.js draws it). Pure: no DOM, so it
// runs under `node --test`.
//
// The list is a flat array of rows (group headings and chats). Only the rows in view, plus a
// buffer, are in the page; a spacer above and below stands in for the rest. Each row's height
// is measured once it has been drawn and estimated until then.

/** Estimated heights (px) until a row has been measured. */
export const ESTIMATE = { group: 34, chat: 36, snippet: 72 };
/** Rows drawn above and below the visible part. */
export const OVERSCAN_PX = 600;

/**
 * The rows for `groups` ([{ label, chats }]): a heading, then its chats. Each chat row knows
 * its place in its group (for aria-posinset / aria-setsize).
 */
export function listRows(groups) {
  const rows = [];
  groups.forEach((g, gi) => {
    const size = g.chats.length;
    rows.push({ kind: 'group', key: `g:${gi}:${g.label}`, label: g.label, group: gi, size });
    g.chats.forEach((chat, i) => {
      rows.push({ kind: 'chat', key: `c:${chat.id}`, id: chat.id, chat, group: gi, pos: i + 1, size });
    });
  });
  return rows;
}

/** The height to assume for a row not measured yet. */
export function estimateRow(row) {
  if (row.kind === 'group') return ESTIMATE.group;
  return row.chat?.snippet ? ESTIMATE.snippet : ESTIMATE.chat;
}

/** Where each row starts: offsets[i] is the top of row i; offsets[n] is the total height. */
export function offsetsOf(rows, heightOf) {
  const out = new Float64Array(rows.length + 1);
  for (let i = 0; i < rows.length; i++) out[i + 1] = out[i] + heightOf(rows[i], i);
  return out;
}

/** The row at height `y` (the last row whose top is at or above it). */
export function rowAt(offsets, y) {
  const n = offsets.length - 1;
  if (n <= 0) return 0;
  let lo = 0;
  let hi = n - 1;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (offsets[mid] <= y) lo = mid;
    else hi = mid - 1;
  }
  return lo;
}

/** The rows to draw for a viewport at `top` of `height` px: [start, end). */
export function windowOf(offsets, top, height, overscan = OVERSCAN_PX) {
  const n = offsets.length - 1;
  if (n <= 0) return { start: 0, end: 0 };
  const start = rowAt(offsets, Math.max(0, top - overscan));
  const end = Math.min(n, rowAt(offsets, top + height + overscan) + 1);
  return { start, end };
}

/**
 * The window plus single rows that must stay drawn (the focused row, so focus is never lost
 * while scrolling), as sorted, merged [start, end) ranges.
 */
export function rangesWith(win, keep = []) {
  const list = [[win.start, win.end], ...keep.filter((i) => i >= 0).map((i) => [i, i + 1])]
    .filter(([a, b]) => b > a)
    .sort((a, b) => a[0] - b[0]);
  const out = [];
  for (const [a, b] of list) {
    const last = out[out.length - 1];
    if (last && a <= last[1]) last[1] = Math.max(last[1], b);
    else out.push([a, b]);
  }
  return out;
}

/** The first row whose bottom is below `top`, and how far `top` is into it: kept across rebuilds. */
export function anchorAt(rows, offsets, top) {
  if (!rows.length) return null;
  const i = rowAt(offsets, top);
  return { key: rows[i].key, delta: top - offsets[i] };
}

/** The scroll position that puts `anchor` back where it was, or null if its row is gone. */
export function scrollFor(anchor, rows, offsets) {
  if (!anchor) return null;
  const i = rows.findIndex((r) => r.key === anchor.key);
  return i < 0 ? null : offsets[i] + anchor.delta;
}

/**
 * Keyboard movement between chats (headings are skipped): ArrowUp / ArrowDown, Home / End,
 * PageUp / PageDown (`page` rows). Returns the new row index, or -1 for a key it does not use.
 */
export function moveIndex(rows, from, key, page = 10) {
  const chats = [];
  rows.forEach((r, i) => { if (r.kind === 'chat') chats.push(i); });
  if (!chats.length) return -1;
  let at = chats.indexOf(from);
  if (at < 0) at = 0;
  let next;
  switch (key) {
    case 'ArrowDown': next = at + 1; break;
    case 'ArrowUp': next = at - 1; break;
    case 'Home': next = 0; break;
    case 'End': next = chats.length - 1; break;
    case 'PageDown': next = at + page; break;
    case 'PageUp': next = at - page; break;
    default: return -1;
  }
  return chats[Math.max(0, Math.min(chats.length - 1, next))];
}
