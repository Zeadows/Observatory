// S8a: two dismissible lines at the top of the window. "Quick setup available" (an existing
// user who never ran the setup, or one who closed it part-way) and the backup reminder (when
// Settings › Data › Backup reminder is on and the last backup is old). Text nodes only.

import { el, setHidden } from '../dom.js';
import { setupMode, noticeText, setupOf, backupDue } from './setupfmt.js';
import { toast } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';

function line(host, text, buttons) {
  const span = el('span', 'setup-notice-text', text);
  host.replaceChildren(span, ...buttons);
  setHidden(host, false);
}

function btn(label, cls) {
  const b = el('button', cls, label);
  b.type = 'button';
  return b;
}

/**
 * Keeps the setup notice in `host` in step with the settings. `firstRun` is from start-up;
 * `openSetup(step?)` opens the setup. Returns { refresh }.
 */
export function startSetupNotice(host, { settings, firstRun, openSetup, isSetupOpen }) {
  function refresh() {
    const s = settings.current;
    const mode = s ? setupMode({ firstRun, settings: s }) : 'none';
    if (mode !== 'notice' || isSetupOpen()) {
      setHidden(host, true);
      return;
    }
    const open = btn('Open setup', 'btn btn-small btn-primary');
    open.addEventListener('click', () => openSetup());
    const dismiss = btn('Dismiss', 'btn-link');
    dismiss.setAttribute('aria-label', 'Dismiss the setup notice (Settings › General can still run the setup)');
    dismiss.addEventListener('click', async () => {
      const cur = setupOf(settings.current);
      const base = cur === 'skip' ? {} : { state: cur.state ?? 'paused', step: cur.step, path: cur.path };
      try {
        await settings.save({ setup: { ...base, noticeDismissed: true } });
        toast('Hidden. Settings › General › Run setup again opens the setup.');
      } catch (err) {
        toast(errorText(err), { kind: 'error' });
      }
    });
    line(host, noticeText(s), [open, dismiss]);
  }
  settings.onChange(refresh);
  window.addEventListener('observatory:setup-closed', refresh);
  refresh();
  return { refresh };
}

/**
 * The backup reminder in `host`: shown when due (setupfmt.js backupDue), hidden for this run
 * by "Later". `goBackup()` shows Settings › Data.
 */
export function startBackupReminder(host, { settings, goBackup }) {
  let later = false;
  function refresh() {
    const s = settings.current;
    if (later || !s || !backupDue(s)) {
      setHidden(host, true);
      return;
    }
    const open = btn('Back up now…', 'btn btn-small btn-primary');
    open.addEventListener('click', () => goBackup());
    const hide = btn('Later', 'btn-link');
    hide.setAttribute('aria-label', 'Remind me later (hides the backup reminder until Observatory starts again)');
    hide.addEventListener('click', () => {
      later = true;
      refresh();
    });
    const when = s.lastBackupAt ? `Your last backup was on ${new Date(s.lastBackupAt).toLocaleDateString('en-GB')}.` : 'You haven’t made a backup in Observatory yet.';
    line(host, `${when} A backup keeps your chats safe if this PC fails.`, [open, hide]);
  }
  settings.onChange(refresh);
  refresh();
  return { refresh };
}
