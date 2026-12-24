// H7: the form for one note: Library › Memory writes and edits with it, and "Remember this" opens
// it with a draft. Nothing is saved until Save, and a refusal keeps what was typed.

import { setText } from '../dom.js';
import { formDialog, field, input, textarea, showNote } from './ui.js';
import { errorText } from '../chat/chatfmt.js';
import { checkNote, noteCount, NOTE_LIMITS } from '../chat/memoryfmt.js';

const DRAFT_MAX = 20_000; // more than a note holds, so a long draft can be cut down here

/**
 * `scopes`: where it may be saved ([{ id, name }]; a picker shows when there is a choice).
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
        o.textContent = s.id === 'about' ? 'About me (every chat)' : `${s.name} (this project)`;
        where.append(o);
      }
      where.value = scopes[0].id;
      field(fields, 'Save to', where);
    }
    const name = field(fields, 'Title', input(note.title, limits.title));
    const body = field(fields, 'What to remember', textarea((note.body ?? '').slice(0, DRAFT_MAX), DRAFT_MAX, 7),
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
