// S10: what Ollama has loaded, asked in one place for everything that shows it in a window: the
// Monitor's "Loaded models" card and the Monitor strip on the Chat page. One `models_loaded`
// call (Ollama's /api/ps, read-only) every 5 s, only while at least one of them is shown and
// the window is visible; each says so with `want(key, on)`. No DOM: runs under `node --test`
// with a fake document and timers.

export const REFRESH_MS = 5000;

/**
 * `fetchLoaded()` resolves the list (`models_loaded`) or rejects with the plain error. State is
 * { known, models, error, at }: `known` false until the first answer, `error` the rejection
 * (then `models` is empty), `at` the time of the last answer (Date.now()).
 */
export function createLoadedSource(fetchLoaded, {
  interval = REFRESH_MS, doc = globalThis.document, timers = globalThis, clock = () => Date.now(),
} = {}) {
  const subs = new Set();
  const wants = new Set();
  let state = { known: false, models: [], error: null, at: null };
  let timer = 0;
  let seq = 0;

  const visible = () => wants.size > 0 && !doc?.hidden;

  function publish(next) {
    state = next;
    for (const fn of subs) fn(state);
  }

  async function refresh() {
    const mine = ++seq;
    try {
      const got = await fetchLoaded();
      if (mine !== seq) return state;
      publish({ known: true, models: Array.isArray(got) ? got : [], error: null, at: clock() });
    } catch (err) {
      if (mine !== seq) return state;
      publish({ known: true, models: [], error: err ?? 'unknown error', at: clock() });
    }
    return state;
  }

  function schedule() {
    timers.clearInterval(timer);
    timer = 0;
    if (!visible()) return;
    refresh();
    timer = timers.setInterval(() => { if (visible()) refresh(); }, interval);
  }
  doc?.addEventListener?.('visibilitychange', schedule);

  return {
    get state() { return state; },
    refresh,
    /** `fn(state)` after every answer (and now, when one is known). Returns the unsubscribe. */
    subscribe(fn) {
      subs.add(fn);
      if (state.known) fn(state);
      return () => subs.delete(fn);
    },
    /** A view that shows the list became shown (`on`) or hidden. A newly shown one asks at once. */
    want(key, on) {
      const had = wants.has(key);
      if (on === had) return;
      if (on) wants.add(key); else wants.delete(key);
      if (on || !wants.size) schedule();
    },
  };
}
