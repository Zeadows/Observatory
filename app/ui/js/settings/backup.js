// Settings › Data › "Back up and restore" (S3, owner decision D9). The page never sends a path:
// "Back up now…" and "Restore from backup…" ask the core, which opens the system folder dialog
// itself and checks the folder chosen (app/src-tauri/src/data/safety.rs).
//
// A restore is two steps. The check reads the backup completely (every checksum) and shows what
// would change; nothing is written. "Restore on next start…" then copies the backup aside and
// it replaces the data the next time Observatory starts, after an automatic backup of the data
// in use. Until then it can be cancelled. Text nodes only.

import { el, setHidden } from '../dom.js';
import { card, row, button, note, showNote } from './ui.js';
import { openFolder } from './paths.js';
import { announce } from '../announce.js';
import { confirmDialog, toast } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';
import {
  backupDoneText, storeRows, chatChanges, restoreHeadline, restoreChangesAnything, pendingText, whenText,
  keptAside,
  permissionChanges,
} from './backupfmt.js';

/** Adds the card to the Data panel. Returns { refresh() } (called when the tab is shown). */
export function buildBackup(panel, api) {
  const box = card(panel, 'Back up and restore',
    'A backup is a dated folder holding your chats, attached files (including ones not sent yet), settings, skills, knowledge collections, memory and the trash, with a checksum for every file. Logs, exports, Undo records and workspace search vectors are not included. A restore on this PC keeps the Undo records already here; on another PC, Undo isn’t available for earlier changes. Choose a folder outside Observatory, ideally on another drive.');

  // Pending restore banner.
  const pending = el('div', 'backup-pending');
  pending.hidden = true;
  pending.setAttribute('role', 'status');
  const pendingLine = el('p', 'set-note set-note-warn');
  const cancelRestore = button('Cancel restore', 'btn btn-small');
  pending.append(pendingLine, cancelRestore);
  box.append(pending);

  // Back up now.
  const backupRow = row(box, 'Back up now', 'Asks where to save, then writes the backup and reads every file back to check it.');
  const backupBtn = button('Back up now…', 'btn btn-primary');
  backupRow.control.append(backupBtn);
  const backupResult = note(box);
  const backupOpen = button('Show the backup folder', 'btn btn-small');
  backupOpen.hidden = true;
  box.append(backupOpen);

  // Restore.
  const restoreRow = row(box, 'Restore from backup', 'Checks a backup and shows what would change. Nothing is changed until you confirm, and then only at the next start.');
  const restoreBtn = button('Restore from backup…');
  restoreRow.control.append(restoreBtn);
  const restoreProblem = note(box);
  const report = el('div', 'backup-report');
  report.hidden = true;
  box.append(report);

  // Automatic backups.
  const autoRow = row(box, 'Automatic backups', 'Made before Observatory updates your data and before a restore. The newest five of each kind are kept.');
  const autoBtn = button('Show folder', 'btn btn-small');
  autoRow.control.append(autoBtn);

  let status = null;
  let busy = false;
  let backupFolder = null;

  function setBusy(on) {
    busy = on;
    backupBtn.disabled = on;
    restoreBtn.disabled = on;
    cancelRestore.disabled = on;
  }

  function renderPending() {
    const p = status?.pendingRestore ?? null;
    pendingLine.textContent = pendingText(p);
    setHidden(pending, !p);
  }

  async function backUp() {
    if (busy) return;
    setBusy(true);
    backupBtn.textContent = 'Backing up…';
    showNote(backupResult, '');
    announce('Backing up. Choose a folder if Windows asks; the backup is then written and checked.');
    try {
      const w = await api.backupCreate();
      if (!w?.cancelled) {
        backupFolder = w.folder;
        showNote(backupResult, backupDoneText(w));
        toast('Backup written and verified.');
      }
    } catch (err) {
      showNote(backupResult, `The backup was not made: ${errorText(err)}`, 'error');
      backupFolder = null;
    }
    setHidden(backupOpen, !backupFolder);
    backupBtn.textContent = 'Back up now…';
    setBusy(false);
  }

  function renderReport(r) {
    const parts = [el('p', 'import-headline', restoreHeadline(r))];
    const from = el('p', 'set-help');
    from.append(document.createTextNode('From '), el('code', 'usage-path', r.folder),
      document.createTextNode('. Every file was checked against its checksum. Nothing was written.'));
    parts.push(from);
    const list = el('ul', 'import-settings');
    for (const s of storeRows(r)) {
      const li = el('li', `import-setting${s.changes ? ' is-import' : ''}`);
      const top = el('div', 'import-setting-top');
      top.append(el('span', 'import-setting-label', s.label), el('span', 'import-setting-action', s.text));
      li.append(top);
      list.append(li);
    }
    parts.push(list);
    for (const g of chatChanges(r)) {
      const d = el('details', 'import-files');
      d.append(el('summary', '', g.heading));
      const ul = el('ul', 'backup-titles');
      for (const t of g.titles) ul.append(el('li', '', t));
      if (g.more) ul.append(el('li', 'set-help', `and ${g.more.toLocaleString('en-GB')} more`));
      d.append(ul);
      parts.push(d);
    }
    for (const g of permissionChanges(r)) {
      const d = el('details', `import-files${g.raise ? ' is-raise' : ''}`);
      d.open = g.raise;
      d.append(el('summary', '', g.heading));
      const ul = el('ul', 'backup-titles');
      for (const t of g.items) ul.append(el('li', '', t));
      d.append(ul);
      parts.push(d);
    }
    const kept = keptAside(r);
    if (kept) {
      const d = el('details', 'import-files');
      d.append(el('summary', '', kept.heading));
      const ul = el('ul', 'backup-titles');
      for (const f of kept.files) ul.append(el('li', '', f));
      if (kept.more) ul.append(el('li', 'set-help', `and ${kept.more.toLocaleString('en-GB')} more`));
      d.append(ul);
      parts.push(d);
    }
    const changes = restoreChangesAnything(r);
    const bar = el('div', 'set-bar');
    const help = el('span', 'set-help', changes
      ? 'Your data in use is backed up automatically before it is replaced.'
      : 'The backup holds exactly what is here now: restoring would change nothing.');
    const close = button('Close');
    const go = button('Restore on next start…', 'btn btn-danger');
    go.disabled = !changes;
    bar.append(help, close, go);
    parts.push(bar);
    close.addEventListener('click', () => { report.hidden = true; });
    go.addEventListener('click', () => stage(r));
    report.replaceChildren(...parts);
    report.hidden = false;
  }

  async function check() {
    if (busy) return;
    setBusy(true);
    restoreBtn.textContent = 'Checking…';
    showNote(restoreProblem, '');
    try {
      const r = await api.restoreCheck();
      if (!r?.cancelled) {
        renderReport(r);
        announce('The backup was checked. Its report is shown under Restore from backup.');
      }
    } catch (err) {
      report.hidden = true;
      showNote(restoreProblem, `This backup can't be restored: ${errorText(err)}`, 'error');
    }
    restoreBtn.textContent = 'Restore from backup…';
    setBusy(false);
  }

  async function stage(r) {
    const ok = await confirmDialog({
      title: 'Restore this backup?',
      message: `The next time Observatory starts, your chats, attached files, settings, skills, knowledge collections, memory and trash are replaced by the backup from ${whenText(r.createdAt)}. Your current data is backed up first, and you can cancel until then.`,
      confirmLabel: 'Restore on next start',
      danger: true,
    });
    if (!ok) return;
    setBusy(true);
    try {
      const p = await api.restoreStage(r.manifestSha256);
      status = { ...(status ?? {}), pendingRestore: p };
      report.hidden = true;
      renderPending();
      toast('The restore is ready. It is applied the next time Observatory starts.');
      if (p?.permissionsNote) toast(p.permissionsNote, { timeout: 9000 });
    } catch (err) {
      showNote(restoreProblem, errorText(err), 'error');
    }
    setBusy(false);
  }

  async function cancel() {
    setBusy(true);
    try {
      await api.restoreCancel();
      status = { ...(status ?? {}), pendingRestore: null };
      renderPending();
      toast('The restore was cancelled. Nothing was changed.');
    } catch (err) {
      showNote(restoreProblem, errorText(err), 'error');
    }
    setBusy(false);
  }

  backupBtn.addEventListener('click', backUp);
  restoreBtn.addEventListener('click', check);
  cancelRestore.addEventListener('click', cancel);
  backupOpen.addEventListener('click', () => openFolder(api, backupFolder));
  autoBtn.addEventListener('click', () => openFolder(api, status?.automaticBackups));

  async function refresh() {
    try {
      status = await api.backupStatus();
    } catch {
      status = null;
    }
    renderPending();
  }

  return { refresh };
}
