// What screen-reader users hear for a reply (S6b): started, retrying, failed, too long for the
// context, finished, stopped, not saved. Milestones only, never the reply's words. Pure: runs
// under `node --test`; js/announce.js speaks the result.

import { plainError } from './errorfmt.js';

/**
 * Returns a function `(turn, changed, { title, shown }) → { text, priority, key } | null` for
 * one page. `turn` is chat/stream.js's turn, `changed` the Set applyEvent returned, `title` the
 * chat's title and `shown` whether that chat is on screen. Each milestone is said once per turn.
 */
export function createTurnAnnouncements() {
  const said = new WeakMap(); // turn → Set of milestones already said

  return function turnAnnouncement(turn, changed, { title = '', shown = true } = {}) {
    if (!turn || !changed?.size) return null;
    let done = said.get(turn);
    if (!done) said.set(turn, (done = new Set()));
    const once = (id, text, priority = 'polite', key = 'reply') => {
      if (done.has(id)) return null;
      done.add(id);
      return { text, priority, key };
    };
    const where = !shown && title ? ` in “${title}”` : '';

    if (changed.has('saveFailed')) {
      return once('notSaved', `Reply${where} not saved. ${plainError(turn.saveError, 'The reason is shown under the reply.')}`, 'assertive');
    }
    if (turn.error && !done.has('failed')) {
      if (turn.overflow) {
        return once('failed', `This chat${where} is too long for the model’s context, so nothing was sent. `
          + 'Ways to continue are shown under your message.', 'assertive');
      }
      return once('failed', `Reply${where} failed. ${plainError(turn.error)}`, 'assertive');
    }
    if (changed.has('saved') || (changed.has('finished') && turn.phase === 'finished')) {
      if (done.has('failed')) return null;
      if (turn.reason === 'cancelled') return once('ended', `Reply${where} stopped. What it wrote so far is kept.`);
      if (turn.reason === 'failed') return once('ended', `Reply${where} failed.`, 'assertive');
      return once('ended', `Reply${where} finished.`);
    }
    if (changed.has('status') && turn.notice && turn.retries?.length) {
      // Each attempt is new news ("2 of 3", "3 of 3"); a newer one replaces a queued older one.
      const n = turn.retries.length;
      return once(`retry-${n}`, turn.notice, 'polite', 'retry');
    }
    if (changed.has('start') && shown) return once('start', 'Reply started.');
    return null;
  };
}

/** What a permission ask card says when it appears (chat/askcard.js). */
export function askAnnouncement(what, kind = 'lookup') {
  const asking = {
    change: `make a change: ${what}`,
    command: `run a command: ${what}`,
    plugin: `call a plug-in: ${what}`,
    memory: `save a note for future chats: ${what}`,
    lookup: `look something up${what ? ` (${what})` : ''}`,
  }[kind];
  return `The model is asking to ${asking}. Allow or deny it above the message box, or in the card in the reply.`;
}
