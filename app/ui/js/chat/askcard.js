// The Allow / Deny card shown when "Ask before each lookup" is on and the model wants to look
// something up. It names the tool and every argument. A click sends an
// `observatory:lookup-answer` event (bubbling) that the Chat page turns into
// `chat_lookup_answer` for the chat on screen. The countdown text is the only thing that
// changes while it waits, once a second, and it stops when the card leaves the page.

import { askToolLabel, askArgRows, secondsLeft, countdownText } from './askfmt.js';

function el(tag, className, text) {
  const e = document.createElement(tag);
  if (className) e.className = className;
  if (text !== undefined) e.textContent = text;
  return e;
}

/** The card for a lookup record `{ id, tool, args, status: 'asking', askedAt, timeoutSecs }`. */
export function askCard(lookup) {
  const card = el('div', 'ask-card');
  card.setAttribute('role', 'group');
  card.setAttribute('aria-label', `Allow ${askToolLabel(lookup.tool)}?`);
  card.dataset.lookupId = lookup.id;
  const head = el('div', 'ask-head');
  head.append(el('strong', null, `Allow this lookup? ${askToolLabel(lookup.tool)}`));
  const rows = askArgRows(lookup.args);
  const dl = el('dl', 'ask-args');
  for (const [k, v] of rows) dl.append(el('dt', null, k), el('dd', 'mono', v));
  if (!rows.length) dl.append(el('dt', null, 'Arguments'), el('dd', null, 'none'));
  const foot = el('div', 'ask-foot');
  const timer = el('span', 'ask-timer num');
  const deny = el('button', 'btn', 'Deny');
  deny.type = 'button';
  const allow = el('button', 'btn btn-primary', 'Allow');
  allow.type = 'button';
  foot.append(timer, deny, allow);
  card.append(head, dl, foot);

  // Stops once the card has been on the page and left it, or when the time is up.
  let iv = 0;
  let seen = false;
  const tick = () => {
    if (card.isConnected) seen = true;
    else if (seen) {
      clearInterval(iv);
      return;
    }
    const left = secondsLeft(lookup.askedAt, lookup.timeoutSecs);
    const t = countdownText(left);
    if (timer.textContent !== t) timer.textContent = t;
    if (left <= 0) clearInterval(iv); // the core counts it as Deny and says so
  };
  tick();
  iv = setInterval(tick, 1000);

  const answer = (ok) => {
    deny.disabled = true;
    allow.disabled = true;
    timer.textContent = ok ? 'Allowed. Running it…' : 'Denied. Telling the model…';
    clearInterval(iv);
    card.dispatchEvent(new CustomEvent('observatory:lookup-answer', {
      bubbles: true,
      detail: {
        lookupId: lookup.id,
        allow: ok,
        /** Called when the core said nothing was waiting any more. */
        stale: () => { timer.textContent = 'This lookup is no longer waiting.'; },
        failed: (text) => {
          timer.textContent = text;
          deny.disabled = false;
          allow.disabled = false;
        },
      },
    }));
  };
  deny.addEventListener('click', () => answer(false));
  allow.addEventListener('click', () => answer(true));
  return card;
}
