// S18a: Settings › General › Quick ask: on or off, and the shortcut with Change, No shortcut,
// Try again and Reset. The state is the core's own ({ on, shortcut, registered, problem, … }),
// because whether a shortcut works is known only there. Text nodes only.

import { el, setText, setHidden } from '../dom.js';
import { button, card, row, toggle, note, showNote } from './ui.js';
import { resetLine } from './resetrow.js';
import { errorText } from '../chat/chatfmt.js';
import { pressed, shortcutState, canRetry } from './quicktrayfmt.js';

/** Builds the card in `panel`. Returns { refresh, rows } (rows: for the command palette). */
export function buildQuickAskCard(panel, api) {
  const c = card(panel, 'Quick ask',
    'A small box that opens over any program for a short question to a model on this PC. It can’t read files, run commands or use plug-ins. Each day’s questions are saved in one chat, and each question starts fresh.');
  c.id = 'quick-ask-card';
  let state = null;
  let busy = false;
  let choosing = false;
  let failed = ''; // why the last change was refused

  const label = 'Quick ask';
  const onRow = row(c, label, 'While this is off, no shortcut is taken and nothing runs.');
  onRow.row.dataset.setting = 'quick-ask';
  const power = toggle(label, (on) => change(() => api.quickAskSet(on)));
  const onReset = resetLine(label, 'Off', () => change(() => api.quickAskSet(false)));
  onRow.text.append(onReset.el);
  onRow.control.append(power.el);

  const keysLabel = 'Quick ask shortcut';
  const keysRow = row(c, keysLabel, 'Opens the box in any program, and hides it again.');
  keysRow.row.classList.add('set-row-wide');
  keysRow.row.dataset.setting = 'quick-ask-shortcut';
  const keysReset = resetLine(keysLabel, 'Ctrl+Alt+Space', () => change(() => api.quickAskShortcut(state?.defaultShortcut ?? 'Ctrl+Alt+Space')));
  keysRow.text.append(keysReset.el);
  const box = el('div', 'set-buttons');
  const shown = el('kbd', 'set-shortcut');
  const pick = button('Change…');
  const none = button('No shortcut');
  const again = button('Try again');
  box.append(shown, pick, none, again);
  keysRow.control.append(box);
  const line = note(c);
  line.setAttribute('role', 'status');

  async function change(run) {
    if (busy) return;
    busy = true;
    failed = '';
    draw();
    try {
      state = await run();
    } catch (err) {
      failed = errorText(err);
    } finally {
      busy = false;
      draw();
    }
  }

  function draw() {
    const ready = state !== null && !busy;
    power.input.checked = state?.on === true;
    power.input.disabled = !ready;
    onReset.sync(!state?.on);
    onRow.row.classList.toggle('changed', state?.on === true);
    const shortcut = state?.shortcut ?? '';
    if (!choosing) setText(shown, state ? shortcut || 'None' : '…');
    setText(pick, choosing ? 'Cancel' : 'Change…');
    pick.disabled = !ready;
    none.disabled = !ready;
    again.disabled = !ready;
    setHidden(none, choosing || !shortcut);
    setHidden(again, choosing || !canRetry(state));
    setHidden(keysRow.row, Boolean(state?.unsupported));
    const isDefault = !state || shortcut === state.defaultShortcut;
    keysReset.sync(isDefault);
    keysRow.row.classList.toggle('changed', !isDefault);
    const now = shortcutState(state);
    if (choosing) showNote(line, failed || 'Press the new shortcut, for example Ctrl+Alt+Q. Esc cancels.', failed ? 'error' : 'info');
    else showNote(line, failed || now.text, failed ? 'error' : now.kind);
  }

  // ---- choosing: the next combination pressed on this button is the new shortcut ----
  function choose(on) {
    if (choosing === on) return;
    choosing = on;
    failed = '';
    if (on) setText(shown, 'Press keys…');
    shown.classList.toggle('is-choosing', on);
    draw();
  }
  pick.addEventListener('click', () => choose(!choosing));
  pick.addEventListener('blur', () => choose(false));
  pick.addEventListener('keydown', (e) => {
    if (!choosing) return;
    if (e.key === 'Tab' && !e.ctrlKey && !e.altKey) return; // leaves, which cancels
    e.preventDefault();
    e.stopPropagation();
    if (e.key === 'Escape') {
      choose(false);
      return;
    }
    const got = pressed(e);
    if (!got) {
      failed = 'That key can’t be used. Use a letter, a digit, Space, an arrow or a function key.';
      draw();
      return;
    }
    setText(shown, got.text || 'Press keys…');
    if (!got.done) return;
    choose(false);
    change(() => api.quickAskShortcut(got.text));
  });
  // Space and Enter would press the button again when they are let go.
  pick.addEventListener('keyup', (e) => { if (choosing || busy) e.preventDefault(); });
  none.addEventListener('click', () => change(() => api.quickAskShortcut('')));
  again.addEventListener('click', () => change(() => api.quickAskSet(true)));

  async function refresh() {
    if (busy || choosing) return;
    try {
      state = await api.quickAskSettings();
      failed = '';
    } catch (err) {
      failed = errorText(err);
    }
    draw();
  }
  draw();
  return {
    refresh,
    rows: [
      { id: 'quick-ask', label: 'Quick ask', hint: 'A small box over any program, on or off', focus: () => power.input.focus() },
      { id: 'quick-ask-shortcut', label: 'Quick ask shortcut', hint: 'The keys that open the box anywhere', focus: () => (state?.unsupported ? power.input : pick).focus() },
    ],
  };
}
