// H7: a note the model proposed, on its approval card and in its chip's dialog: the exact title and
// text in a box of its own (they are the model's words), and around it Observatory's own lines:
// where it goes, that future chats are given it, and what the model had read before it.

import { el } from '../dom.js';
import { proposalView } from './memoryfmt.js';

/**
 * Calls `then(over)` when `box` starts or stops being too small for its text: once it is laid
 * out, and whenever its size changes. Returns a function that ends it.
 */
export function watchOverflow(box, then) {
  const check = () => then(box.scrollHeight > box.clientHeight + 1);
  check();
  if (typeof ResizeObserver !== 'function') return () => {};
  const watcher = new ResizeObserver(check);
  watcher.observe(box);
  return () => watcher.disconnect();
}

/** The elements for a proposal. `asked`: it still waits for an answer. */
export function proposalBody(memory, { asked = true } = {}) {
  const view = proposalView(memory);
  const box = el('section', 'ask-sent mem-proposal');
  box.setAttribute('aria-label', 'The note');
  const text = el('div', 'mem-proposal-text', view.body);
  text.tabIndex = 0;
  const size = el('p', 'mem-proposal-size', view.size);
  const more = el('strong', 'mem-proposal-more', ' · Scroll to read all of it');
  size.append(more);
  watchOverflow(text, (over) => { more.hidden = !over; });
  box.append(el('h4', 'ask-sent-head', view.title), text, size);
  const where = el('dl', 'ask-args');
  where.append(el('dt', null, 'Memory of'), el('dd', null, view.where || 'this project'));
  const notes = asked ? view.notes : view.notes.slice(1);
  return [where, box, ...notes.map((n) => el('p', n.warn ? 'set-note set-note-warn' : 'ask-note-static', n.text))];
}
