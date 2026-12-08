// Settings › Developer › "Ask before each lookup": when on, every lookup the model wants to
// make pauses the reply and shows an Allow / Deny card in the chat (principle 10: you stay in
// charge of what is read). Off by default. Saved as Observatory's own `askBeforeLookup` key.

import { card, row, toggle } from './ui.js';
import { resetLine } from './resetrow.js';
import { toast } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';

/** Adds the card to the Developer panel. Returns { sync, focus }. */
export function buildAskCard(panel, settings) {
  const box = card(panel, 'Approving lookups');
  const r = row(box, 'Ask before each lookup',
    'The reply pauses before every lookup and asks you to allow or deny it, naming the tool and what it would read. '
    + 'Deny tells the model it was refused. No answer within 5 minutes counts as deny.');
  r.row.dataset.setting = 'ask-before-lookup';
  const sw = toggle('Ask before each lookup', async (v, input) => {
    try {
      await settings.save({ askBeforeLookup: v });
    } catch (err) {
      input.checked = !v;
      toast(errorText(err), { kind: 'error' });
    }
  });
  const reset = resetLine('Ask before each lookup', 'Off', () => settings.save({ askBeforeLookup: false })
    .catch((err) => toast(errorText(err), { kind: 'error' })));
  r.text.append(reset.el);
  r.control.append(sw.el);

  function sync() {
    const s = settings.current;
    const on = s?.askBeforeLookup === true;
    sw.input.checked = on;
    sw.input.disabled = !s;
    reset.sync(!on);
    r.row.classList.toggle('changed', on);
  }
  sync();
  return { sync, focus: () => sw.input.focus() };
}
