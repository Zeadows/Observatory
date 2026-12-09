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
