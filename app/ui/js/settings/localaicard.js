// S8a: Settings › General › Local AI (the On/Off control, "Start local AI when Observatory
// opens", "Stop local AI when Observatory closes", S8b's "Allow an unsigned Ollama", Run setup
// again, Find your own model; S9: on Linux the last two switches give way to plain notes) and
// Settings › Data › Backup reminder. Every switch says its default and has its own Reset.

import { el, setText } from '../dom.js';
import { button, card, row, toggle } from './ui.js';
import { resetLine } from './resetrow.js';
import { toast } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';
import { localAiView } from '../setup/setupfmt.js';
import { isLinux } from '../platform.js';

/** S9: what Linux checks instead of a signature, said plainly in Settings. */
export const LINUX_OWNERSHIP_NOTE = 'On Linux, Ollama’s program has no signature to check. Before starting it, Observatory checks who owns it instead: it must belong to you or to the system (root), and no other account may be able to change it. Otherwise it is refused. This stops a program someone else replaced, not one you or the system installed.';

const LOCAL_AI_DEFAULTS = { startOnOpen: false, stopOnClose: true, allowUnsigned: false };
const REMINDER_CHOICES = [['off', 'Off'], ['weekly', 'Every week'], ['monthly', 'Every month']];

const flag = (s, key) => (typeof s?.localAi?.[key] === 'boolean' ? s.localAi[key] : LOCAL_AI_DEFAULTS[key]);

/**
 * Builds the card in `panel`. `openSetup(step?)` opens the setup. Returns { sync, actions }.
 */
export function buildLocalAiCard(panel, settings, localAi, { openSetup }) {
  const save = async (changes) => {
    try {
      await settings.save(changes);
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
  };
  const syncs = [];
  const c = card(panel, 'Local AI',
    'Ollama runs the models on this PC. Turning it off unloads models and frees the graphics card; Observatory only ever stops an Ollama it started itself.');
  c.id = 'local-ai-card';

  const stateRow = row(c, 'Local AI', '');
  stateRow.row.dataset.setting = 'local-ai';
  const power = button('Turn on', 'btn btn-primary');
  power.addEventListener('click', () => localAi.act());
  stateRow.control.append(power);
  function drawState(s) {
    const v = localAiView(s);
    setText(stateRow.label, v.label);
    setText(stateRow.help, s?.state === 'failed' ? (s.reason ?? v.title) : (s?.note && s.state === 'on' ? s.note : v.title));
    setText(power, v.actionLabel);
    power.disabled = v.busy;
    power.className = v.action === 'stop' ? 'btn' : 'btn btn-primary';
  }
  localAi.onChange(drawState);
  drawState(localAi.status);

  /** `set(on)` saves the switch (by default an ordinary settings save). */
  function switchRow(key, label, help, hint, set = (on) => save({ localAi: { [key]: on } })) {
    const t = toggle(label, (on, input) => set(on).then(() => {
      if (flag(settings.current, key) !== on) input.checked = !on;
    }));
    const r = row(c, label, help);
    r.row.dataset.setting = `local-ai-${key}`;
    const def = LOCAL_AI_DEFAULTS[key];
    const line = resetLine(label, def ? 'On' : 'Off', () => set(def));
    r.text.append(line.el);
    r.control.append(t.el);
    syncs.push((s) => {
      const v = flag(s, key);
      t.input.checked = v;
      t.input.disabled = !s;
      line.sync(v === def);
      r.row.classList.toggle('changed', v !== def);
    });
    return { id: `local-ai-${key}`, label, hint, focus: () => t.input.focus() };
  }
  const rows = [
    switchRow('startOnOpen', 'Start local AI when Observatory opens',
      'Starts Ollama for you when the app opens, if it isn’t already running.', 'Start Ollama with Observatory'),
  ];
  if (isLinux()) {
    // S9: an Ollama Observatory started always stops with it on Linux, and there is no
    // signature to waive, so neither switch is offered; the ownership check is explained.
    const r = row(c, 'Ollama program check', LINUX_OWNERSHIP_NOTE);
    r.row.dataset.setting = 'local-ai-ownership';
    r.row.classList.add('set-row-wide');
    // The core reports the switch as fixed (`localAi.fixed.stopOnClose`) with the reason,
    // which this row shows; until settings arrive, the same meaning in short.
    const stops = row(c, 'Stop local AI when Observatory closes', 'Always on, on Linux: an Ollama that Observatory started stops when Observatory closes.');
    stops.row.dataset.setting = 'local-ai-stop-linux';
    stops.control.append(el('span', 'set-note', 'Always on'));
    syncs.push((s) => {
      const why = s?.localAi?.fixed?.stopOnClose;
      if (typeof why === 'string' && why) setText(stops.help, why);
    });
  } else rows.push(
    switchRow('stopOnClose', 'Stop local AI when Observatory closes',
      'Unloads models and stops Ollama when the app closes. Applies only to an Ollama that Observatory started.', 'Stop Ollama when Observatory closes'),
    // S8b: turning this on is a raise: Windows asks first (the core's permission engine). A
    // program signed by someone other than Ollama Inc. is refused whatever this says.
    switchRow('allowUnsigned', 'Allow an unsigned Ollama',
      'Before starting ollama.exe, Observatory checks that Ollama Inc. signed it. Turn this on only for an Ollama you built yourself: Windows asks you to confirm. A program signed by anyone else is still refused.',
      'Start an ollama.exe that has no signature', async (on) => {
        try {
          settings.adopt(await settings.api.localAiAllowUnsigned(on));
        } catch (err) {
          toast(errorText(err), { kind: 'error' });
        }
      }),
  );

  const setupRow = row(c, 'Setup', 'Check this PC again, switch local AI on, or get another model. Your settings are kept.');
  const again = button('Run setup again');
  again.addEventListener('click', () => openSetup('welcome'));
  const find = button('Find your own model', 'btn-link');
  find.addEventListener('click', () => openSetup('find'));
  const box = el('div', 'set-buttons');
  box.append(again, find);
  setupRow.control.append(box);

  // ---- Settings › Data: the backup reminder ----
  function buildReminder(dataPanel) {
    const rc = card(dataPanel, 'Backup reminder', 'A line at the top of the window when it has been a while since your last backup in Observatory.');
    const r = row(rc, 'Remind me to back up', '');
    r.row.dataset.setting = 'backup-reminder';
    const select = el('select', 'set-select');
    select.setAttribute('aria-label', 'Remind me to back up');
    for (const [v, text] of REMINDER_CHOICES) {
      const o = el('option', '', text);
      o.value = v;
      select.append(o);
    }
    select.addEventListener('change', () => save({ backupReminder: select.value }));
    const line = resetLine('Remind me to back up', 'Off', () => save({ backupReminder: 'off' }));
    r.text.append(line.el);
    r.control.append(select);
    syncs.push((s) => {
      const v = s?.backupReminder ?? 'off';
      if (select.value !== v) select.value = v;
      select.disabled = !s;
      line.sync(v === 'off');
      setText(r.help, s?.lastBackupAt ? `Last backup: ${new Date(s.lastBackupAt).toLocaleString('en-GB')}.` : 'No backup made in Observatory yet.');
    });
    return { id: 'backup-reminder', label: 'Remind me to back up', hint: 'A reminder when it has been a while since a backup', focus: () => select.focus() };
  }

  function sync() {
    const s = settings.current;
    for (const fn of syncs) fn(s);
  }
  return {
    sync,
    buildReminder(dataPanel) {
      const r = buildReminder(dataPanel);
      rows.push(r);
      sync();
      return r;
    },
    rows,
  };
}
