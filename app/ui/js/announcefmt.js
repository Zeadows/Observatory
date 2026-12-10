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
export function askAnnouncement(toolLabel) {
  const what = toolLabel ? ` (${toolLabel})` : '';
  return 'The model is asking to look something up' + what + '. Allow or deny it in the card under the reply.';
}

/**
 * A long job's progress as milestones (Settings › Data import): a new phase, then every
 * quarter of the way. `{ mark, text }`; say it only when `mark` differs from the last one said.
 */
export function progressMilestone(ev) {
  if (!ev || typeof ev !== 'object') return null;
  if (ev.phase === 'backup') return { mark: 'backup', text: 'Backing up your data before the import.' };
  if (ev.phase === 'settings') return { mark: 'settings', text: 'Importing settings.' };
  const what = ev.phase === 'uploads' ? 'Attached files' : 'Chats';
  const total = Math.max(0, Number(ev.total) || 0);
  const done = Math.min(total, Math.max(0, Number(ev.done) || 0));
  if (!total) return { mark: `${ev.phase}:start`, text: `${what}: starting.` };
  const quarter = Math.floor((done / total) * 4);
  return { mark: `${ev.phase}:${quarter}`, text: `${what}: ${done.toLocaleString('en-GB')} of ${total.toLocaleString('en-GB')} done.` };
}
