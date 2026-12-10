// S12b: the "Edit appearance" mode's pure parts: the undo/redo history of token drafts, where
// an area's panel goes, and the next area for the arrow keys. Runs under `node --test`.

/** At most this many steps can be undone. */
export const MAX_HISTORY = 100;

/**
 * Undo and redo over token maps. `start` is the draft when the mode began. Returns
 * { now(), set(tokens), undo(), redo(), canUndo(), canRedo(), changed() }; `set` with the
 * same tokens as now adds no step.
 */
export function createHistory(start) {
  const same = (a, b) => {
    const x = Object.entries(a);
    return x.length === Object.keys(b).length && x.every(([k, v]) => b[k] === v);
  };
  const first = { ...(start ?? {}) };
  let now = { ...first };
  const back = [];
  const ahead = [];
  return {
    now: () => ({ ...now }),
    set(tokens) {
      const next = { ...tokens };
      if (same(next, now)) return false;
      back.push(now);
      if (back.length > MAX_HISTORY) back.shift();
      ahead.length = 0;
      now = next;
      return true;
    },
    undo() {
      if (!back.length) return false;
      ahead.push(now);
      now = back.pop();
      return true;
    },
    redo() {
      if (!ahead.length) return false;
      back.push(now);
      now = ahead.pop();
      return true;
    },
    canUndo: () => back.length > 0,
    canRedo: () => ahead.length > 0,
    /** Whether the draft differs from where the mode began. */
    changed: () => !same(now, first),
    start: () => ({ ...first }),
  };
}

/**
 * Where a panel `w`×`h` goes next to an area's box `r` ({ left, top, right, bottom }) inside a
 * `vw`×`vh` window: to the right if it fits, else to the left, else below, else above, else
 * over the area's corner; always kept `gap` px inside the window. Returns { left, top }.
 */
export function placePanel(r, w, h, vw, vh, gap = 12) {
  const clampX = (x) => Math.max(gap, Math.min(x, vw - w - gap));
  const clampY = (y) => Math.max(gap, Math.min(y, vh - h - gap));
  if (r.right + gap + w + gap <= vw) return { left: r.right + gap, top: clampY(r.top) };
  if (r.left - gap - w >= gap) return { left: r.left - gap - w, top: clampY(r.top) };
  if (r.bottom + gap + h + gap <= vh) return { left: clampX(r.left), top: r.bottom + gap };
  if (r.top - gap - h >= gap) return { left: clampX(r.left), top: r.top - gap - h };
  return { left: clampX(r.left + gap), top: clampY(r.top + gap) };
}

/** The index the arrow keys move to among `n` areas (wrapping), or null for other keys. */
export function nextIndex(key, i, n) {
  const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[key];
  if (key === 'Home') return 0;
  if (key === 'End') return n - 1;
  if (!step || n <= 0) return null;
  return (i + step + n) % n;
}
