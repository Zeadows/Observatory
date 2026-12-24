// S16: "Knowledge used" under a reply: the passages that went with its question, each openable to
// read exactly the text that was sent, and marked when its file changed or went away since. Drawn
// from the reply's own record (`message.request.knowledge`), so it stays true whatever happens to
// the collection. Text nodes only.

import { el, setText } from '../dom.js';
import { previewShell } from './toolchips.js';
import { usedView, usedState } from './knowledgefmt.js';

/** One passage in full. `state` is `chat_knowledge_used`'s word for it, or null. */
export function passageDialog(passage, state = null) {
  const { dlg, body, close } = previewShell(passage.title, [passage.collection, passage.detail].filter(Boolean).join(' · '));
  const changed = usedState(state);
  if (changed) body.append(el('p', 'set-note set-note-warn', `${changed}. This is the text the model was given.`));
  const pre = el('pre', 'preview-text', passage.text);
  pre.tabIndex = 0;
  body.append(pre);
  dlg.showModal();
  close.focus();
}

/** The passages as a list of buttons: { el, setStates(states) }. */
export function passageList(passages) {
  const states = [];
  const list = el('ul', 'know-used-list');
  const marks = passages.map((p, i) => {
    const li = el('li');
    const b = el('button', 'know-used-item');
    b.type = 'button';
    b.title = 'Read this passage';
    b.append(el('span', null, p.line));
    b.addEventListener('click', () => passageDialog(p, states[i] ?? null));
    const mark = el('span', 'tag tag-warn');
    mark.hidden = true;
    li.append(b, mark);
    list.append(li);
    return mark;
  });
  return {
    el: list,
    setStates(next) {
      marks.forEach((mark, i) => {
        states[i] = next?.[i] ?? null;
        const text = usedState(states[i]);
        mark.hidden = !text;
        setText(mark, text ?? '');
      });
    },
  };
}

/**
 * The row under a reply, or null when knowledge was off for it. `loadStates()` (optional) asks the
 * core how each passage compares with its source now; it runs each time the list is opened.
 */
export function knowledgeUsed(record, loadStates = null) {
  const view = usedView(record);
  if (!view) return null;
  if (!view.passages.length) return el('div', 'set-help know-used-none', `Knowledge: ${view.note ?? 'no passages were used.'}`);
  const box = el('details', 'know-used');
  box.append(el('summary', null, view.label));
  const list = passageList(view.passages);
  box.append(list.el);
  if (view.note) box.append(el('p', 'set-help', view.note));
  if (loadStates) {
    box.addEventListener('toggle', async () => {
      if (!box.open) return;
      const states = await Promise.resolve(loadStates()).catch(() => null); // not known: no marks
      if (states) list.setStates(states);
    });
  }
  return box;
}
