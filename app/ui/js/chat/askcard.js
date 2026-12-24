// The card shown when the permission engine asks before a lookup ("Ask before each lookup", or
// a saved "ask" rule). It names the tool, every argument and the folder(s) it would reach, and
// offers Deny, Allow once, Allow for this chat and (for a lookup in one folder) Always for this
// folder. A click sends an `observatory:lookup-answer` event (bubbling) that the Chat page
// turns into `chat_lookup_answer` for the chat on screen. "Always" shows a native confirmation
// in Rust before anything is saved. The countdown text is the only thing that changes while
// it waits, once a second, and it stops when the card leaves the page.

import { askToolLabel, askArgRows, askKind, askTitle, secondsLeft } from './askfmt.js';
import { askScopeText, askScopeButtons } from './permfmt.js';
import { askState } from './askstate.js';
import { pluginAskRows, pluginArgRows, outsideText, PLUGIN_ACCESS } from './pluginfmt.js';
import { changeAskTitle, changeAskRows, diffCutText } from './difffmt.js';
import { diffView } from './diffview.js';
import { commandFacts, commandAskText, commandAccessText } from './commandsteps.js';
import { proposalBody } from './memorycard.js';
import { el } from '../dom.js';
import { announce } from '../announce.js';
import { askAnnouncement } from '../announcefmt.js';

const announcedAsks = new Set();

/** D20: what the model wants to send, in a box of its own: a name in it is the model's word, so
 * it never sits among the rows above, which are Observatory's. */
function sentArguments(rows) {
  const box = el('section', 'ask-sent');
  box.setAttribute('aria-label', 'Arguments sent');
  box.append(el('h4', 'ask-sent-head', rows.length ? 'Arguments sent' : 'Arguments sent: none'));
  if (rows.length) {
    const dl = el('dl', 'ask-sent-args');
    for (const [name, value] of rows) dl.append(el('dt', 'mono', name), el('dd', 'mono', value));
    box.append(dl);
  }
  return box;
}

/**
 * The card for a lookup record `{ id, tool, args, status: 'asking', askedAt, timeoutSecs,
 * scope: { folders, canAlways, … } }`.
 */
export function askCard(lookup) {
  // S6b: said once per ask (the card is rebuilt on redraws), at once: the reply waits for it.
  if (lookup.id && !announcedAsks.has(lookup.id)) {
    announcedAsks.add(lookup.id);
    const kind = askKind(lookup);
    announce(askAnnouncement(kind === 'lookup' ? askToolLabel(lookup.tool) : askTitle(lookup), kind), { priority: 'assertive' });
  }
  // H2: a change shows what it would do (its diff) instead of the raw arguments.
  const change = lookup.change && typeof lookup.change === 'object' ? lookup.change : null;
  const command = lookup.scope?.kind === 'command';
  const plugin = lookup.scope?.kind === 'plugin' ? lookup.scope.plugin ?? {} : null; // D20
  const memory = lookup.scope?.kind === 'memory' ? lookup.scope.memory ?? {} : null; // H7
  const card = el('div', change ? 'ask-card ask-change' : 'ask-card');
  card.setAttribute('role', 'group');
  card.setAttribute('aria-label', memory ? 'Save this note to memory?' : `Allow ${askToolLabel(lookup.tool, plugin)}?`);
  card.dataset.lookupId = lookup.id;
  const commandText = command ? commandAskText(lookup.scope) : null;
  const head = el('div', 'ask-head');
  head.append(el('strong', null, change
    ? changeAskTitle(change, askToolLabel(lookup.tool))
    : memory ? 'Save this note to memory?' : commandText ? commandText.title : plugin ? `Allow this plug-in call? ${askToolLabel(lookup.tool, plugin)}` : `Allow this lookup? ${askToolLabel(lookup.tool)}`));
  const rows = memory ? [] : change ? changeAskRows(change) : command ? commandFacts(lookup.args) : plugin ? [] : askArgRows(lookup.args);
  const about = plugin ? pluginAskRows(plugin) : [];
  const dl = el('dl', 'ask-args');
  for (const [k, v] of [...about, ...rows]) dl.append(el('dt', null, k), el('dd', 'mono', v));
  if (!rows.length && !plugin && !memory) dl.append(el('dt', null, 'Arguments'), el('dd', null, 'none'));
  if (!command && !plugin && !memory) dl.append(el('dt', null, 'Where'), el('dd', 'mono', askScopeText(lookup.scope)));
  if (lookup.scope?.remoteOrigin) dl.append(el('dt', null, 'Recipient'), el('dd', 'mono', lookup.scope.remoteOrigin));
  const extra = memory ? proposalBody(memory) : [];
  if (plugin) extra.push(sentArguments(pluginArgRows(lookup.args, plugin.args)));
  const outside = outsideText(lookup.scope);
  if (outside) extra.push(el('p', 'set-note set-note-warn', outside));
  if (plugin) extra.push(el('p', 'ask-note-static', PLUGIN_ACCESS));
  if (commandText?.note) extra.push(el('p', 'ask-note-static', commandText.note));
  if (command) extra.push(el('p', 'ask-note-static', commandAccessText()));
  if (lookup.scope?.rule === 'remoteProjectCheck') {
    extra.push(el('p', 'ask-note-static', 'Approve this run. Project code and its dependencies can change between runs.'));
  }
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
  dl.hidden = !dl.children.length;
  card.append(head, dl, ...extra, note, foot);

  // The card and the bar above the message box share one state (askstate.js).
  const state = askState(lookup);
  const draw = () => {
    for (const b of buttons) b.disabled = state.locked;
    const t = state.timerText();
    if (timer.textContent !== t) timer.textContent = t;
    if (note.textContent !== state.note) note.textContent = state.note;
    note.hidden = !state.note;
  };
  const unsubscribe = state.subscribe(draw);

  // Stops once the card has been on the page and left it, or when the time is up.
  let seen = false;
  const iv = setInterval(() => {
    if (card.isConnected) seen = true;
    else if (seen) {
      clearInterval(iv);
      unsubscribe();
      return;
    }
    draw();
    // The core counts it as Deny and says so.
    if (secondsLeft(lookup.askedAt, lookup.timeoutSecs) <= 0) clearInterval(iv);
  }, 1000);

  const answer = (scope) => state.answer(scope, (detail) => {
    card.dispatchEvent(new CustomEvent('observatory:lookup-answer', { bubbles: true, detail }));
  });
  deny.addEventListener('click', () => answer('deny'));
  for (const b of allows) b.addEventListener('click', () => answer(b.dataset.scope));
  return card;
}
