// Settings › Data › "Files that need attention" (S1a, review 02 D5): chat files the chat list
// had to leave out, each with its reason, "Show folder" (through the core's `open_folder`,
// which only opens Observatory's own folders) and "Move aside…" (after a confirmation the
// core moves the file into chats\damaged; nothing is ever deleted). Problems with
// settings.json itself are shown here too. Text nodes only.

import { el } from '../dom.js';
import { card, button, note, showNote } from './ui.js';
import { openFolder } from './paths.js';
import { confirmDialog, toast } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';
import { damagedRows, damagedHeadline, settingsFileNotes } from './datahealthfmt.js';

/**
 * Adds the card to the Data panel. `api.chatsDamaged()`, `api.chatMoveAside(file)`,
 * `api.get()` (settings, for `fileState`) and `api.openFolder(path)`. Returns { refresh() }.
 */
export function buildDataHealth(panel, api) {
  const box = card(panel, 'Files that need attention',
    'Chat files Observatory could not read are left out of the chat list rather than changed. They are listed here so you can look at them. Nothing is deleted.');
  const headline = el('p', 'set-help');
  headline.setAttribute('role', 'status');
  const list = el('div', 'set-damaged');
  list.setAttribute('role', 'list');
  const settingsNotes = el('div', 'set-file-notes');
  const result = note(box);
  box.append(headline, list, settingsNotes);
  let folder = null;
  let busy = false;

  function renderSettingsNotes(fileState) {
    settingsNotes.replaceChildren();
    for (const n of settingsFileNotes(fileState)) {
      settingsNotes.append(el('p', `set-note set-note-${n.kind}`, n.text));
    }
    if (fileState?.folder && settingsNotes.childElementCount) {
      const show = button('Show the data folder', 'btn btn-small');
      show.addEventListener('click', () => openFolder(api, fileState.folder));
      settingsNotes.append(show);
    }
  }

  async function moveAside(file) {
    const ok = await confirmDialog({
      title: 'Move this file aside?',
      message: `${file} is moved into the chats\\damaged folder, where the chat list no longer looks. It is not deleted, and you can still open it there.`,
      confirmLabel: 'Move aside',
    });
    if (!ok) return;
    busy = true;
    try {
      await api.chatMoveAside(file);
      toast(`Moved ${file} into chats\\damaged.`);
      showNote(result, '');
    } catch (err) {
      showNote(result, `Could not move ${file}: ${errorText(err)}`, 'error');
    }
    busy = false;
    await refresh();
  }

  function renderDamaged(reply) {
    folder = reply?.folder ?? null;
    const rows = damagedRows(reply);
    headline.textContent = damagedHeadline(rows.length);
    list.replaceChildren();
    for (const r of rows) {
      const li = el('div', 'set-row');
      li.setAttribute('role', 'listitem');
      const text = el('div', 'set-row-text');
      text.append(el('div', 'set-label', r.file), el('div', 'set-help', r.line));
      const actions = el('div', 'set-control');
      const show = button('Show folder', 'btn btn-small');
      show.title = 'Open the chats folder in Explorer';
      show.addEventListener('click', () => openFolder(api, folder));
      const aside = button('Move aside…', 'btn btn-small');
      aside.title = 'Move it into chats\\damaged (never deleted)';
      aside.addEventListener('click', () => { if (!busy) moveAside(r.file); });
      actions.append(show, aside);
      li.append(text, actions);
      list.append(li);
    }
    list.hidden = rows.length === 0;
  }

  async function refresh() {
    try {
      renderDamaged(await api.chatsDamaged());
    } catch (err) {
      headline.textContent = `Could not check the chat files: ${errorText(err)}`;
      list.replaceChildren();
      list.hidden = true;
    }
    try {
      renderSettingsNotes((await api.get())?.fileState ?? null);
    } catch {
      renderSettingsNotes(null); // the Settings page shows its own load error
    }
  }

  return { refresh };
}
