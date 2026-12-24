// Changing a setting right in its box: a real text box, number box or list opened exactly over
// the field that is drawn there, so the keyboard, spelling, selection and screen readers work as
// anywhere else. It follows the view while that moves, and is gone when it loses focus.

import { el } from '../dom.js';
import { FIELD_TEXT_PX, numberText, stepNumber } from './wffield.js';
import { isListed, isPicked } from './wfsources.js';

const LEAST_PX = 12;

/**
 * `host` holds the canvas, `canvas` is the graph's. `setValue(node, setting, value, { live })`
 * keeps a value. `command(id)` runs an editor command (Ctrl+Enter, Ctrl+S from a text box).
 */
export function createInline({ host, canvas, sources, setValue, command, failed }) {
  let open = null; // { node, field, input, finish }
  // A list needs something to hang on: this empty element lies over the field.
  const anchor = el('div', 'wf-anchor');
  anchor.tabIndex = -1;
  anchor.addEventListener('focus', () => canvas.canvas.focus());
  host.append(anchor);

  const place = (node, r, target, grow) => {
    const { scale, offset } = canvas.ds;
    const x = (node.pos[0] + r.x + offset[0]) * scale;
    const y = (node.pos[1] + r.y + offset[1]) * scale;
    const w = Math.max(r.w * scale, grow?.w ?? 0);
    const h = Math.max(r.h * scale, grow?.h ?? 0);
    target.style.left = `${Math.round(x)}px`;
    target.style.top = `${Math.round(y)}px`;
    target.style.width = `${Math.round(w)}px`;
    target.style.height = `${Math.round(h)}px`;
  };

  function follow() {
    if (!open) return;
    const { node, field, input } = open;
    if (!node.graph || node.flags.collapsed) {
      open.finish();
      return;
    }
    const px = Math.max(LEAST_PX, FIELD_TEXT_PX * canvas.ds.scale);
    input.style.fontSize = `${px}px`;
    input.style.setProperty('--wf-zoom', String(canvas.ds.scale));
    place(node, field.rect(), input, field.tall ? { w: 220, h: 90 } : { w: 120, h: 24 });
  }

  function openInput(node, field) {
    const { setting } = field;
    const tall = setting.field === 'text';
    const number = field.dragged;
    const input = el(tall ? 'textarea' : 'input', `wf-inline${tall ? '' : ' wf-inline-line'}`);
    if (!tall) input.type = 'text';
    if (number) input.inputMode = 'decimal';
    input.value = number ? numberText(setting, field.value) : field.value;
    input.placeholder = setting.hint || '';
    input.spellcheck = tall;
    input.setAttribute('aria-label', `${node.title}: ${setting.label}`);
    if (setting.id === 'pattern' || setting.id === 'path') input.spellcheck = false;
    let done = false;
    const read = () => {
      if (!number) return input.value;
      const n = Number(input.value.trim().replace(',', '.'));
      return input.value.trim() && Number.isFinite(n) ? n : null;
    };
    const finish = ({ focus = false } = {}) => {
      if (done) return;
      done = true;
      const value = read();
      open = null;
      input.remove();
      if (node.graph && value !== null) setValue(node, setting, value);
      canvas.setDirty(true, true);
      if (focus) canvas.canvas.focus();
    };
    input.addEventListener('input', () => {
      const value = read();
      input.classList.toggle('is-wrong', value === null);
      if (value !== null && !number) setValue(node, setting, value, { live: true });
    });
    input.addEventListener('blur', () => finish());
    input.addEventListener('keydown', (e) => {
      if (e.isComposing) return;
      const ctrl = e.ctrlKey || e.metaKey;
      if (e.key === 'Escape' || (e.key === 'Enter' && !tall && !ctrl)) {
        e.preventDefault();
        e.stopPropagation();
        finish({ focus: true });
      } else if (ctrl && (e.key === 'Enter' || e.key.toLowerCase() === 's')) {
        e.preventDefault();
        e.stopPropagation();
        finish({ focus: true });
        command(e.key === 'Enter' ? 'run' : 'save');
      } else if (number && (e.key === 'ArrowUp' || e.key === 'ArrowDown')) {
        e.preventDefault();
        const value = read();
        if (value !== null) input.value = numberText(setting, stepNumber(setting, value, (e.key === 'ArrowUp' ? 1 : -1) * (e.shiftKey ? 10 : 1)));
      }
    });
    // The wheel scrolls long words; over words that fit, it zooms the canvas as everywhere else.
    input.addEventListener('wheel', (e) => {
      if (e.ctrlKey || input.scrollHeight <= input.clientHeight + 1) canvas.processMouseWheel(e);
      else e.stopPropagation();
    }, { passive: false });
    open = { node, field, input, finish };
    host.append(input);
    follow();
    input.focus();
    if (tall) input.setSelectionRange(input.value.length, input.value.length);
    else input.select();
    canvas.setDirty(true, false);
  }

  /** Opens what changes `field`: at once for a toggle, else a box, a list or the file dialog. */
  async function openField(node, field) {
    const { setting } = field;
    open?.finish();
    if (setting.field === 'toggle') {
      setValue(node, setting, !field.value);
    } else if (isPicked(setting)) {
      try {
        const pick = await sources.pickPath(setting);
        if (pick && node.graph) setValue(node, setting, pick);
      } catch (err) {
        failed('choose that', err);
      }
    } else if (isListed(setting)) {
      place(node, field.rect(), anchor);
      sources.openList(setting, field.value, anchor, (value) => { if (node.graph) setValue(node, setting, value); }, () => {
        if (!host.contains(document.activeElement)) canvas.canvas.focus();
      });
    } else if (setting.field !== 'shown') {
      openInput(node, field);
    }
  }

  return {
    openField,
    follow,
    finish: () => open?.finish(),
    isOpen: () => open !== null,
    isEditing: (node, field) => open?.node === node && open.field === field,
  };
}
