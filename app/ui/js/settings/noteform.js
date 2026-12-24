// H7: the form for one note: Library › Memory writes and edits with it, and "Remember this" opens
// it with a draft. Nothing is saved until Save, and a refusal keeps what was typed.

import { el, setText } from '../dom.js';
import { formDialog, field, input, textarea, showNote } from './ui.js';
import { errorText } from '../chat/chatfmt.js';
import { checkNote, importView, noteCount, scopeLabel, unhidden, NOTE_LIMITS } from '../chat/memoryfmt.js';

const DRAFT_MAX = 20_000; // more than a note holds, so a long draft can be cut down here

/**
 * `scopes`: where it may be saved ([{ id, name, folder }]; a picker shows when there is a choice).
 * `save({ scope, title, body })` is awaited; the form closes when it succeeds, and then resolves
 * its answer. Resolves null when closed without saving.
 */
export function noteForm({ title, sub, note = {}, scopes, limits = NOTE_LIMITS, save }) {
  return new Promise((resolve) => {
    const { dlg, form, fields, count, error, ok } = formDialog(title, sub);
    let where = null;
    if (scopes.length > 1) {
      where = document.createElement('select');
      where.className = 'set-select';
      for (const s of scopes) {
        const o = document.createElement('option');
        o.value = s.id;
        o.textContent = s.id === 'about' ? 'About me (every chat)' : `Project ${scopeLabel(s, scopes)}`;
        where.append(o);
      }
      where.value = scopes[0].id;
      field(fields, 'Save to', where);
    }
    const name = field(fields, 'Title', input(unhidden(note.title), limits.title));
    const body = field(fields, 'What to remember', textarea(unhidden(note.body).slice(0, DRAFT_MAX), DRAFT_MAX, 7),
      'Plain words work best: one fact, decision or preference. No passwords or keys.');
    body.classList.remove('mono');
    const sync = () => {
      const c = noteCount(body.value, limits);
      setText(count, c.text);
      count.classList.toggle('is-warn', c.warn);
    };
    body.addEventListener('input', sync);
    sync();
    let answer = null;
    form.addEventListener('submit', async (e) => {
      e.preventDefault();
      if (ok.disabled) return;
      const value = { scope: where ? where.value : scopes[0].id, title: name.value.trim(), body: body.value.trim() };
      const problem = checkNote(value, limits);
      if (problem) {
        showNote(error, problem.message, 'error');
        (problem.field === 'title' ? name : body).focus();
        return;
      }
      ok.disabled = true;
      try {
        answer = await save(value);
        dlg.close();
      } catch (err) {
        showNote(error, errorText(err), 'error');
        ok.disabled = false;
      }
    });
    dlg.addEventListener('close', () => resolve(answer));
    dlg.showModal();
    (note.title ? body : name).focus();
  });
}

/** Shows the notes of a chosen file. Resolves true when they are to be saved, false otherwise. */
export function importPreview(preview, into) {
  return new Promise((resolve) => {
    const view = importView(preview);
    const { dlg, form, fields, count, ok } = formDialog(`Import into ${into}`,
      'Nothing is saved yet. Read the notes first: future chats are given them. None is pinned, also when it was in the file.');
    const list = el('ul', 'mem-notes mem-import');
    list.tabIndex = 0;
    list.setAttribute('aria-label', 'Notes in the file');
    for (const n of view.notes) {
      const li = el('li', 'mem-note');
      const head = el('div', 'mem-note-head');
      head.append(el('strong', 'mem-note-title', n.title), ...n.tags.map(([text, warn]) => el('span', warn ? 'tag tag-warn' : 'tag', text)));
      li.append(head);
      if (n.body) li.append(el('p', 'mem-note-body', n.body));
      if (n.reason) li.append(el('p', 'set-help', n.reason));
      list.append(li);
    }
    fields.append(list);
    setText(count, view.summary);
    setText(ok, view.count === 1 ? 'Save 1 note' : `Save ${view.count} notes`);
    ok.hidden = !view.count;
    let save = false;
    form.addEventListener('submit', (e) => {
      e.preventDefault();
      save = view.count > 0;
      dlg.close();
    });
    dlg.addEventListener('close', () => resolve(save));
    dlg.showModal();
    list.focus();
  });
}
