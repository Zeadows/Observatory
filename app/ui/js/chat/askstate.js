// One waiting step, one answer. The card in the reply and the bar above the message box both
// show the same state and answer through it, so Allow or Deny acts once and updates both.
// No DOM: the caller sends the answer on (`send`), so this runs under `node --test`.

import { answeredText } from './permfmt.js';
import { askKind, secondsLeft, countdownText } from './askfmt.js';

const asks = new Map(); // lookup id → state

/** The shared state of `lookup`'s approval (made on first use). */
export function askState(lookup) {
  const known = asks.get(lookup.id);
  if (known) return known;
  const listeners = new Set();
  const changed = () => { for (const fn of [...listeners]) fn(); };
  const state = {
    locked: false, // an answer is on its way, or nothing is waiting any more
    status: null, // shown in place of the countdown once answered
    note: '', // why an answer did not go through
    /** The countdown, or what became of the answer. */
    timerText(now = Date.now()) {
      return state.status ?? countdownText(secondsLeft(lookup.askedAt, lookup.timeoutSecs, now));
    },
    subscribe(fn) {
      listeners.add(fn);
      fn();
      return () => listeners.delete(fn);
    },
    /** Answers once: 'deny' or an allow scope. `send(detail)` hands it to the Chat page. */
    answer(scope, send) {
      if (state.locked) return false;
      const allow = scope !== 'deny';
      state.locked = true;
      // "Always" waits for the confirmation window; the countdown keeps running meanwhile.
      state.note = scope === 'always' ? 'Waiting for your confirmation…' : '';
      state.status = scope === 'always' ? null : answeredText(scope, askKind(lookup));
      changed();
      send({
        lookupId: lookup.id,
        allow,
        scope: allow ? scope : 'once',
        /** Called when the core said nothing was waiting any more. */
        stale: () => {
          state.note = '';
          state.status = `This ${askKind(lookup) === 'memory' ? 'note' : askKind(lookup)} is no longer waiting.`;
          changed();
        },
        /** Called once the core took the answer. */
        done: () => {
          state.note = '';
          state.status = answeredText(scope, askKind(lookup));
          changed();
        },
        failed: (text) => {
          state.note = text;
          state.status = null;
          state.locked = false;
          changed();
        },
      });
      return true;
    },
  };
  asks.set(lookup.id, state);
  return state;
}
