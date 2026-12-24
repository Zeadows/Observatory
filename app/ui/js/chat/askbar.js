// The approval bar pinned above the message box: the step the shown chat's reply is waiting on,
// with Deny, Allow and "Show details". The full card in the reply stays as the record; both
// answer through askstate.js, so one answer acts once and updates both.
//
// Nothing here is focused or bound to a key on its own, so a key or click meant for something
// else cannot approve: a new step ignores clicks for a moment, a held key does not repeat, and
// focus left in the bar moves off the buttons when the next step arrives.

import { askKind, askTitle, askWhere, askNotes } from './askfmt.js';
import { watchOverflow } from './memorycard.js';
import { askScopeButtons } from './permfmt.js';
import { askState } from './askstate.js';
import { el, setText, setHidden } from '../dom.js';

const ARM_MS = 400; // a click this soon after a step appears was aimed at something else
const POINT_MS = 2000; // how long "Show details" highlights the card

/**
 * `after`: the element the bar follows (it sits just above the message box). `scroller`: the
 * conversation, which the Chat page listens on for answers. `view()`: the ChatView on screen.
 */
export function startAskBar({ after, scroller, input, view }) {
  const bar = el('div', 'ask-bar');
  bar.id = 'chat-ask-bar';
  bar.hidden = true;
  bar.tabIndex = -1;
  bar.setAttribute('role', 'group');
  const title = el('strong', 'ask-bar-title');
  const count = el('span', 'ask-bar-count');
  const timer = el('span', 'ask-bar-timer num');
  const where = el('span', 'ask-bar-where');
  // Recipient and "may have changed" warning, as the full card says them.
  const warn = el('span', 'ask-bar-where ask-bar-warn');
  // H7: a note that doesn't fit here can't be saved from here: its end would be out of sight.
  const tooLong = el('span', 'ask-bar-where ask-bar-warn', 'This note is too long to show here. Choose Show details, and scroll to read all of it.');
  tooLong.hidden = true;
  const note = el('p', 'ask-note');
  note.setAttribute('role', 'status');
  const text = el('div', 'ask-bar-text');
  text.append(title, count, timer, where, warn, tooLong);
  const button = (className, label) => {
    const b = el('button', className, label);
    b.type = 'button'; // inside the composer's form: never its submit button
    return b;
  };
  const details = button('btn btn-small ask-bar-details', 'Show details');
  const deny = button('btn btn-small', 'Deny');
  const allow = button('btn btn-small btn-primary', 'Allow');
  const actions = el('div', 'ask-bar-actions');
  actions.append(details, deny, allow);
  bar.append(text, actions, note);
  after.after(bar);

  let shown = null; // the lookup in the bar
  let shownAt = 0;
  let unsubscribe = () => {};
  let unwatch = [];
  let timerId = 0;

  /** For a proposed note: Save is offered only while all of the text is in view. */
  const fit = () => {
    const cut = askKind(shown) === 'memory' && [where, warn].some((box) => box.over);
    if (cut && document.activeElement === allow) bar.focus();
    setHidden(allow, cut);
    setHidden(tooLong, !cut);
  };
  const watch = () => {
    unwatch.forEach((end) => end());
    const isNote = askKind(shown) === 'memory';
    unwatch = isNote ? [where, warn].map((box) => watchOverflow(box, (over) => { box.over = over; if (shown) fit(); })) : [];
    fit();
  };

  const draw = () => {
    if (!shown) return;
    const state = askState(shown);
    setText(timer, state.timerText());
    deny.disabled = state.locked;
    allow.disabled = state.locked;
    setText(note, state.note);
    setHidden(note, !state.note);
  };

  const answer = (scope) => {
    if (!shown || Date.now() - shownAt < ARM_MS) return;
    // Answering disables the buttons, which would drop keyboard focus to the page.
    if (bar.contains(document.activeElement)) bar.focus();
    askState(shown).answer(scope, (detail) => {
      scroller.dispatchEvent(new CustomEvent('observatory:lookup-answer', { bubbles: true, detail }));
    });
  };
  deny.addEventListener('click', () => answer('deny'));
  allow.addEventListener('click', () => { if (!allow.hidden) answer(allow.dataset.scope); });
  bar.addEventListener('keydown', (e) => {
    if (e.repeat && (e.key === 'Enter' || e.key === ' ')) e.preventDefault();
  });

  details.addEventListener('click', () => {
    const card = shown && view()?.el.querySelector(`.ask-card[data-lookup-id="${CSS.escape(shown.id)}"]`);
    if (!card) return;
    const still = window.matchMedia?.('(prefers-reduced-motion: reduce)').matches;
    card.scrollIntoView({ block: card.offsetHeight > scroller.clientHeight ? 'start' : 'center', behavior: still ? 'auto' : 'smooth' });
    card.tabIndex = -1;
    card.focus({ preventScroll: true });
    card.classList.add('is-pointed');
    setTimeout(() => card.classList.remove('is-pointed'), POINT_MS);
  });

  function hide() {
    if (!shown) return;
    const hadFocus = bar.contains(document.activeElement);
    shown = null;
    unsubscribe();
    unwatch.forEach((end) => end());
    unwatch = [];
    clearInterval(timerId);
    bar.hidden = true;
    if (hadFocus) input.focus();
  }

  /** Shows the first step the chat on screen is waiting on, or nothing. */
  function sync() {
    const waiting = view()?.pendingAsks() ?? [];
    const next = waiting[0];
    if (!next) {
      hide();
      return;
    }
    setText(count, waiting.length > 1 ? `1 of ${waiting.length} waiting` : '');
    setHidden(count, waiting.length < 2);
    if (shown?.id === next.id) return;
    const hadFocus = bar.contains(document.activeElement);
    unsubscribe();
    clearInterval(timerId);
    shown = next;
    shownAt = Date.now();
    const [first] = askScopeButtons(next.tool, next.scope);
    setText(title, askTitle(next));
    setText(where, askWhere(next));
    setHidden(where, !askWhere(next));
    const notes = askNotes(next).join(' ');
    setText(warn, notes);
    setHidden(warn, !notes);
    setText(allow, first.label);
    allow.title = first.title;
    allow.dataset.scope = first.scope;
    bar.setAttribute('aria-label', `Waiting for your approval: ${[askTitle(next), askWhere(next), ...askNotes(next)].filter(Boolean).join(', ')}`);
    bar.hidden = false;
    watch();
    unsubscribe = askState(next).subscribe(draw);
    timerId = setInterval(draw, 1000);
    if (hadFocus) bar.focus();
  }

  return { sync };
}
