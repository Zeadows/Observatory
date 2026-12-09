// Screen-reader announcements (S6b, review 05 A3/S4). One polite and one assertive live region
// for the whole window; every page speaks through `announce`, never through its own region.
//
//   announce('Reply finished.');                                  // polite: waits its turn
//   announce('Reply failed. Ollama stopped.', { priority: 'assertive' });
//   announce('Ollama is busy, retrying (2 of 3)…', { key: 'retry' }); // a newer one replaces it
//
// It is rate-limited so a stream cannot flood a screen reader: per region at most one message
// every POLITE_GAP_MS (polite) or ASSERTIVE_GAP_MS (assertive); the same text again within
// REPEAT_MS is dropped; queued messages with the same `key` keep only the newest; at most
// MAX_QUEUE wait (the oldest goes first). Never pass reply text token by token: announce
// milestones (started, finished, failed). Toasts (chat/dialog.js) and the topbar status
// (shell.js) already go through here.
//
// For S6a and later stages: import { announce } from '../announce.js' and call it at the
// milestone; text only (it is written with textContent).

export const POLITE_GAP_MS = 1500;
export const ASSERTIVE_GAP_MS = 400;
export const REPEAT_MS = 4000;
export const MAX_QUEUE = 3;
const CLEAR_MS = 60; // empty the region first, so the same words are read again later

/**
 * The rate limiter, without the DOM (tests drive it with a fake clock). `write(priority, text)`
 * puts the words on the page. Returns { say(text, { priority, key }), queued(priority) }.
 */
export function createAnnouncer({
  write, now = () => Date.now(), setTimer = setTimeout, clearTimer = clearTimeout,
  politeGapMs = POLITE_GAP_MS, assertiveGapMs = ASSERTIVE_GAP_MS, repeatMs = REPEAT_MS, maxQueue = MAX_QUEUE,
} = {}) {
  const channels = {
    polite: { gap: politeGapMs, last: -Infinity, queue: [], timer: 0, recent: new Map() },
    assertive: { gap: assertiveGapMs, last: -Infinity, queue: [], timer: 0, recent: new Map() },
  };

  function recentlySaid(ch, text, t) {
    for (const [said, at] of ch.recent) if (t - at >= repeatMs) ch.recent.delete(said);
    return ch.recent.has(text);
  }

  function emit(priority, ch, item) {
    const t = now();
    ch.last = t;
    ch.recent.set(item.text, t);
    write(priority, item.text);
  }

  function pump(priority) {
    const ch = channels[priority];
    ch.timer = 0;
    if (!ch.queue.length) return;
    const wait = ch.last + ch.gap - now();
    if (wait > 0) {
      ch.timer = setTimer(() => pump(priority), wait);
      return;
    }
    emit(priority, ch, ch.queue.shift());
    if (ch.queue.length) ch.timer = setTimer(() => pump(priority), ch.gap);
  }

  return {
    say(text, { priority = 'polite', key = null } = {}) {
      const words = String(text ?? '').replace(/\s+/g, ' ').trim();
      if (!words) return false;
      const p = priority === 'assertive' ? 'assertive' : 'polite';
      const ch = channels[p];
      const t = now();
      if (recentlySaid(ch, words, t) || ch.queue.some((q) => q.text === words)) return false;
      const item = { text: words, key };
      if (key !== null) {
        const at = ch.queue.findIndex((q) => q.key === key);
        if (at >= 0) {
          ch.queue[at] = item;
          return true;
        }
      }
      if (!ch.queue.length && !ch.timer && t - ch.last >= ch.gap) {
        emit(p, ch, item);
        return true;
      }
      ch.queue.push(item);
      while (ch.queue.length > maxQueue) ch.queue.shift();
      if (!ch.timer) pump(p);
      return true;
    },
    queued(priority = 'polite') {
      return channels[priority].queue.map((q) => q.text);
    },
    cancel() {
      for (const ch of Object.values(channels)) {
        if (ch.timer) clearTimer(ch.timer);
        ch.timer = 0;
        ch.queue = [];
      }
    },
  };
}

let shared = null;

function region(priority) {
  const id = `announce-${priority}`;
  let r = document.getElementById(id);
  if (!r) {
    r = document.createElement('div');
    r.id = id;
    r.className = 'visually-hidden';
    r.setAttribute('aria-live', priority);
    r.setAttribute('aria-atomic', 'true');
    // role=status / role=alert would make some readers speak twice; aria-live alone is enough.
    document.body.append(r);
  }
  return r;
}

const writeTimers = { polite: 0, assertive: 0 }; // the pending CLEAR_MS writes, so cancel can stop them

function domWrite(priority, text) {
  const r = region(priority);
  r.textContent = '';
  clearTimeout(writeTimers[priority]);
  writeTimers[priority] = setTimeout(() => {
    writeTimers[priority] = 0;
    r.textContent = text;
  }, CLEAR_MS);
}

/** Drops every queued message and any write still waiting, and empties both regions. */
export function cancelAnnouncements() {
  shared?.cancel();
  if (typeof document === 'undefined') return;
  for (const priority of ['polite', 'assertive']) {
    clearTimeout(writeTimers[priority]);
    writeTimers[priority] = 0;
    const r = document.getElementById(`announce-${priority}`);
    if (r) r.textContent = '';
  }
}

/** Says `text` to screen-reader users (see the top of this file). Safe without a document. */
export function announce(text, options = {}) {
  if (typeof document === 'undefined') return false;
  if (!shared) {
    shared = createAnnouncer({ write: domWrite });
    region('polite');
    region('assertive');
  }
  return shared.say(text, options);
}

/** Creates both live regions early, so the first message is not missed (main.js calls it). */
export function startAnnouncer() {
  announce('');
  if (typeof document !== 'undefined') {
    region('polite');
    region('assertive');
  }
}
