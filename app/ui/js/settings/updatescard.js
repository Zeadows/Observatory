// S8b: Settings › General › Updates. The mode (Check and ask, the default; Check, download and
// ask to restart; Off) with its default and Reset, what a check contacts and sends, "Check for
// updates now", the status, and the next step (Download, Restart and update: both open the
// release notes first, so the version and what changed are seen before anything happens).
// Text nodes only.

import { el, setText, setHidden } from '../dom.js';
import { button, card, row } from './ui.js';
import { resetLine } from './resetrow.js';
import { toast } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';
import { showReleaseNotes } from '../updates.js';
import {
  UPDATE_MODES, DEFAULT_UPDATE_MODE, MODE_HELP, modeLabel, updatesOf, disclosureText, statusLine,
  checkedLine, updateActions, percent, notifyOnly, LINUX_MODE_NOTE,
} from '../updatesfmt.js';

/** Builds the card in `panel`. Returns { sync, rows } (rows: for the command palette). */
export function buildUpdatesCard(panel, settings, updates) {
  const save = (changes) => settings.save(changes).catch((err) => toast(errorText(err), { kind: 'error' }));
  const c = card(panel, 'Updates', 'New versions of Observatory come from its releases page on GitHub. Nothing is installed until you say so, and every download is checked against the key built into this app.');
  c.id = 'updates-card';

  // ---- the mode ----
  const label = 'Check for updates';
  const modeRow = row(c, label, '');
  modeRow.row.dataset.setting = 'updates-mode';
  const select = el('select', 'set-select');
  select.setAttribute('aria-label', label);
  for (const [v, text] of UPDATE_MODES) {
    const o = el('option', '', text);
    o.value = v;
    select.append(o);
  }
  // Choosing here is the owner reading what a check sends (it is on this card): it counts as told.
  select.addEventListener('change', () => save({ updates: { mode: select.value, disclosed: true } }));
  const line = resetLine(label, modeLabel(DEFAULT_UPDATE_MODE), () => save({ updates: { mode: DEFAULT_UPDATE_MODE } }));
  modeRow.text.append(line.el);
  modeRow.control.append(select);

  // ---- what a check sends ----
  const sends = el('details', 'set-disclosure');
  const summary = el('summary', '', 'What a check contacts and sends');
  const list = el('ul', 'set-disclosure-list');
  sends.append(summary, list);
  modeRow.text.append(sends);

  // ---- status and actions ----
  const stateRow = row(c, 'Status', '');
  stateRow.row.dataset.setting = 'updates-status';
  stateRow.help.setAttribute('role', 'status');
  const bar = el('progress', 'setup-bar');
  bar.max = 100;
  stateRow.text.append(bar);
  const box = el('div', 'set-buttons');
  const check = button('Check for updates now');
  check.title = 'Asks github.com once, whatever the setting above';
  const download = button('Download and install', 'btn btn-primary');
  const cancel = button('Cancel download');
  const install = button('Restart and update…', 'btn btn-primary');
  install.title = 'Observatory closes, the update installs over this version (your chats and settings are kept), and Observatory opens again';
  // S9, Linux: the releases page instead of download and install.
  const releases = button('Open the releases page', 'btn btn-primary');
  releases.title = 'Opens Observatory’s releases page on github.com in your browser';
  releases.addEventListener('click', () => updates.openReleases());
  box.append(check, download, cancel, install, releases);
  stateRow.control.append(box);
  check.addEventListener('click', async () => {
    check.disabled = true;
    try {
      await updates.check();
    } finally {
      check.disabled = false;
    }
  });
  // The notes come first: Download opens them, so the version and what changed are seen before
  // anything is fetched.
  download.addEventListener('click', () => showReleaseNotes(updates));
  cancel.addEventListener('click', () => updates.cancel());
  install.addEventListener('click', () => showReleaseNotes(updates));

  function drawStatus(s) {
    const acts = updateActions(s);
    setHidden(check, !acts.includes('check'));
    setHidden(download, !acts.includes('download'));
    setText(download, s?.state === 'failed' ? 'Download again…' : 'Download and install…');
    setHidden(cancel, !acts.includes('cancel'));
    setHidden(install, !acts.includes('install'));
    setHidden(releases, !acts.includes('releases'));
    const when = checkedLine(s);
    setText(stateRow.help, when ? `${statusLine(s)} ${when}` : statusLine(s));
    stateRow.help.classList.toggle('set-help-error', s?.state === 'failed');
    const pct = percent(s?.received, s?.total);
    setHidden(bar, s?.state !== 'downloading');
    if (pct === null) bar.removeAttribute('value');
    else bar.value = pct;
  }
  function sync() {
    const s = settings.current;
    const u = updatesOf(s);
    if (select.value !== u.mode) select.value = u.mode;
    select.disabled = !s;
    line.sync(u.mode === DEFAULT_UPDATE_MODE);
    modeRow.row.classList.toggle('changed', u.mode !== DEFAULT_UPDATE_MODE);
    const notify = notifyOnly(updates.status);
    setText(modeRow.help, notify ? `${MODE_HELP[u.mode]} ${LINUX_MODE_NOTE}` : MODE_HELP[u.mode]);
    list.replaceChildren(...disclosureText(updates.status?.host ?? 'github.com', { notify }).map((t) => el('li', '', t)));
    drawStatus(updates.status);
  }
  updates.onChange(sync);
  sync();
  return {
    sync,
    rows: [
      { id: 'updates-mode', label: 'Check for updates', hint: 'Off, check and ask, or check and download', focus: () => select.focus() },
    ],
  };
}
