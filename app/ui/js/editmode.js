// S12b: the "Edit appearance" mode, started from Settings › Appearance or Ctrl+K.
//
// The live app stays as it is and keeps running. A bar at the bottom lists the areas of the
// window (S12a's data-area map, js/appearance.js); pointing at an area outlines it, and clicking
// it (or its button in the bar, with Enter) opens a small panel next to it with only that area's
// colours and sizes. Changes show at once. Undo/redo, Cancel (back to how it was when the mode
// began), "Save as theme…" and Done. "Pick with the pointer" can be switched off so the app can
// be used normally while a panel stays open. Nothing can be dragged.
//
// Keyboard: Tab or the arrow keys move between the area buttons (the area is outlined), Enter
// opens its panel, Esc closes the panel and then leaves (keeping the changes, as Done does).
// Ctrl+Z / Ctrl+Y undo and redo. The bar and panel are labelled for screen readers, and every
// move respects reduced motion (transitions use --dur).

import { AREA_TOKENS, AREAS, TOKEN_SPECS, editableTokens } from './appearance.js';
import { parseColour, toHex, sizeValue, baseTheme, freeName } from './settings/appearancefmt.js';
import { createHistory, placePanel, nextIndex } from './editmodefmt.js';
import { el, setText, setHidden } from './dom.js';
import { announce } from './announce.js';
import { toast, promptDialog } from './chat/dialog.js';
import { errorText } from './chat/chatfmt.js';
import { themeOf } from './settings/prefs.js';

const HOVER = 'ae-hover';
const PICKED = 'ae-picked';

function areaEl(area) {
  return document.querySelector(`[data-area="${area}"]`);
}
function shown(node) {
  if (!node || node.closest('[hidden]')) return false;
  const r = node.getBoundingClientRect();
  return r.width > 0 && r.height > 0;
}

/**
 * `settings`: the shared store; `appearance`: settings/appearanceapply.js; `navigate(id, then)`
 * from the shell. Returns { enter(), active() }.
 */
export function createEditMode({ settings, appearance, navigate }) {
  let on = false;
  let history = null;
  let bar = null;
  let panel = null;
  let openArea = null;
  let picking = true;
  let hovered = null;
  let returnFocus = null;
  const areaButtons = new Map();
  let undoBtn;
  let redoBtn;
  let pickBtn;
  let status;

  const draft = () => history.now();
  function show() {
    appearance.preview(draft());
    undoBtn.disabled = !history.canUndo();
    redoBtn.disabled = !history.canRedo();
    if (panel && openArea) syncPanel();
  }
  function change(tokens) {
    if (history.set(tokens)) show();
  }

  function outline(node) {
    if (hovered === node) return;
    hovered?.classList.remove(HOVER);
    hovered = node;
    node?.classList.add(HOVER);
  }

  // ---- the bar ------------------------------------------------------------------------------
  function buildBar() {
    bar = el('div', 'ae-bar');
    bar.setAttribute('role', 'toolbar');
    bar.setAttribute('aria-label', 'Edit appearance');
    const title = el('span', 'ae-title', 'Edit appearance');
    const areas = el('div', 'ae-areas');
    areas.setAttribute('role', 'group');
    areas.setAttribute('aria-label', 'Areas of the window');
    for (const area of AREAS) {
      if (!editableTokens(area).length) continue;
      const b = el('button', 'ae-area-btn', AREA_TOKENS[area].label);
      b.type = 'button';
      b.dataset.for = area;
      b.setAttribute('aria-label', `${AREA_TOKENS[area].label}: edit its colours and sizes`);
      b.setAttribute('aria-haspopup', 'dialog');
      b.addEventListener('click', () => openPanel(area));
      b.addEventListener('focus', () => outline(shown(areaEl(area)) ? areaEl(area) : null));
      b.addEventListener('mouseenter', () => outline(shown(areaEl(area)) ? areaEl(area) : null));
      areas.append(b);
      areaButtons.set(area, b);
    }
    areas.addEventListener('keydown', (e) => {
      const list = [...areaButtons.values()].filter((b) => !b.disabled);
      const i = list.indexOf(document.activeElement);
      const n = nextIndex(e.key, i < 0 ? 0 : i, list.length);
      if (n === null) return;
      e.preventDefault();
      list[n].focus();
    });
    const tools = el('div', 'ae-tools');
    pickBtn = el('button', 'btn btn-small', 'Pick with the pointer');
    pickBtn.type = 'button';
    pickBtn.setAttribute('aria-pressed', 'true');
    pickBtn.title = 'When on, a click on the window picks an area. Turn it off to use Observatory normally while you edit.';
    pickBtn.addEventListener('click', () => {
      picking = !picking;
      pickBtn.setAttribute('aria-pressed', String(picking));
      document.documentElement.classList.toggle('is-ae-picking', picking);
      if (!picking) outline(null);
      announce(picking ? 'Click any area to edit it.' : 'Pointer picking is off: Observatory works normally.');
    });
    undoBtn = el('button', 'btn btn-small', 'Undo');
    undoBtn.type = 'button';
    undoBtn.setAttribute('aria-keyshortcuts', 'Control+Z');
    undoBtn.addEventListener('click', () => { if (history.undo()) { show(); announce('Undone.'); } });
    redoBtn = el('button', 'btn btn-small', 'Redo');
    redoBtn.type = 'button';
    redoBtn.setAttribute('aria-keyshortcuts', 'Control+Y');
    redoBtn.addEventListener('click', () => { if (history.redo()) { show(); announce('Redone.'); } });
    const cancel = el('button', 'btn btn-small', 'Cancel');
    cancel.type = 'button';
    cancel.title = 'Put everything back as it was when you started editing';
    cancel.addEventListener('click', () => leave(false));
    const saveAs = el('button', 'btn btn-small', 'Save as theme…');
    saveAs.type = 'button';
    saveAs.addEventListener('click', saveAsTheme);
    const done = el('button', 'btn btn-small btn-primary', 'Done');
    done.type = 'button';
    done.title = 'Keep these changes (Esc does the same)';
    done.addEventListener('click', () => leave(true));
    tools.append(pickBtn, undoBtn, redoBtn, cancel, saveAs, done);
    status = el('span', 'ae-status visually-hidden');
    status.setAttribute('role', 'status');
    bar.append(title, areas, tools, status);
    document.body.append(bar);
  }

  // ---- the panel ----------------------------------------------------------------------------
  function closePanel({ focus = true } = {}) {
    if (!panel) return;
    const area = openArea;
    panel.remove();
    panel = null;
    openArea = null;
    document.querySelector(`.${PICKED}`)?.classList.remove(PICKED);
    for (const b of areaButtons.values()) b.setAttribute('aria-expanded', 'false');
    if (focus && area) areaButtons.get(area)?.focus();
  }

  let rows = [];
  function openPanel(area) {
    closePanel({ focus: false });
    const target = areaEl(area);
    openArea = area;
    panel = el('div', 'ae-panel');
    panel.setAttribute('role', 'dialog');
    panel.setAttribute('aria-modal', 'false');
    const titleId = `ae-panel-title-${area}`;
    panel.setAttribute('aria-labelledby', titleId);
    const head = el('div', 'ae-panel-head');
    const title = el('h2', 'ae-panel-title', AREA_TOKENS[area].label);
    title.id = titleId;
    const close = el('button', 'icon-btn small ae-panel-close', '×');
    close.type = 'button';
    close.setAttribute('aria-label', `Close the ${AREA_TOKENS[area].label} panel`);
    close.addEventListener('click', () => closePanel());
    head.append(title, close);
    const body = el('div', 'ae-panel-body');
    rows = editableTokens(area).map((token) => tokenRow(token));
    body.append(...rows.map((r) => r.el));
    const warn = el('ul', 'ae-warn');
    warn.setAttribute('role', 'status');
    panel.append(head, body, warn);
    document.body.append(panel);
    target?.classList.add(PICKED);
    areaButtons.get(area)?.setAttribute('aria-expanded', 'true');
    syncPanel();
    place();
    rows[0]?.focus();
    announce(`${AREA_TOKENS[area].label}: ${rows.length} settings. Esc closes the panel.`);
  }

  function place() {
    if (!panel || !openArea) return;
    const target = areaEl(openArea);
    const r = shown(target) ? target.getBoundingClientRect() : bar.getBoundingClientRect();
    const { left, top } = placePanel(r, panel.offsetWidth, panel.offsetHeight, window.innerWidth, window.innerHeight - bar.offsetHeight);
    panel.style.left = `${Math.round(left)}px`;
    panel.style.top = `${Math.round(top)}px`;
  }

  function tokenRow(token) {
    const spec = TOKEN_SPECS[token];
    const wrap = el('div', 'ae-row');
    const id = `ae-${token.slice(2)}`;
    const label = el('label', 'ae-label', spec.label);
    label.htmlFor = id;
    const reset = el('button', 'btn-link ae-reset', 'Reset');
    reset.type = 'button';
    reset.setAttribute('aria-label', `Reset ${spec.label} to the theme’s own`);
    reset.addEventListener('click', () => {
      const next = draft();
      delete next[token];
      change(next);
    });
    let input;
    let text = null;
    if (spec.kind === 'colour') {
      input = document.createElement('input');
      input.type = 'color';
      input.id = id;
      text = document.createElement('input');
      text.type = 'text';
      text.className = 'set-input ae-hex';
      text.maxLength = 24;
      text.spellcheck = false;
      text.setAttribute('aria-label', `${spec.label} as #rrggbb`);
      input.addEventListener('input', () => {
        text.value = input.value;
        appearance.preview({ ...draft(), [token]: input.value });
      });
      input.addEventListener('change', () => change({ ...draft(), [token]: input.value }));
      text.addEventListener('change', () => {
        const c = parseColour(text.value);
        text.toggleAttribute('aria-invalid', !c);
        if (!c) {
          setText(status, `${spec.label}: use a colour such as #5fd1bf.`);
          announce(`${spec.label}: use a colour such as #5fd1bf.`, { priority: 'assertive' });
          return;
        }
        change({ ...draft(), [token]: toHex(c) });
      });
    } else {
      input = document.createElement('input');
      input.type = 'range';
      input.id = id;
      input.min = String(spec.min);
      input.max = String(Math.min(spec.max, spec.min + 400));
      input.step = '1';
      text = document.createElement('input');
      text.type = 'number';
      text.className = 'set-input ae-num';
      text.min = String(spec.min);
      text.max = String(spec.max);
      text.setAttribute('aria-label', `${spec.label} in pixels`);
      input.addEventListener('input', () => {
        text.value = input.value;
        appearance.preview({ ...draft(), [token]: sizeValue(token, input.value) });
      });
      input.addEventListener('change', () => change({ ...draft(), [token]: sizeValue(token, input.value) }));
      text.addEventListener('change', () => {
        const v = sizeValue(token, text.value);
        if (v) change({ ...draft(), [token]: v });
      });
    }
    const controls = el('div', 'ae-controls');
    controls.append(input, text);
    const top = el('div', 'ae-row-top');
    top.append(label, reset);
    wrap.append(top, controls);
    return {
      el: wrap,
      focus: () => input.focus(),
      sync() {
        const mine = draft()[token];
        setHidden(reset, !mine);
        const now = mine ?? appearance.value(token);
        if (spec.kind === 'colour') {
          const c = parseColour(now, { alpha: true });
          const hex = c ? toHex(c) : '#000000';
          if (input.value !== hex) input.value = hex;
          if (document.activeElement !== text && text.value !== hex) text.value = hex;
        } else {
          const n = parseFloat(String(now));
          if (Number.isFinite(n)) {
            if (document.activeElement !== input && input.value !== String(n)) input.value = String(n);
            if (document.activeElement !== text && text.value !== String(n)) text.value = String(n);
          }
        }
      },
    };
  }

  function syncPanel() {
    for (const r of rows) r.sync();
    const warn = panel?.querySelector('.ae-warn');
    if (!warn) return;
    const list = appearance.warnings({ only: editableTokens(openArea) });
    const key = list.map((w) => w.text).join('\n');
    if (warn.dataset.key !== key) {
      warn.dataset.key = key;
      warn.replaceChildren(...list.map((w) => el('li', 'set-note set-note-warn', w.text)));
    }
    place();
  }

  // ---- pointer picking ------------------------------------------------------------------------
  const inEditor = (node) => Boolean(node?.closest?.('.ae-bar, .ae-panel, dialog'));
  function onOver(e) {
    if (!picking || inEditor(e.target)) return;
    const area = e.target.closest?.('[data-area]');
    outline(area && AREA_TOKENS[area.dataset.area] && editableTokens(area.dataset.area).length ? area : null);
  }
  function onClick(e) {
    if (!picking || inEditor(e.target)) return;
    const area = e.target.closest?.('[data-area]');
    if (!area || !editableTokens(area.dataset.area).length) return;
    // A picking click chooses the area; it does not reach the app.
    e.preventDefault();
    e.stopPropagation();
    openPanel(area.dataset.area);
  }
  function onKey(e) {
    if (document.querySelector('dialog[open]')) return;
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      if (panel) closePanel();
      else leave(true);
      return;
    }
    const typing = e.target.matches?.('input[type="text"], input[type="number"], textarea');
    if (typing || !(e.ctrlKey || e.metaKey) || e.altKey) return;
    const k = e.key.toLowerCase();
    if (k === 'z' && !e.shiftKey) {
      e.preventDefault();
      undoBtn.click();
    } else if (k === 'y' || (k === 'z' && e.shiftKey)) {
      e.preventDefault();
      redoBtn.click();
    }
  }
  const onResize = () => place();

  // ---- entering and leaving -------------------------------------------------------------------
  async function saveAsTheme() {
    const themes = settings.current?.appearance?.themes ?? [];
    const name = (await promptDialog({
      title: 'Save as a theme', label: 'Theme name', confirmLabel: 'Save', maxLength: 60,
      value: freeName(settings.current?.appearance?.themeName || 'My theme', themes.map((t) => t.name)),
    }))?.trim();
    if (!name) return;
    const base = baseTheme(themeOf(settings.current), window.matchMedia?.('(prefers-color-scheme: dark)').matches ?? true);
    const item = { name, base, tokens: draft() };
    try {
      await settings.save({
        appearance: { tokens: draft(), themeName: name, themes: [...themes.filter((t) => t.name.toLowerCase() !== name.toLowerCase()), item] },
      });
      toast(`Saved as the theme “${name}”.`);
      finish();
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
  }

  function finish() {
    on = false;
    closePanel({ focus: false });
    outline(null);
    bar?.remove();
    bar = null;
    areaButtons.clear();
    document.documentElement.classList.remove('is-ae', 'is-ae-picking');
    document.removeEventListener('pointerover', onOver, true);
    document.removeEventListener('click', onClick, true);
    document.removeEventListener('keydown', onKey, true);
    window.removeEventListener('resize', onResize);
    appearance.preview(null);
    returnFocus?.focus?.();
  }

  async function leave(keep) {
    if (keep && history.changed()) {
      try {
        await settings.save({ appearance: { tokens: draft() } });
        toast('Appearance saved. Settings › Appearance resets any part of it.');
      } catch (err) {
        toast(errorText(err), { kind: 'error' });
        return;
      }
    } else if (!keep && history.changed()) {
      announce('Cancelled: everything is back as it was.');
    }
    finish();
  }

  function enter() {
    if (on) {
      bar?.querySelector('.ae-area-btn')?.focus();
      return;
    }
    if (!settings.current) {
      toast('The settings are not loaded yet, so the appearance can’t be edited. Try again in a moment.', { kind: 'error' });
      return;
    }
    returnFocus = document.activeElement;
    // On the Chat page every area can be seen.
    navigate('chat', () => {
      on = true;
      picking = true;
      history = createHistory(appearance.saved());
      document.documentElement.classList.add('is-ae', 'is-ae-picking');
      buildBar();
      for (const [area, b] of areaButtons) {
        const visible = shown(areaEl(area));
        b.disabled = !visible;
        b.title = visible ? '' : 'Not shown on this page right now';
      }
      document.addEventListener('pointerover', onOver, true);
      document.addEventListener('click', onClick, true);
      document.addEventListener('keydown', onKey, true);
      window.addEventListener('resize', onResize);
      show();
      [...areaButtons.values()].find((b) => !b.disabled)?.focus();
      announce('Edit appearance. Tab or the arrow keys move between areas, Enter opens one, Esc leaves and keeps the changes.');
    });
  }

  return { enter, active: () => on };
}
