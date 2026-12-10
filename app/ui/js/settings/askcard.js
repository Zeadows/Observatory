// Settings › Developer › "Ask before each lookup": when on, every lookup the model wants to
// make pauses the reply and shows an ask card in the chat (principle 10: you stay in charge
// of what is read). Off by default. Saved as Observatory's own `askBeforeLookup` key.
//
// S2b: it goes through the permission engine (`permission_set_ask`). Turning it on applies at
// once; turning it off lets lookups run without asking, so Rust shows a native confirmation
// first (and refuses it while that window isn't available).

import { card, row, toggle, note, showNote } from './ui.js';
import { resetLine } from './resetrow.js';
import { toast } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';

/** Adds the card to the Developer panel. Returns { sync, focus }. */
export function buildAskCard(panel, settings) {
  const box = card(panel, 'Approving lookups');
  const r = row(box, 'Ask before each lookup',
    'The reply pauses before every lookup and asks you: Deny, Allow once, Allow for this chat, or Always for this folder. '
    + 'Deny tells the model it was refused. No answer within 5 minutes counts as deny. Turning this off asks you to confirm.');
  r.row.dataset.setting = 'ask-before-lookup';
  const problem = note(box);
  let saving = false;

  async function setAsk(on) {
    if (saving) return;
    saving = true;
    sync();
    showNote(problem, on ? null : 'Waiting for your confirmation…');
    try {
      const state = await settings.api.permissionSetAsk(on, null);
      showNote(problem, null);
      settings.adopt(state?.settings);
    } catch (err) {
      showNote(problem, errorText(err), 'warn');
      toast(errorText(err), { kind: 'error' });
    }
    saving = false;
    sync();
  }

  const sw = toggle('Ask before each lookup', (v) => setAsk(v));
  const reset = resetLine('Ask before each lookup', 'Off', () => setAsk(false));
  r.text.append(reset.el);
  r.control.append(sw.el);

  function sync() {
    const s = settings.current;
    const on = s?.askBeforeLookup === true;
    sw.input.checked = on;
    sw.input.disabled = !s || saving;
    reset.sync(!on);
    r.row.classList.toggle('changed', on);
  }
  sync();
  return { sync, focus: () => sw.input.focus() };
}
