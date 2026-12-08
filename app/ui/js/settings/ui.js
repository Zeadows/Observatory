// Building blocks for the Skills and Developer tabs: the same cards, rows, switches and notes
// as pages/settings.js (LOCAL's settings/ui.js), shared so those tabs can live in their own
// modules. Text nodes only.

export function el(tag, className, text) {
  const e = document.createElement(tag);
  if (className) e.className = className;
  if (text !== undefined && text !== null) e.textContent = text;
  return e;
}

export function setText(node, text) {
  if (node.textContent !== text) node.textContent = text;
}

export function setHidden(node, hidden) {
  if (node.hidden !== hidden) node.hidden = hidden;
}

export function button(label, className = 'btn') {
  const b = el('button', className, label);
  b.type = 'button';
  return b;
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
  if (!text) return;
  setText(p, text);
  const cls = `set-note set-note-${kind}`;
  if (p.className !== cls) p.className = cls;
}
