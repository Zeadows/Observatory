// Settings > Data: import chats, attached files and settings from LOCAL. The core does the work
// (app/src-tauri/src/data/import.rs): it only ever reads LOCAL's folder, copies nothing that
// is already here (so a second import does nothing), and reports what happened to every file.
//
// Nothing in LOCAL's folder is read until the owner presses "Check first" (a
// dry run that writes nothing). Opening this tab only asks the core whether LOCAL's default
// folder exists, to fill in the path. "Import" runs the same steps for real, and the report
// then lists every chat, file and setting with what happened to it.
//
// The folder typed here is kept in settings.json (`localDataFolder`, '' for the default) when
// it is checked, since S1b; it used to live only in localStorage (moved over once by
// migrate.js).
//
// S3 (owner decision D11): the import is "smart". Each LOCAL chat is new (copied), already
// here (skipped), longer than ours (its newer messages are added) or different (imported as a
// separate copy, "… (from LOCAL)"), and importing again adds nothing. The core backs up the data
// first, reports progress while it runs, and Cancel stops it between chats, so every chat is
// either imported whole or not at all.

import { formatInt, formatBytes } from './prefs.js';
import {
  reportHeadline, partSummary, partFiles, settingsSummary, settingsRows, hasWork, progressText, runNotes,
  localImportShown,
} from './datafmt.js';
import { errorText } from '../chat/chatfmt.js';
import { confirmDialog, toast } from '../chat/dialog.js';
import { el, setText, setHidden } from '../dom.js';
import { card, row, button, note, showNote } from './ui.js';
import { announce } from '../announce.js';
import { progressMilestone } from '../announcefmt.js';
import { isLinux } from '../platform.js';

const WINNERS = [
  ['observatory', 'Keep Observatory’s'],
  ['local', 'Use LOCAL’s'],
];
const DEFAULT_WINNER = 'observatory';

/**
 * Builds the Data tab in `panel`. `api` is settings/store.js's, `settings` the shared settings
 * (the saved folder is its `localDataFolder`); `onImported()` reloads what an import changed
 * (settings, chat list). Returns { refresh() } (called when the tab is shown).
 */
export function startDataTab(panel, api, { onImported, settings } = {}) {
  let defaultPath = null; // { path, exists } from the core
  let winner = DEFAULT_WINNER;
  let busy = false;
  let checked = null; // the dry run on screen: { path, winner, report }
  let running = false; // an import (not a check) is running
  let progress = null; // its newest progress event

  const c = card(panel, 'Import from LOCAL',
    'Copies your chats, attached files and settings from LOCAL into Observatory. LOCAL’s folder is only read, never changed. Nothing here is replaced: a chat that differs comes in as a separate copy, and importing twice adds nothing new. Your data is backed up first.');
  const syncShown = () => setHidden(c, !localImportShown(isLinux(), settings?.current));
  syncShown();

  // Folder
  const pathRow = row(c, 'LOCAL’s data folder', '');
  pathRow.row.classList.add('set-row-wide');
  const pathInput = el('input', 'set-input');
  pathInput.type = 'text';
  pathInput.spellcheck = false;
  pathInput.setAttribute('aria-label', 'LOCAL’s data folder');
  pathRow.control.append(pathInput);
  const pathBar = el('div', 'set-bar');
  const pathState = el('span', 'set-help');
  const pathReset = button('Use the default');
  pathBar.append(pathState, pathReset);
  c.append(pathBar);

  // Conflicts
  const winRow = row(c, 'When both apps changed a setting',
    'Settings still at their default here always take LOCAL’s value. Default: Keep Observatory’s.');
  const seg = el('div', 'segmented');
  seg.setAttribute('role', 'radiogroup');
  seg.setAttribute('aria-label', 'When both apps changed a setting');
  for (const [value, label] of WINNERS) {
    const b = button(label, '');
    b.setAttribute('role', 'radio');
    b.dataset.value = value;
    b.addEventListener('click', () => {
      winner = value;
      syncControls();
      invalidate();
    });
    seg.append(b);
  }
  winRow.control.append(seg);

  const actions = el('div', 'set-bar');
  const actionsHelp = el('span', 'set-help');
  const checkBtn = button('Check first', 'btn');
  checkBtn.title = 'Check what would be imported. Nothing is written.';
  const importBtn = button('Import', 'btn btn-primary');
  const cancelBtn = button('Cancel import');
  cancelBtn.hidden = true;
  actions.append(actionsHelp, checkBtn, cancelBtn, importBtn);
  c.append(actions);
  const problem = note(c);

  // Report
  const reportCard = card(panel, 'Report', '');
  reportCard.hidden = true;
  const reportBody = el('div', 'import-report');
  reportCard.append(reportBody);

  const typedPath = () => pathInput.value.trim();

  function syncControls() {
    for (const b of seg.children) b.setAttribute('aria-checked', String(b.dataset.value === winner));
    const def = defaultPath?.path ?? null;
    pathInput.placeholder = def ?? 'For example S:\\AI\\LOCAL\\app\\data';
    setText(pathRow.help, def
      ? `Default: ${def}${defaultPath.exists ? '' : ' (not found on this PC)'}`
      : 'The data folder inside LOCAL’s app folder.');
    setText(pathState, typedPath() && typedPath() !== def ? 'Using the folder you typed' : '');
    setHidden(pathReset, !def || typedPath() === def);
    const ready = Boolean(typedPath()) && !busy;
    checkBtn.disabled = !ready;
    const fresh = checked && checked.path === typedPath() && checked.winner === winner;
    const dry = fresh && checked.report.dry_run;
    importBtn.disabled = !ready || !dry || !hasWork(checked.report);
    let help = 'Nothing is read until you check, and the check writes nothing.';
    if (busy) help = running ? progressText(progress) : 'Working…';
    else if (fresh && !dry) help = 'Imported. Check again to confirm nothing is left to copy.';
    else if (dry) help = hasWork(checked.report) ? 'Ready. Import copies what the check below lists.' : 'Nothing to import: everything is already here.';
    setText(actionsHelp, help);
  }

  /** The path or the choice changed: an earlier check no longer applies. */
  function invalidate() {
    if (checked && !checked.report.dry_run) return; // a finished import's report stays
    if (checked && (checked.path !== typedPath() || checked.winner !== winner)) {
      checked = null;
      reportCard.hidden = true;
    }
    syncControls();
  }

  /** Keeps the folder in settings.json ('' when it is the default). A failed save only
   *  means it is not remembered; the check itself reports a bad path. */
  async function remember(value) {
    const saved = value === defaultPath?.path ? '' : value;
    if (!settings || (settings.current?.localDataFolder ?? '') === saved) return;
    try { await settings.save({ localDataFolder: saved }); } catch { /* shown by the check */ }
  }

  pathInput.addEventListener('input', () => {
    showNote(problem, '');
    invalidate();
  });
  pathInput.addEventListener('keydown', (e) => { if (e.key === 'Enter' && !checkBtn.disabled) check(); });
  pathReset.addEventListener('click', () => {
    pathInput.value = defaultPath?.path ?? '';
    remember(pathInput.value);
    showNote(problem, '');
    invalidate();
  });
  checkBtn.addEventListener('click', () => check());
  importBtn.addEventListener('click', () => runImport());
  cancelBtn.addEventListener('click', async () => {
    cancelBtn.disabled = true;
    cancelBtn.textContent = 'Cancelling…';
    try { await api.importCancel(); } catch { /* the run's own result says what happened */ }
  });

  // ---- the report ---------------------------------------------------------------------------
  function statusBadge(status) {
    const words = {
      imported: 'copied', existing: 'already here', damaged: 'damaged', unsent: 'not sent', ignored: 'ignored',
      appended: 'added to', copy: 'separate copy',
    };
    return el('span', `import-badge is-${status}`, words[status] ?? status);
  }

  function filesList(files, dryRun) {
    const box = el('details', 'import-files');
    const n = files.length;
    box.append(el('summary', '', `Every file (${formatInt(n)})`));
    const list = el('ul', 'import-file-list');
    for (const f of files) {
      const li = el('li', `import-file is-${f.status}`);
      const badge = statusBadge(f.status);
      if (dryRun && f.status === 'imported') badge.textContent = 'will copy';
      if (dryRun && f.status === 'appended') badge.textContent = 'will add to';
      li.append(badge, el('code', 'import-file-name', f.file), el('span', 'import-file-reason', f.reason));
      list.append(li);
    }
    box.append(list);
    return box;
  }

  function section(title, summary, folder) {
    const s = el('section', 'import-part');
    const head = el('div', 'import-part-head');
    head.append(el('h4', 'import-part-title', title), el('span', 'import-part-summary', summary));
    s.append(head);
    if (folder) s.append(el('code', 'usage-path import-part-folder', folder));
    return s;
  }

  function showReport(report) {
    const dry = report.dry_run;
    setText(reportCard.querySelector('.set-card-title'), dry ? 'What an import would do' : 'Import report');
    const head = el('p', `import-headline${report.totals.damaged ? ' has-damage' : ''}`, reportHeadline(report));
    const from = el('p', 'set-help');
    from.append(document.createTextNode(`${dry ? 'Checked' : 'Imported from'} `), el('code', 'usage-path', report.source),
      document.createTextNode(dry ? '. Nothing was written.' : `. Conflicts: ${report.winner === 'local' ? 'LOCAL’s values were used' : 'Observatory’s were kept'}.`));

    const chats = section('Chats', partSummary(report.chats, 'chats'), report.chats.folder);
    const chatFiles = partFiles(report.chats, dry);
    if (chatFiles.length) chats.append(filesList(chatFiles, dry));

    const up = report.uploads;
    const uploads = section('Attached files',
      `${partSummary(up, 'uploads')}${up.found && !up.error && up.bytes ? ` · ${formatBytes(up.bytes)}` : ''}`, up.folder);
    const upFiles = partFiles(up, dry);
    if (upFiles.length) uploads.append(filesList(upFiles, dry));

    const st = report.settings;
    const settings = section('Settings', settingsSummary(st, dry), st.file);
    // Settings the run stopped before (cancelled) read as what an import would do.
    const srows = settingsRows(st, dry || Boolean(st.skipped));
    if (srows.length) {
      const list = el('ul', 'import-settings');
      for (const r of srows) {
        const li = el('li', `import-setting is-${r.action}${r.conflict ? ' is-conflict' : ''}`);
        const top = el('div', 'import-setting-top');
        top.append(el('span', 'import-setting-label', r.label), el('span', 'import-setting-action', r.text));
        li.append(top, el('span', 'import-setting-detail', r.detail));
        list.append(li);
      }
      settings.append(list);
    }
    if (!dry && st.written) settings.append(el('p', 'set-help', 'Your settings file was updated.'));

    const notes = dry ? [] : runNotes(report).map((n) => el('p', `set-note set-note-${n.kind}`, n.text));
    reportBody.replaceChildren(head, from, ...notes, chats, uploads, settings);
    reportCard.hidden = false;
  }

  // ---- actions --------------------------------------------------------------------------------
  async function check() {
    const path = typedPath();
    if (!path || busy) return;
    busy = true;
    showNote(problem, '');
    syncControls();
    remember(path);
    try {
      const report = await api.importPreview(path, winner);
      checked = { path, winner, report };
      showReport(report);
    } catch (err) {
      checked = null;
      reportCard.hidden = true;
      showNote(problem, errorText(err), 'error');
    }
    busy = false;
    syncControls();
  }

  async function runImport() {
    if (!checked || busy) return;
    const { path, report } = checked;
    const t = report.totals;
    const ok = await confirmDialog({
      title: 'Import from LOCAL?',
      message: `${formatInt(t.imported)} ${t.imported === 1 ? 'item' : 'items'} will be copied into Observatory, as listed in the check. Your data is backed up first. LOCAL's folder is not changed, and nothing already here is replaced${report.settings.changes.some((ch) => ch.action === 'use-local') ? ' except the settings marked "Replaced by LOCAL\'s"' : ''}.`,
      confirmLabel: 'Import',
    });
    if (!ok) return;
    busy = true;
    running = true;
    progress = null;
    cancelBtn.hidden = false;
    cancelBtn.disabled = false;
    cancelBtn.textContent = 'Cancel import';
    syncControls();
    announce('Import started. Progress is read out as it goes; Cancel import stops it between chats.');
    let lastMark = null;
    try {
      const done = await api.importRun(path, winner, (ev) => {
        if (ev?.type !== 'progress') return;
        progress = ev;
        syncControls();
        const m = progressMilestone(ev); // S6b: milestones only, not every chat
        if (m && m.mark !== lastMark) {
          lastMark = m.mark;
          announce(m.text, { key: 'import' });
        }
      });
      checked = { path, winner, report: done };
      showReport(done);
      toast(done.cancelled ? 'Import cancelled. What was imported is complete.' : `Import finished: ${reportHeadline(done)}.`);
      onImported?.();
    } catch (err) {
      showNote(problem, errorText(err), 'error');
    }
    busy = false;
    running = false;
    cancelBtn.hidden = true;
    syncControls();
  }

  async function refresh() {
    syncShown();
    if (defaultPath) return;
    try {
      defaultPath = await api.importDefaultPath();
    } catch {
      defaultPath = { path: null, exists: false };
    }
    const saved = settings?.current?.localDataFolder ?? '';
    if (!pathInput.value) pathInput.value = saved || (defaultPath.exists ? defaultPath.path : '');
    syncControls();
  }

  syncControls();
  return { refresh };
}
