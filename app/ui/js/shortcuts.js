// The keyboard shortcut list: a card in Settings › Interface and a dialog from the palette
// ("Keyboard shortcuts"). The list itself is in settings/interfacefmt.js. Text nodes only.

import { shortcutList } from './settings/interfacefmt.js';
import { sendKeyNow } from './settings/interface.js';

function keysEl(keys) {
  const span = document.createElement('span');
  span.className = 'shortcut-keys';
  keys.split(' / ').forEach((alt, i) => {
    if (i) span.append(document.createTextNode(' / '));
    alt.split('+').forEach((k, j) => {
      if (j) span.append(document.createTextNode('+'));
      const kbd = document.createElement('kbd');
      kbd.textContent = k;
      span.append(kbd);
    });
  });
  return span;
}

/** Fills `host` with the shortcut groups (replacing what was there). */
export function renderShortcuts(host, sendKey = sendKeyNow()) {
  const key = `shortcuts:${sendKey}`;
  if (host.dataset.key === key) return;
  host.dataset.key = key;
  const parts = [];
  for (const [group, items] of shortcutList(sendKey)) {
    const h = document.createElement('h4');
    h.className = 'shortcut-group';
    h.textContent = group;
    const dl = document.createElement('dl');
    dl.className = 'shortcut-list';
    for (const [keys, what] of items) {
      const dt = document.createElement('dt');
      dt.append(keysEl(keys));
      const dd = document.createElement('dd');
      dd.textContent = what;
      dl.append(dt, dd);
    }
    parts.push(h, dl);
  }
  host.replaceChildren(...parts);
}

/** The shortcuts in a dialog; Esc or Close closes it. */
export function openShortcuts() {
  const dlg = document.createElement('dialog');
  dlg.className = 'dialog shortcuts-dialog';
  const form = document.createElement('form');
  form.method = 'dialog';
  form.className = 'dialog-box';
  const h = document.createElement('h2');
  h.textContent = 'Keyboard shortcuts';
  const body = document.createElement('div');
  body.className = 'shortcuts-body';
  renderShortcuts(body);
  const note = document.createElement('p');
  note.className = 'dialog-message';
  note.textContent = 'The send key can be changed in Settings › Interface.';
  const actions = document.createElement('div');
  actions.className = 'dialog-actions';
  const close = document.createElement('button');
  close.type = 'submit';
  close.className = 'btn btn-primary';
  close.textContent = 'Close';
  actions.append(close);
  form.append(h, body, note, actions);
  dlg.append(form);
  dlg.addEventListener('click', (e) => { if (e.target === dlg) dlg.close(); });
  dlg.addEventListener('close', () => dlg.remove());
  document.body.append(dlg);
  dlg.showModal();
  close.focus();
}
