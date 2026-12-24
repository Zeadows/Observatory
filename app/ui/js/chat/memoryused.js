// H7: "Memories used" under a reply: the notes that went with its question, each openable to read
// exactly the text that was sent. Drawn from the reply's own record (`message.request.memory`), so
// it stays true when a note is edited or deleted later. Text nodes only.

import { el } from '../dom.js';
import { previewShell } from './toolchips.js';
import { memoryUsedView } from './memoryfmt.js';

function noteDialog(memory) {
  const { dlg, body, close } = previewShell(memory.title, memory.detail);
  const pre = el('pre', 'preview-text', memory.text);
  pre.tabIndex = 0;
  body.append(el('p', 'preview-note', 'This is the text the model was given. Change the note in Library › Memory.'), pre);
  dlg.showModal();
  close.focus();
}

/** The notes as a list of buttons. */
export function memoryUsedList(memories) {
  const list = el('ul', 'know-used-list');
  for (const m of memories) {
    const li = el('li');
    const b = el('button', 'know-used-item');
    b.type = 'button';
    b.title = 'Read this note';
    b.append(el('span', null, m.line));
    b.addEventListener('click', () => noteDialog(m));
    li.append(b);
    list.append(li);
  }
  return list;
}

/** The row under a reply, or null when memory was off or there is nothing worth saying. */
export function memoryUsed(record) {
  const view = memoryUsedView(record);
  if (!view || (!view.memories.length && (view.quiet || !view.note))) return null;
  if (!view.memories.length) return el('div', 'set-help know-used-none', `Memory: ${view.note}`);
  const box = el('details', 'know-used');
  box.append(el('summary', null, view.label), memoryUsedList(view.memories));
  if (view.note) box.append(el('p', 'set-help', view.note));
  return box;
}
