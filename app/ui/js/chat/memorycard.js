// H7: a note the model proposed, on its approval card and in its chip's dialog: the exact title and
// text in a box of its own (they are the model's words), and around it Observatory's own lines:
// where it goes, that future chats are given it, and what the model had read before it.

import { el } from '../dom.js';
import { proposalView } from './memoryfmt.js';

/** The elements for a proposal. `asked`: it still waits for an answer. */
export function proposalBody(memory, { asked = true } = {}) {
  const view = proposalView(memory);
  const box = el('section', 'ask-sent mem-proposal');
  box.setAttribute('aria-label', 'The note');
  const text = el('div', 'mem-proposal-text', view.body);
  text.tabIndex = 0;
  box.append(el('h4', 'ask-sent-head', view.title), text);
  const where = el('dl', 'ask-args');
  where.append(el('dt', null, 'Memory of'), el('dd', null, view.where || 'this project'));
  const notes = asked ? view.notes : view.notes.slice(1);
  return [where, box, ...notes.map((n) => el('p', n.warn ? 'set-note set-note-warn' : 'ask-note-static', n.text))];
}
