// The Settings page's building blocks (LOCAL's settings/ui.js): buttons, cards, rows, switches,
// notes and the reset control, shared by every tab (pages/settings.js and settings/*). Text
// nodes only.

import { el, setText, setHidden } from '../dom.js';
import { svgIcon } from '../icons.js';
import { announce } from '../announce.js';
import { syncErrorDetails } from '../errorview.js';

export function button(label, className = 'btn') {
  const b = el('button', className, label);
  b.type = 'button';
  return b;
}

const RESET_ICON = ['M4 12a8 8 0 1 0 2.3-5.7', 'M4 4v5h5'];

/**
 * The one reset control every settings tab uses: a small "↺ Reset" button that is only there
 * while the value differs from its default. Returns { el, show(changed, title?) }.
 */
export function resetButton(label, onClick) {
  const b = el('button', 'btn btn-small btn-reset');
  b.type = 'button';
  b.append(svgIcon(RESET_ICON), el('span', '', label));
  b.hidden = true;
  b.addEventListener('click', () => onClick(b));
  return {
    el: b,
    show(changed, title = null) {
      setHidden(b, !changed);
      const t = title ?? label;
      if (b.title !== t) b.title = t;
    },
  };
}

export function card(parent, title, description) {
  const s = el('section', 'set-card');
  if (title) s.append(el('h3', 'set-card-title', title));
  if (description) s.append(el('p', 'set-desc', description));
  parent.append(s);
  return s;
}

export function row(parent, label, help) {
  const r = el('div', 'set-row');
  const text = el('div', 'set-row-text');
  const l = el('div', 'set-label', label);
  text.append(l);
  let helpEl = null;
  if (help !== undefined) {
    helpEl = el('div', 'set-help', help);
    text.append(helpEl);
  }
  const control = el('div', 'set-control');
  r.append(text, control);
  parent.append(r);
  return { row: r, text, control, label: l, help: helpEl };
}

export function toggle(label, onChange) {
  const lab = el('label', 'switch');
  const input = document.createElement('input');
  input.type = 'checkbox';
  input.setAttribute('role', 'switch');
  input.setAttribute('aria-label', label);
  const slider = el('span', 'switch-slider');
  slider.setAttribute('aria-hidden', 'true');
  lab.append(input, slider);
  input.addEventListener('change', () => onChange(input.checked, input));
  return { el: lab, input };
}

/** A note line (info, warn or error) that starts hidden. */
export function note(parent) {
  const p = el('p', 'set-note');
  p.hidden = true;
  parent.append(p);
  return p;
}

export function showNote(p, text, kind = 'info') {
  setHidden(p, !text);
  syncErrorDetails(p, kind === 'error' || kind === 'warn' ? text : null); // cut errors: "Show details"
  if (!text) return;
  // S6b: a new error note is said at once; other notes are read where they are.
  if (kind === 'error' && p.textContent !== text) announce(text, { priority: 'assertive' });
  setText(p, text);
  const cls = `set-note set-note-${kind}`;
  if (p.className !== cls) p.className = cls;
}

/** A form dialog: fields above, a size line, an error line and Cancel / Save. */
export function formDialog(title, sub) {
  const dlg = el('dialog', 'dialog form-dialog');
  const form = el('form', 'dialog-box');
  form.method = 'dialog';
  form.noValidate = true;
  form.append(el('h2', null, title));
  if (sub) form.append(el('p', 'dialog-message', sub));
  const fields = el('div', 'form-fields');
  const count = el('p', 'set-help num form-count');
  const error = el('p', 'set-note set-note-error');
  error.hidden = true;
  error.setAttribute('role', 'alert');
  const actions = el('div', 'dialog-actions');
  const cancel = button('Cancel');
  const ok = el('button', 'btn btn-primary', 'Save');
  ok.type = 'submit';
  actions.append(cancel, ok);
  form.append(fields, count, error, actions);
  dlg.append(form);
  cancel.addEventListener('click', () => dlg.close());
  dlg.addEventListener('close', () => dlg.remove());
  document.body.append(dlg);
  return { dlg, form, fields, count, error, ok };
}

export function field(parent, label, control, help) {
  const f = el('label', 'dialog-field');
  f.append(el('span', null, label), control);
  if (help) f.append(el('span', 'set-help', help));
  parent.append(f);
  return control;
}

export function input(value, maxLength) {
  const i = document.createElement('input');
  i.type = 'text';
  i.value = value ?? '';
  i.maxLength = maxLength;
  i.spellcheck = false;
  return i;
}

export function textarea(value, maxLength, rows) {
  const t = el('textarea', 'set-textarea mono');
  t.value = value ?? '';
  t.maxLength = maxLength;
  t.rows = rows;
  t.spellcheck = true;
  return t;
}
