// Find in the open chat (Ctrl+F): where a search term appears in a piece of text, and the
// "3 of 12" counter. Pure: no DOM, so it runs under `node --test`. The DOM side is find.js.

import { parseMarkdown } from './markdown.js';

/** Up to this many matches are highlighted; past it the counter says "1,000+". */
export const MAX_MATCHES = 1000;

/**
 * Every place `query` appears in `text`, ignoring case: [{ start, end }]. Matches do not
 * overlap. An empty or blank query matches nothing.
 */
export function findMatches(text, query, limit = MAX_MATCHES) {
  const out = [];
  if (typeof text !== 'string' || typeof query !== 'string') return out;
  const q = query.trim();
  if (!q) return out;
  const hay = text.toLocaleLowerCase();
  const needle = q.toLocaleLowerCase();
  // Lower-casing can change a string's length (rare letters like 'İ'); then fall back to a
  // case-insensitive regular expression so the offsets stay true to the original text.
  if (hay.length !== text.length || needle.length !== q.length) {
    const re = new RegExp(escapeRegExp(q), 'giu');
    let m;
    while ((m = re.exec(text)) && out.length < limit) {
      if (m[0].length === 0) break;
      out.push({ start: m.index, end: m.index + m[0].length });
    }
    return out;
  }
  let from = 0;
  while (out.length < limit) {
    const at = hay.indexOf(needle, from);
    if (at < 0) break;
    out.push({ start: at, end: at + needle.length });
    from = at + needle.length;
  }
  return out;
}

export function escapeRegExp(s) {
  return s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

/** The next match to show, going forward (+1) or back (-1), wrapping round. -1 when none. */
export function stepIndex(current, count, dir) {
  if (!count) return -1;
  if (current < 0 || current >= count) return dir < 0 ? count - 1 : 0;
  return (current + (dir < 0 ? -1 : 1) + count) % count;
}

/** The counter beside the find box. */
export function counterText(current, count, query, capped = false) {
  if (!query || !query.trim()) return '';
  if (!count) return 'No matches';
  const total = `${count.toLocaleString('en-GB')}${capped ? '+' : ''}`;
  return `${(current + 1).toLocaleString('en-GB')} of ${total}`;
}

/**
 * S6a: the text of a message that is not drawn (a placeholder in a long chat), in the pieces
 * the drawn message would have (one per run of plain text), so a search counts its matches the
 * same way before and after it is drawn. `reasoning`: include the reasoning (when shown).
 */
export function messagePieces(msg, { reasoning = true } = {}) {
  const out = [];
  if (!msg || typeof msg !== 'object') return out;
  if (msg.role === 'user') {
    for (const a of msg.attachments ?? []) if (a?.name) out.push(String(a.name));
    if (msg.content) out.push(String(msg.content));
    return out.filter((t) => t.trim());
  }
  if (reasoning && msg.thinking) piecesOf(parseMarkdown(String(msg.thinking)), out);
  if (msg.content) piecesOf(parseMarkdown(String(msg.content)), out);
  return out.filter((t) => t.trim());
}

function piecesOf(nodes, out) {
  for (const n of nodes ?? []) {
    if (!n) continue;
    if (n.type === 'table') {
      for (const cell of n.head ?? []) piecesOf(cell, out);
      for (const row of n.rows ?? []) for (const cell of row) piecesOf(cell, out);
    } else if (n.type === 'list') {
      for (const item of n.items ?? []) piecesOf(item.children, out);
    } else if (Array.isArray(n.children)) {
      piecesOf(n.children, out);
    } else if (typeof n.text === 'string') {
      out.push(n.text);
    } else if (n.type === 'image' && n.alt) {
      out.push(n.alt);
    }
  }
}

/**
 * S11: the drawn text nodes (anything with a string `data`) as the pieces find searches. Runs
 * of nodes that `groupOf(node)` puts in the same element (a coloured code block, split into
 * token spans) join into one piece, so a match can cross the spans and a block counts the same
 * coloured or not; `groupOf` returning null keeps a node as a piece of its own.
 * Returns [{ text, parts: [{ node, start }] }], `start` being where each node begins.
 */
export function joinPieces(nodes, groupOf) {
  const out = [];
  let last = null;
  for (const node of nodes) {
    const group = groupOf(node) ?? null;
    if (group && last && last.group === group) {
      last.parts.push({ node, start: last.text.length });
      last.text += node.data;
    } else {
      last = { group, text: node.data, parts: [{ node, start: 0 }] };
      out.push(last);
    }
  }
  return out.map(({ text, parts }) => ({ text, parts }));
}

/**
 * Where offset `pos` of a joined piece is: { node, offset }. A match's end (`end`: true) stays
 * in the node it ends in rather than the start of the next.
 */
export function pointIn(piece, pos, end = false) {
  const { parts } = piece;
  let lo = 0;
  let hi = parts.length - 1;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (end ? parts[mid].start < pos : parts[mid].start <= pos) lo = mid;
    else hi = mid - 1;
  }
  return { node: parts[lo].node, offset: pos - parts[lo].start };
}

/** How many times `query` appears in `pieces` (a match never spans two pieces). */
export function countMatches(pieces, query, limit = MAX_MATCHES) {
  let n = 0;
  for (const p of pieces) {
    if (n >= limit) break;
    n += findMatches(p, query, limit - n).length;
  }
  return n;
}
