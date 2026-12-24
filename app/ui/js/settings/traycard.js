// S18a: Settings › General › Closing the window: "Keep running in the tray when I close the
// window", off by default. The state is the core's ({ keepRunning, shown, problem }): only it
// knows whether this desktop shows a tray icon. Text nodes only.

import { button, card, row, toggle, note, showNote } from './ui.js';
import { resetLine } from './resetrow.js';
import { errorText } from '../chat/chatfmt.js';
import { setHidden } from '../dom.js';

/** Builds the card in `panel`. Returns { refresh, rows } (rows: for the command palette). */
export function buildTrayCard(panel, api) {
  const c = card(panel, 'Closing the window');
  c.id = 'tray-card';
  const label = 'Keep running in the tray when I close the window';
  const r = row(c, label,
    'Replies, quick ask and Local AI go on, and Observatory’s icon in the tray brings the window back. Quit in the tray or in the File menu ends Observatory and everything it started. While this is off, closing the window does that.');
  r.row.dataset.setting = 'tray';
  let state = null;
  let busy = false;
  let failed = '';
  const keep = toggle(label, (on) => set(on));
  const reset = resetLine(label, 'Off', () => set(false));
  const again = button('Try again');
  again.addEventListener('click', () => set(true));
  r.text.append(reset.el);
  r.control.append(again, keep.el);
  const line = note(c);
  line.setAttribute('role', 'status');

  async function set(on) {
    if (busy) return;
    busy = true;
    failed = '';
    draw();
    try {
      state = await api.traySet(on);
    } catch (err) {
      failed = errorText(err);
    } finally {
      busy = false;
      draw();
    }
  }

  function draw() {
    const on = state?.keepRunning === true;
    keep.input.checked = on;
    keep.input.disabled = state === null || busy;
    again.disabled = busy;
    setHidden(again, !(on && state.problem));
    reset.sync(!on);
    r.row.classList.toggle('changed', on);
    const problem = on ? state.problem ?? '' : '';
    showNote(line, failed || problem, failed ? 'error' : 'warn');
  }

  async function refresh() {
    if (busy) return;
    try {
      state = await api.trayStatus();
      failed = '';
    } catch (err) {
      failed = errorText(err);
    }
    draw();
  }
  draw();
  return {
    refresh,
    rows: [{ id: 'tray', label, hint: 'Closing the window hides it instead of ending Observatory', focus: () => keep.input.focus() }],
  };
}
