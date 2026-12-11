// S8b: updates on the page. The shared state (the core sends every change as the `updates`
// event, updates/bridge.rs), the line at the top of the window, the one-time "what a check
// sends" notice, and the release notes dialog, which shows the version, date and notes (as
// text) before anything is downloaded or installed. The page never calls the updater plugin:
// only Observatory's own updates_* commands. Text nodes only.

import { el, setText, setHidden } from './dom.js';
import { announce } from './announce.js';
import { settleUnsaved } from './leaveguard.js';
import { toast } from './chat/dialog.js';
import { errorText } from './chat/chatfmt.js';
import {
  noticeFor, statusLine, releaseTitle, notesText, bytesText, percent, disclosureText, disclosureDue,
  updatesOf, modeLabel, MODE_HELP, notifyOnly,
} from './updatesfmt.js';

/**
 * The shared update state. `api` is settingsApi; `listen(event, fn)` is Tauri's listener.
 * Returns { status, refresh, check, download, cancel, install, onChange }.
 */
export function createUpdates(api, { listen = null } = {}) {
  const listeners = new Set();
  let status = null;
  let downloading = null;

  function apply(next) {
    if (!next || typeof next !== 'object') return status;
    const before = status;
    status = next;
    for (const fn of listeners) {
      try { fn(next, before); } catch (err) { console.error(err); }
    }
    return next;
  }

  async function guarded(run) {
    try {
      return apply(await run());
    } catch (err) {
      toast(errorText(err), { kind: 'error', timeout: 9000 });
      return status;
    }
  }

  listen?.('updates', (e) => apply(e?.payload));
  return {
    get status() { return status; },
    refresh: () => api.updatesStatus().then(apply).catch(() => status),
    /** "Check for updates now". Says the result (a toast for a failure). */
    async check() {
      const got = await guarded(() => api.updatesCheck());
      if (got?.state === 'none') announce(statusLine(got));
      return got;
    },
    /** Downloads the release the last check found; progress arrives as status changes. */
    download() {
      if (downloading) return downloading;
      downloading = guarded(() => api.updatesDownload((p) => {
        if (status) apply({ ...status, state: 'downloading', received: p?.received ?? 0, total: p?.total ?? null });
      })).finally(() => { downloading = null; });
      return downloading;
    },
    cancel: () => api.updatesCancel().then(() => api.updatesStatus()).then(apply).catch(() => status),
    /** "Restart and update": the core closes Observatory and runs the installer. */
    install: () => guarded(() => api.updatesInstall()),
    /**
     * S9, Linux: opens the releases page (the core's address, opened through its checked
     * `open_external`) for the owner to download the new version.
     */
    openReleases() {
      const url = status?.releasesPage;
      if (typeof url !== 'string' || !url) return Promise.resolve();
      return api.openExternal(url).catch((err) => toast(errorText(err), { kind: 'error' }));
    },
    onChange(fn) {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
  };
}

function btn(label, cls = 'btn') {
  const b = el('button', cls, label);
  b.type = 'button';
  return b;
}

/**
 * The release notes dialog: the version, its date, the notes as text, and the next step
 * (Download, or Restart and update). Resolves when it closes.
 */
export function showReleaseNotes(updates) {
  return new Promise((resolve) => {
    const dlg = el('dialog', 'dialog update-dialog');
    const box = el('div', 'dialog-box update-box');
    const title = el('h2', '', '');
    const have = el('p', 'dialog-message', '');
    const label = el('p', 'update-notes-label', 'What’s new');
    const notes = el('pre', 'update-notes', '');
    notes.tabIndex = 0; // long notes scroll with the keyboard
    notes.setAttribute('aria-labelledby', 'update-notes-label');
    label.id = 'update-notes-label';
    const keep = el('p', 'setup-muted update-keep',
      'The update installs over this version: your chats, settings and data folder are kept. Observatory closes while it installs and opens again by itself.');
    const bar = el('progress', 'setup-bar');
    bar.max = 100;
    const line = el('p', 'update-line', '');
    line.setAttribute('role', 'status');
    const actions = el('div', 'dialog-actions');
    const close = btn('Not now');
    const cancel = btn('Cancel download');
    const go = btn('', 'btn btn-primary');
    actions.append(close, cancel, go);
    box.append(title, have, label, notes, keep, bar, line, actions);
    dlg.append(box);

    function draw(s) {
      setText(title, releaseTitle(s?.release));
      setText(have, s?.current ? `You have ${s.current}.` : '');
      setText(notes, notesText(s?.release?.notes));
      const state = s?.state;
      const pct = percent(s?.received, s?.total);
      setHidden(bar, state !== 'downloading');
      if (pct === null) bar.removeAttribute('value');
      else bar.value = pct;
      setText(line, state === 'downloading' ? `Downloading: ${bytesText(s.received, s.total)}`
        : state === 'failed' ? (s.reason ?? '') : state === 'installing' ? 'Closing Observatory to install…' : '');
      setHidden(cancel, state !== 'downloading');
      const notify = notifyOnly(s); // S9, Linux: no download; the releases page instead
      setHidden(keep, notify);
      setHidden(go, !(state === 'available' || state === 'ready' || state === 'failed'));
      setText(go, notify ? 'Open the releases page' : state === 'ready' ? 'Restart and update' : state === 'failed' ? 'Download again' : 'Download and install');
      go.disabled = false;
      if (!s?.release && state !== 'downloading') dlg.close();
    }
    const off = updates.onChange((s) => draw(s));
    go.addEventListener('click', () => {
      if (notifyOnly(updates.status)) {
        updates.openReleases();
        return;
      }
      go.disabled = true;
      if (updates.status?.state !== 'ready') {
        updates.download();
        return;
      }
      // Polish C: the restart closes Observatory, so unsaved text is asked about first.
      settleUnsaved().then((ok) => (ok ? updates.install() : dlg.close()));
    });
    cancel.addEventListener('click', () => updates.cancel());
    close.addEventListener('click', () => dlg.close());
    dlg.addEventListener('click', (e) => { if (e.target === dlg) dlg.close(); });
    dlg.addEventListener('close', () => {
      off();
      dlg.remove();
      resolve();
    });
    document.body.append(dlg);
    draw(updates.status);
    dlg.showModal();
    close.focus();
  });
}

/**
 * The line at the top of the window: a release to look at, its download, or one to install.
 * "Later" hides it until the next change. Also, once, what a check sends (when the owner
 * hasn't been told yet and the setup isn't telling them). `goSettings()` shows Settings ›
 * General › Updates.
 */
export function startUpdateNotice(host, { updates, settings, isSetupOpen = () => false, goSettings = () => {} }) {
  let hiddenFor = null;
  let lastSaid = null;
  function line(text, buttons) {
    host.replaceChildren(el('span', 'setup-notice-text', text), ...buttons);
    setHidden(host, false);
  }
  function refresh() {
    const s = updates.status;
    const n = noticeFor(s);
    const key = n ? `${s.state}:${s.release.version}` : null;
    if (n && key !== hiddenFor) {
      const buttons = [];
      if (n.action === 'notes') {
        const open = btn(n.label, 'btn btn-small btn-primary');
        open.addEventListener('click', () => showReleaseNotes(updates));
        buttons.push(open);
      }
      const later = btn('Later', 'btn-link');
      later.setAttribute('aria-label', 'Hide the update notice until something changes (Settings › General › Updates still has it)');
      later.addEventListener('click', () => {
        hiddenFor = key;
        refresh();
      });
      buttons.push(later);
      line(n.text, buttons);
      if (key !== lastSaid && s.state !== 'downloading') announce(n.text);
      lastSaid = key;
      return;
    }
    const cur = settings.current;
    if (disclosureDue(cur, { setupOpen: isSetupOpen() })) {
      const ok = btn('OK', 'btn btn-small btn-primary');
      ok.setAttribute('aria-label', `OK: keep “${modeLabel(updatesOf(cur).mode)}”`);
      ok.addEventListener('click', () => settings.save({ updates: { disclosed: true } })
        .catch((err) => toast(errorText(err), { kind: 'error' })));
      const change = btn('Change…', 'btn-link');
      change.setAttribute('aria-label', 'Change how Observatory checks for updates (Settings › General › Updates)');
      change.addEventListener('click', () => goSettings());
      const [what, sent] = disclosureText(s?.host ?? 'github.com');
      line(`Updates: ${MODE_HELP[updatesOf(cur).mode]} It hasn’t checked yet. ${what} ${sent}`, [ok, change]);
      return;
    }
    setHidden(host, true);
  }
  updates.onChange(refresh);
  settings.onChange(refresh);
  window.addEventListener('observatory:setup-closed', refresh);
  refresh();
  return { refresh };
}
