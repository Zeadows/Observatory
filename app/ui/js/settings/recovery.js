// Settings › Data › "Undo records and search vectors" (review M3). Two stores beside the chats:
// copies of files from before the model changed them (Undo) and workspace search vectors. Each
// is listed per workspace folder with its size; deleting one folder's records is confirmed in a
// native dialog shown by Rust (the page only asks; it can't click that dialog). Text nodes only.

import { el, setHidden } from '../dom.js';
import { card, button, note, showNote } from './ui.js';
import { toast } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';
import {
  RECOVERY_EXPLAIN, VECTORS_HELP, checkpointsHelp, storeStatus, folderLabel, checkpointDetail,
  vectorDetail, checkpointsCleaned, vectorsCleaned,
} from './recoveryfmt.js';

/** The core's answer when the owner pressed Cancel in the native dialog. */
const DECLINED = 'Nothing was deleted.';

/** Adds the card to the Data panel. Returns { refresh() } (called when the tab is shown). */
export function buildRecovery(panel, api) {
  const box = card(panel, 'Undo records and search vectors', RECOVERY_EXPLAIN);
  const result = note(box);

  const section = (title, help) => {
    const head = el('h4', 'recovery-title', title);
    const helpEl = el('p', 'set-help', help);
    const summary = el('p', 'set-help');
    summary.setAttribute('role', 'status');
    // Why the list is incomplete or couldn't be read (Rust's words), when it is.
    const problem = note(box);
    const list = el('div', 'trash-list');
    list.setAttribute('role', 'list');
    box.append(head, helpEl, summary, problem, list);
    return { helpEl, summary, problem, list };
  };
  const undo = section('Undo records', checkpointsHelp(null));
  const vectors = section('Search vectors', VECTORS_HELP);
  let busy = false;
  let blocked = null;
  let last = null;

  function folderRow(list, label, detail, onDelete, deleteLabel) {
    const r = el('div', 'set-row trash-item');
    r.setAttribute('role', 'listitem');
    const text = el('div', 'set-row-text');
    const name = el('div', 'set-label');
    name.append(el('code', 'usage-path', label));
    text.append(name, el('div', 'set-help', detail));
    const actions = el('div', 'set-control');
    const del = button(deleteLabel, 'btn btn-small');
    del.disabled = busy || !!blocked;
    if (blocked) del.title = blocked;
    del.addEventListener('click', onDelete);
    actions.append(del);
    r.append(text, actions);
    list.append(r);
  }

  function render(inv) {
    const c = inv.checkpoints;
    const v = inv.vectors;
    undo.helpEl.textContent = checkpointsHelp(c);
    undo.summary.textContent = storeStatus(c, 'No Undo records saved.');
    vectors.summary.textContent = storeStatus(v, 'No search vectors saved.');
    showNote(undo.problem, c.problem ?? '', 'warn');
    showNote(vectors.problem, v.problem ?? '', 'warn');
    undo.list.replaceChildren();
    for (const w of c.workspaces) {
      folderRow(undo.list, folderLabel(w), checkpointDetail(w), () => cleanCheckpoints(w), 'Delete…');
    }
    vectors.list.replaceChildren();
    for (const w of v.workspaces) {
      folderRow(vectors.list, folderLabel(w), vectorDetail(w), () => cleanVectors(w), 'Delete…');
    }
    setHidden(undo.list, c.workspaces.length === 0);
    setHidden(vectors.list, v.workspaces.length === 0);
  }

  async function act(work) {
    if (busy) return;
    busy = true;
    if (last) render(last);
    try {
      await work();
    } catch (err) {
      const text = errorText(err);
      showNote(result, text, text === DECLINED ? 'info' : 'error');
    }
    busy = false;
    await refresh();
  }

  // Rust shows the confirmation (with the folder, the size and what Undo loses) and deletes
  // only after the owner confirms there.
  const cleanCheckpoints = (w) => act(async () => {
    const r = await api.recoveryCleanCheckpoints(w.folder ?? '');
    showNote(result, '');
    toast(checkpointsCleaned(r));
  });
  const cleanVectors = (w) => act(async () => {
    const r = await api.recoveryCleanVectors(w.id);
    showNote(result, '');
    toast(vectorsCleaned(r));
  });

  async function refresh() {
    try {
      const inv = await api.recovery();
      last = inv;
      blocked = inv.confirmUnavailable ?? null;
      if (blocked) showNote(result, blocked, 'warn');
      render(inv);
    } catch (err) {
      last = null;
      undo.summary.textContent = `Couldn’t read the Undo records: ${errorText(err)}`;
      vectors.summary.textContent = '';
      undo.list.replaceChildren();
      vectors.list.replaceChildren();
    }
  }

  return { refresh };
}
