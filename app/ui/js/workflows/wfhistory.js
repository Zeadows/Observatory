// Undo and redo for the workflow editor: whole documents as text, so a step back is always
// exactly what was there. Pure: no DOM, so it runs under `node --test`.

const MOST_STEPS = 200;
const MOST_CHARS = 40_000_000;
/** Typing in one setting is one step until this much time passes without a change. */
const JOIN_MS = 1500;

/**
 * A history that starts at `state` ({ doc, selected }). `key(doc)` tells a change from none.
 *   push(state, joinKey)  a new step; the same joinKey soon after the last one joins it
 *   undo() / redo()       the state to go to, or null
 *   settle(state)         the step I am at is really this: what came out of loading it
 */
export function createUndo(state, { key, now = () => Date.now() } = {}) {
  const pack = (s) => ({ key: key(s.doc), text: JSON.stringify(s.doc), selected: s.selected ?? [] });
  const unpack = (e) => ({ doc: JSON.parse(e.text), selected: e.selected });
  let steps = [pack(state)];
  let at = 0;
  let join = null;
  let joinedAt = 0;

  function trim() {
    let chars = steps.reduce((n, s) => n + s.text.length, 0);
    while (at > 0 && (steps.length > MOST_STEPS || chars > MOST_CHARS)) {
      chars -= steps.shift().text.length;
      at -= 1;
    }
  }

  return {
    get canUndo() { return at > 0; },
    get canRedo() { return at < steps.length - 1; },
    /** Whether anything changed. */
    push(next, joinKey = null) {
      const entry = pack(next);
      if (entry.key === steps[at].key) return false;
      const joins = joinKey !== null && joinKey === join && at === steps.length - 1 && at > 0 && now() - joinedAt < JOIN_MS;
      steps = steps.slice(0, joins ? at : at + 1);
      steps.push(entry);
      at = steps.length - 1;
      join = joinKey;
      joinedAt = now();
      trim();
      return true;
    },
    settle(state) {
      const entry = pack(state);
      if (entry.key !== steps[at].key) steps[at] = entry;
    },
    undo() {
      if (at === 0) return null;
      join = null;
      at -= 1;
      return unpack(steps[at]);
    },
    redo() {
      if (at >= steps.length - 1) return null;
      join = null;
      at += 1;
      return unpack(steps[at]);
    },
  };
}
