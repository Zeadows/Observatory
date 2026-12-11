// S10: the generation speed the Monitor strip and the pop-out Monitor show: live while a reply
// is being written, then Ollama's own figure for the last reply. Fed by the Chat page's stream
// events (chat/turns.js calls noteGenerationEvent); no extra request to Ollama or the core.
//
// Live speed is an estimate: Ollama streams about one token per piece, so pieces per second
// since the first one is close to tokens per second. The finished reply's figure is Ollama's
// count (eval_count / eval_duration, `decode_tokens_per_sec`), so it replaces the estimate.
// Pure: no DOM; runs under `node --test`.

import { normalizeStats } from './chat/chatfmt.js';

/** The live estimate needs this long after the first piece before it says anything. */
export const LIVE_AFTER_MS = 1000;

const finite = (v) => typeof v === 'number' && Number.isFinite(v);

/**
 * A tracker for one page. `now()` is a millisecond clock (performance.now in the page).
 * `note(turnKey, ev, model)` takes one stream event; `current()` is
 * { model, tokensPerSec, live, exact, at } or null before any reply; `subscribe(fn)` calls
 * `fn(current)` after each change that matters (at most what the caller throttles).
 */
export function createSpeedTracker({ now = () => performance.now(), wall = () => Date.now() } = {}) {
  const turns = new Map(); // turnKey → { model, firstAt, pieces }
  const latestExact = new Map();
  let current = null;
  const subs = new Set();

  function emit() {
    for (const fn of subs) fn(current);
  }

  function liveRate(t, at) {
    const ms = at - t.firstAt;
    if (t.pieces < 2 || ms < LIVE_AFTER_MS) return null;
    return (t.pieces - 1) / (ms / 1000);
  }

  function note(turnKey, ev, model = null) {
    if (!ev || typeof ev !== 'object') return;
    const at = now();
    switch (ev.type) {
      case 'text_delta':
      case 'reasoning_delta': {
        if (!ev.text) return;
        let t = turns.get(turnKey);
        if (!t) {
          t = { model, firstAt: at, pieces: 0 };
          turns.set(turnKey, t);
        }
        t.pieces += 1;
        const rate = liveRate(t, at);
        if (rate !== null) {
          current = { model: t.model, tokensPerSec: rate, live: true, exact: false, at: wall() };
          emit();
        }
        return;
      }
      case 'turn_finished': {
        const t = turns.get(turnKey);
        turns.delete(turnKey);
        const exact = normalizeStats(ev.stats)?.tokensPerSec;
        if (finite(exact) && exact > 0) {
          current = { model: t?.model ?? model, tokensPerSec: exact, live: false, exact: true, at: wall() };
          if (current.model) {
            latestExact.delete(current.model);
            latestExact.set(current.model, current);
            if (latestExact.size > 128) latestExact.delete(latestExact.keys().next().value);
          }
        } else if (t && liveRate(t, at) !== null) {
          // No figure from Ollama (stopped early, an error): keep the estimate, not live any more.
          current = { model: t.model, tokensPerSec: liveRate(t, at), live: false, exact: false, at: wall() };
        } else if (current?.live) {
          current = { ...current, live: false };
        } else {
          return;
        }
        emit();
        return;
      }
      default:
    }
  }

  /** A turn that ended without `turn_finished` (interrupted, deleted): it is no longer live. */
  function end(turnKey) {
    if (!turns.delete(turnKey) || !current?.live) return;
    current = { ...current, live: false };
    emit();
  }

  return {
    note,
    end,
    current: () => current,
    latestExact: (model) => latestExact.get(model) ?? null,
    /** Sets the speed from outside (the pop-out gets it from the main window). */
    set(value) {
      current = value && finite(value.tokensPerSec) ? { ...value } : null;
      emit();
    },
    subscribe(fn) {
      subs.add(fn);
      return () => subs.delete(fn);
    },
  };
}

/** The one tracker of the main window, fed by chat/turns.js. */
export const generationSpeed = createSpeedTracker();

/** chat/turns.js: one stream event of the reply `turnKey` (any object identifying it). */
export function noteGenerationEvent(turnKey, ev, model) {
  generationSpeed.note(turnKey, ev, model);
}

/** chat/turns.js: the reply `turnKey` ended without its `turn_finished`. */
export function endGeneration(turnKey) {
  generationSpeed.end(turnKey);
}
