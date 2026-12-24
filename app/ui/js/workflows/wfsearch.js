// The "add a box" search: every box by category, the best match first while typing, and only the
// ones a wire could go to when it was dropped on empty canvas. Pure: no DOM.

import { kindFits, socketsOf } from './wfdoc.js';

const plain = (s) => String(s ?? '').toLowerCase();
const startsWord = (text, word) => text.startsWith(word) || text.includes(` ${word}`);

/** How well a box matches what was typed; lower is better, null for no match. */
export function boxScore(type, query) {
  const words = plain(query).split(/\s+/).filter(Boolean);
  if (!words.length) return 0;
  const title = plain(type.title);
  if (title === words.join(' ')) return 0;
  if (title.startsWith(words.join(' '))) return 1;
  let worst = 2;
  for (const word of words) {
    let score;
    if (startsWord(title, word)) score = 2;
    else if (title.includes(word)) score = 3;
    else if (startsWord(plain(type.words), word)) score = 4;
    else if (plain(type.category).startsWith(word)) score = 5;
    else if (startsWord(plain(type.help), word)) score = 6;
    else return null;
    worst = Math.max(worst, score);
  }
  return worst;
}

/** The socket of a new box a dropped wire goes to. `wire` is { side: 'output'|'input', kind }, the
 *  end the wire was drawn from. The same kind comes first, then one the box needs. */
export function socketFor(catalogue, type, wire) {
  const all = socketsOf(catalogue, { type: type.id, settings: {} });
  const out = wire.side === 'output';
  const fits = (out ? all.inputs : all.outputs)
    .filter((s) => (out ? kindFits(wire.kind, s.kind) : kindFits(s.kind, wire.kind)));
  return fits.find((s) => s.kind === wire.kind && s.required) ?? fits.find((s) => s.kind === wire.kind)
    ?? fits.find((s) => s.required) ?? fits[0] ?? null;
}

/** [{ label, options: [{ type, socket }] }] by category, for every box or those a wire fits. */
export function boxChoices(catalogue, wire = null) {
  return catalogue.categories
    .map((label) => ({
      label,
      options: catalogue.boxes.filter((b) => b.category === label)
        .map((type) => ({ type, socket: wire ? socketFor(catalogue, type, wire) : null }))
        .filter((o) => !wire || o.socket),
    }))
    .filter((group) => group.options.length);
}
