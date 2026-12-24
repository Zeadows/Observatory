// S18a: what Settings › General says about quick ask and the tray, and how a key press becomes a
// shortcut's text. The rules for what is allowed are the core's (quick_ask/shortcut.rs); this only
// spells what was pressed. Pure: runs under `node --test`.

const NAMED = {
  Space: 'Space', Insert: 'Insert', Home: 'Home', End: 'End', PageUp: 'PageUp', PageDown: 'PageDown',
  ArrowUp: 'Up', ArrowDown: 'Down', ArrowLeft: 'Left', ArrowRight: 'Right', Pause: 'Pause',
};
const MODIFIERS = ['Control', 'Alt', 'Shift', 'Meta', 'OS', 'AltGraph'];

/**
 * What a key press spells while a shortcut is being chosen: { text, done }. `done` is false while
 * only Ctrl, Alt or Shift are held. Null: a key that can't be used. Letters and digits are read
 * from the key itself (`keyCode`), because with Ctrl+Alt `key` may be the character AltGr types.
 */
export function pressed(e) {
  const held = [e.ctrlKey && 'Ctrl', e.altKey && 'Alt', e.shiftKey && 'Shift', e.metaKey && 'Win'].filter(Boolean);
  if (MODIFIERS.includes(e.key)) return { text: held.length ? `${held.join('+')}+…` : '', done: false };
  const code = String(e.code ?? '');
  const plain = (e.keyCode >= 65 && e.keyCode <= 90) || (e.keyCode >= 48 && e.keyCode <= 57)
    ? String.fromCharCode(e.keyCode) : null;
  const key = NAMED[code] ?? (/^F\d{1,2}$/.test(code) ? code : null) ?? plain ?? code.match(/^(?:Key|Digit)([A-Z0-9])$/)?.[1];
  return key ? { text: [...held, key].join('+'), done: true } : null;
}

/** The shortcut row's text: what is set, and whether it works. */
export function shortcutState(q) {
  if (!q) return { text: '', kind: 'info' };
  if (q.unsupported) return { text: q.unsupported, kind: 'info' };
  if (q.on && q.problem) return { text: q.problem, kind: 'error' };
  if (!q.shortcut) return { text: 'No shortcut. Quick ask opens from the command palette and the tray menu.', kind: 'info' };
  return q.note ? { text: q.note, kind: 'warn' } : { text: '', kind: 'info' };
}

/** Whether the saved shortcut is wanted but not registered, so "Try again" makes sense. */
export function canRetry(q) {
  return Boolean(q?.on && q.problem && !q.unsupported);
}

/** Said once after the start, when quick ask is on and its shortcut could not be registered. */
export function startNotice(q) {
  return canRetry(q) ? `Quick ask’s shortcut is off. ${q.problem} Settings › General changes it.` : '';
}
