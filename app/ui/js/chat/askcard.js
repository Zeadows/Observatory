// The card shown when the permission engine asks before a lookup ("Ask before each lookup", or
// a saved "ask" rule). It names the tool, every argument and the folder(s) it would reach, and
// offers Deny, Allow once, Allow for this chat and (for a lookup in one folder) Always for this
// folder. A click sends an `observatory:lookup-answer` event (bubbling) that the Chat page
// turns into `chat_lookup_answer` for the chat on screen. "Always" shows a native confirmation
// in Rust before anything is saved. The countdown text is the only thing that changes while
// it waits, once a second, and it stops when the card leaves the page.

import { askToolLabel, askArgRows, secondsLeft, countdownText } from './askfmt.js';
import { askScopeText, askScopeButtons, answeredText } from './permfmt.js';
import { changeAskTitle, changeAskRows, diffCutText } from './difffmt.js';
import { diffView } from './diffview.js';
import { commandFacts, COMMAND_ACCESS } from './commandsteps.js';
import { el } from '../dom.js';
import { announce } from '../announce.js';
import { askAnnouncement } from '../announcefmt.js';

const announcedAsks = new Set();

/**
 * The card for a lookup record `{ id, tool, args, status: 'asking', askedAt, timeoutSecs,
 * scope: { folders, canAlways, … } }`.
 */
export function askCard(lookup) {
  // S6b: said once per ask (the card is rebuilt on redraws), at once: the reply waits for it.
  if (lookup.id && !announcedAsks.has(lookup.id)) {
    announcedAsks.add(lookup.id);
    announce(askAnnouncement(askToolLabel(lookup.tool)), { priority: 'assertive' });
  }
  // H2: a change shows what it would do (its diff) instead of the raw arguments.
  const change = lookup.change && typeof lookup.change === 'object' ? lookup.change : null;
  const command = lookup.scope?.kind === 'command';
  const card = el('div', change ? 'ask-card ask-change' : 'ask-card');
  card.setAttribute('role', 'group');
  card.setAttribute('aria-label', `Allow ${askToolLabel(lookup.tool)}?`);
  card.dataset.lookupId = lookup.id;
  const head = el('div', 'ask-head');
  head.append(el('strong', null, change
    ? changeAskTitle(change, askToolLabel(lookup.tool))
    : lookup.scope?.canTrustProject ? 'Trust this project to run its tests, builds and code checks?'
      : command ? 'Allow this command?' : `Allow this lookup? ${askToolLabel(lookup.tool)}`));
  const rows = change ? changeAskRows(change) : command ? commandFacts(lookup.args) : askArgRows(lookup.args);
  const dl = el('dl', 'ask-args');
  for (const [k, v] of rows) dl.append(el('dt', null, k), el('dd', 'mono', v));
  if (!rows.length) dl.append(el('dt', null, 'Arguments'), el('dd', null, 'none'));
  if (!command) dl.append(el('dt', null, 'Where'), el('dd', 'mono', askScopeText(lookup.scope)));
  const extra = [];
  if (command) extra.push(el('p', 'ask-note-static', COMMAND_ACCESS));
  if (change) {
    extra.push(diffView(change));
    const cut = diffCutText(change);
    if (cut) extra.push(el('p', 'ask-note-static', cut));
    extra.push(el('p', 'ask-note-static', 'Nothing is changed until you allow it. A checkpoint is kept, so you can undo it from the reply.'));
  }
  const foot = el('div', 'ask-foot');
  const timer = el('span', 'ask-timer num');
  const deny = el('button', 'btn', 'Deny');
  deny.type = 'button';
  const allows = askScopeButtons(lookup.tool, lookup.scope).map((s, i) => {
    const b = el('button', i === 0 ? 'btn btn-primary' : 'btn', s.label);
    b.type = 'button';
    b.title = s.title;
    b.dataset.scope = s.scope;
    return b;
  });
  const buttons = [deny, ...allows];
  foot.append(timer, ...buttons);
  // Why an answer did not go through (a declined confirmation, say); the countdown goes on.
  const note = el('p', 'ask-note');
  note.hidden = true;
  note.setAttribute('role', 'status');
  card.append(head, dl, ...extra, note, foot);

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

  const setDisabled = (v) => {
    for (const b of buttons) b.disabled = v;
  };
  const answer = (scope) => {
    const ok = scope !== 'deny';
    setDisabled(true);
    note.hidden = true;
    // "Always" waits for the confirmation window; the countdown keeps running meanwhile.
    if (scope === 'always') {
      note.textContent = 'Waiting for your confirmation…';
      note.hidden = false;
    } else {
      timer.textContent = answeredText(scope);
      clearInterval(iv);
    }
    card.dispatchEvent(new CustomEvent('observatory:lookup-answer', {
      bubbles: true,
      detail: {
        lookupId: lookup.id,
        allow: ok,
        scope: ok ? scope : 'once',
        /** Called when the core said nothing was waiting any more. */
        stale: () => {
          clearInterval(iv);
          note.hidden = true;
          timer.textContent = 'This lookup is no longer waiting.';
        },
        /** Called once the core took the answer. */
        done: () => {
          clearInterval(iv);
          note.hidden = true;
          timer.textContent = answeredText(scope);
        },
        failed: (text) => {
          note.textContent = text;
          note.hidden = false;
          setDisabled(false);
          clearInterval(iv);
          iv = setInterval(tick, 1000);
          tick();
        },
      },
    }));
  };
  deny.addEventListener('click', () => answer('deny'));
  for (const b of allows) b.addEventListener('click', () => answer(b.dataset.scope));
  return card;
}
