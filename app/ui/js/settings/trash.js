// Settings › Data › "Trash" (S3, owner decision D10): deleted chats wait here for 30 days with
// the files sent in them. Each can be restored (never over a chat that is here now; the core
// refuses with the reason) or deleted for good after a confirmation; "Empty trash" needs the
// words EMPTY TRASH typed, and the core checks them again. Text nodes only.

import { el, setHidden } from '../dom.js';
import { card, button, note, showNote } from './ui.js';
import { confirmDialog, toast } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';
import { typedConfirmDialog } from './chatdata.js';
import { daysLeftText, trashDetail, restoreAllText, trashExplain } from './backupfmt.js';

export const EMPTY_TRASH_CONFIRM = 'EMPTY TRASH';
const DEFAULT_DAYS = 30;

/** Adds the card to the Data panel. Returns { refresh() } (called when the tab is shown). */
export function buildTrash(panel, api) {
  const box = card(panel, 'Trash', trashExplain(DEFAULT_DAYS));
  const desc = box.querySelector('.set-desc');
  const headline = el('p', 'set-help');
  headline.setAttribute('role', 'status');
  const list = el('div', 'trash-list');
  list.setAttribute('role', 'list');
  const bar = el('div', 'set-bar');
  const restoreAll = button('Restore all');
  const empty = button('Empty trash…', 'btn btn-danger');
  bar.append(restoreAll, empty);
  const result = note(box);
  box.append(headline, list, bar);
  let items = [];
  let busy = false;

  const changed = () => window.dispatchEvent(new Event('observatory:chats-changed'));

  function render() {
    headline.textContent = items.length
      ? `${items.length.toLocaleString('en-GB')} ${items.length === 1 ? 'chat' : 'chats'} in the trash.`
      : 'The trash is empty.';
    list.replaceChildren();
    for (const item of items) {
      const r = el('div', 'set-row trash-item');
      r.setAttribute('role', 'listitem');
      const text = el('div', 'set-row-text');
      const label = el('div', 'set-label');
      label.append(el('span', 'trash-title', item.title || '(untitled)'),
        el('span', `trash-days${item.daysLeft <= 3 ? ' is-soon' : ''}`, daysLeftText(item.daysLeft)));
      text.append(label, el('div', 'set-help', trashDetail(item)));
      const actions = el('div', 'set-control');
      const back = button('Restore', 'btn btn-small');
      back.addEventListener('click', () => restore(item));
      const del = button('Delete permanently…', 'btn btn-small');
      del.addEventListener('click', () => remove(item));
      actions.append(back, del);
      r.append(text, actions);
      list.append(r);
    }
    setHidden(list, items.length === 0);
    setHidden(bar, items.length === 0);
    restoreAll.disabled = busy;
    empty.disabled = busy;
  }

  async function act(work) {
    if (busy) return;
    busy = true;
    render();
    try {
      await work();
    } catch (err) {
      showNote(result, errorText(err), 'error');
    }
    busy = false;
    await refresh();
  }

  const restore = (item) => act(async () => {
    await api.trashRestore(item.id);
    showNote(result, '');
    toast(`“${item.title || 'Chat'}” is back in your chat list.`);
    changed();
  });

  async function remove(item) {
    const ok = await confirmDialog({
      title: 'Delete permanently?',
      message: `“${item.title || '(untitled)'}” and the files sent in it are deleted from this PC. This can't be undone.`,
      confirmLabel: 'Delete permanently',
      danger: true,
    });
    if (!ok) return;
    await act(async () => {
      await api.trashDelete(item.id);
      showNote(result, '');
      toast('Deleted permanently.');
    });
  }

  restoreAll.addEventListener('click', () => act(async () => {
    const r = await api.trashRestoreAll();
    showNote(result, restoreAllText(r), r.refused?.length ? 'warn' : 'info');
    changed();
  }));

  empty.addEventListener('click', async () => {
    const n = items.length;
    const ok = await typedConfirmDialog({
      title: 'Empty the trash?',
      message: `${n === 1 ? 'The chat' : `All ${n.toLocaleString('en-GB')} chats`} in the trash and the files sent in them are deleted from this PC. This can't be undone.`,
      phrase: EMPTY_TRASH_CONFIRM,
      confirmLabel: 'Empty trash',
    });
    if (!ok) return;
    await act(async () => {
      const r = await api.trashEmpty(EMPTY_TRASH_CONFIRM);
      showNote(result, `${Number(r.deleted ?? 0).toLocaleString('en-GB')} deleted permanently.`);
    });
  });

  async function refresh() {
    try {
      const r = await api.trashList();
      items = Array.isArray(r?.items) ? r.items : [];
      if (r?.days && desc) desc.textContent = trashExplain(r.days);
    } catch (err) {
      items = [];
      headline.textContent = `Could not read the trash: ${errorText(err)}`;
      list.replaceChildren();
      setHidden(list, true);
      setHidden(bar, true);
      return;
    }
    render();
  }

  window.addEventListener('observatory:chats-deleted', () => refresh());
  render();
  return { refresh };
}
