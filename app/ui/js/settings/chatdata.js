// Settings › Data › "Delete all chats", with LOCAL's typed confirmation: the button only works
// once "DELETE ALL" is typed, and the core checks the same text again (chats_delete_all).
// Since S3 the chats move to the trash (kept 30 days) instead of being deleted at once.

import { el } from '../dom.js';
import { card, row, button, note, showNote } from './ui.js';
import { toast } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';

export const DELETE_ALL_CONFIRM = 'DELETE ALL';

/** Resolves true once the typed text matches `phrase` and the danger button is pressed. */
export function typedConfirmDialog({ title, message, phrase, confirmLabel }) {
  return new Promise((resolve) => {
    const dlg = el('dialog', 'dialog');
    const form = el('form', 'dialog-box');
    form.method = 'dialog';
    const field = el('label', 'dialog-field');
    const input = el('input');
    input.type = 'text';
    input.spellcheck = false;
    input.autocomplete = 'off';
    input.setAttribute('aria-describedby', 'typed-confirm-help');
    const help = el('span', null, `Type ${phrase} to confirm`);
    help.id = 'typed-confirm-help';
    field.append(help, input);
    const actions = el('div', 'dialog-actions');
    const cancel = button('Cancel');
    const ok = el('button', 'btn btn-danger', confirmLabel);
    ok.type = 'submit';
    ok.disabled = true;
    actions.append(cancel, ok);
    form.append(el('h2', null, title), el('p', 'dialog-message', message), field, actions);
    dlg.append(form);
    let result = false;
    input.addEventListener('input', () => { ok.disabled = input.value !== phrase; });
    cancel.addEventListener('click', () => dlg.close());
    form.addEventListener('submit', (e) => {
      if (input.value !== phrase) {
        e.preventDefault();
        return;
      }
      result = true;
    });
    dlg.addEventListener('click', (e) => { if (e.target === dlg) dlg.close(); });
    dlg.addEventListener('close', () => {
      dlg.remove();
      resolve(result);
    });
    document.body.append(dlg);
    dlg.showModal();
    input.focus();
  });
}

/** Adds the card to the Data panel. `api.chatsDeleteAll(confirm)`. Returns { run, focus }. */
export function buildChatData(panel, api) {
  const box = card(panel, 'Delete all chats',
    'Moves every chat, with the files sent in it, into the trash, where it is kept for 30 days before it is deleted for good. Settings, skills, folders, knowledge collections and memory are kept.');
  const r = row(box, 'Delete all chats', 'You will be asked to type DELETE ALL.');
  const btn = button('Delete all chats…', 'btn btn-danger');
  r.control.append(btn);
  const result = note(box);

  async function run() {
    const ok = await typedConfirmDialog({
      title: 'Delete all chats?',
      message: 'Every chat and the files sent in it move to the trash. You can restore them from the Trash below for 30 days; after that they are deleted for good.',
      phrase: DELETE_ALL_CONFIRM,
      confirmLabel: 'Delete all chats',
    });
    if (!ok) return;
    btn.disabled = true;
    try {
      const { deleted } = await api.chatsDeleteAll(DELETE_ALL_CONFIRM);
      const text = deleted === 1 ? '1 chat moved to the trash.' : `${Number(deleted || 0).toLocaleString('en-GB')} chats moved to the trash.`;
      showNote(result, text);
      toast(text);
      window.dispatchEvent(new Event('observatory:chats-deleted'));
    } catch (err) {
      showNote(result, errorText(err), 'error');
    }
    btn.disabled = false;
  }
  btn.addEventListener('click', run);
  return { run, focus: () => btn.focus() };
}
