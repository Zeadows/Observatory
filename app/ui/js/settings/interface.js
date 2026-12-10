// Applies Settings › Interface to the page: text size and density become `data-*` attributes
// on <html> (tokens.css scales the type and spacing tokens from them), the send key is read by
// the composer, and the key hint under the composer follows the send key. S11: "Render maths"
// and "Colour code" go to chat/richtext.js. S12a: the chat width becomes `data-chat-width`, and
// with the default text size the text grows a little on large windows (autoTextScale, written as
// `--t-scale` on <html>; a text size the user picked is left alone). The last choice is cached so
// the next start looks right before the settings arrive from Rust.

import { interfaceOf, composerHint, INTERFACE_DEFAULTS, autoTextScale, hiddenChips } from './interfacefmt.js';
import { setRichText } from '../chat/richtext.js';
import { SIDEBAR_START_KEY } from '../sidebar.js';

const CACHE_KEY = 'observatory.interface';

function setData(root, key, value, defaultValue) {
  if (value === defaultValue) {
    if (key in root.dataset) delete root.dataset[key];
  } else if (root.dataset[key] !== value) {
    root.dataset[key] = value;
  }
}

/** Writes the hint under the composer ("Enter to send · Shift+Enter for a new line"). */
function renderHint(mode) {
  const host = document.querySelector('.composer-keys');
  if (!host || host.dataset.mode === mode) return;
  host.dataset.mode = mode;
  const parts = [document.createTextNode(' ')];
  composerHint(mode).forEach(([keys, words], i) => {
    if (i) parts.push(document.createTextNode(' · '));
    const k = document.createElement('kbd');
    k.textContent = keys;
    parts.push(k, document.createTextNode(` ${words}`));
  });
  parts.push(document.createTextNode('.'));
  host.replaceChildren(...parts);
}

// ---- S12a: larger text on large windows, only with the default text size ----
let autoText = false;
let autoFrame = 0;
function scaleText() {
  autoFrame = 0;
  const root = document.documentElement;
  if (!autoText) {
    root.style.removeProperty('--t-scale');
    return;
  }
  const scale = autoTextScale(window.innerWidth);
  // 1 needs no inline value: tokens.css's own --t-scale is 1.
  if (scale === 1) root.style.removeProperty('--t-scale');
  else if (root.style.getPropertyValue('--t-scale') !== String(scale)) root.style.setProperty('--t-scale', String(scale));
}
let watching = false;
function watchWidth() {
  if (watching) return;
  watching = true;
  window.addEventListener('resize', () => {
    if (!autoFrame) autoFrame = requestAnimationFrame(scaleText);
  });
}

function apply(ui) {
  const root = document.documentElement;
  setData(root, 'textSize', ui.textSize, INTERFACE_DEFAULTS.textSize);
  setData(root, 'chatWidth', ui.chatWidth, INTERFACE_DEFAULTS.chatWidth);
  autoText = ui.textSize === INTERFACE_DEFAULTS.textSize;
  watchWidth();
  scaleText();
  setData(root, 'density', ui.density, INTERFACE_DEFAULTS.density);
  setData(root, 'sendKey', ui.sendKey, INTERFACE_DEFAULTS.sendKey);
  setData(root, 'composerHint', ui.composerHint ? 'on' : 'off', 'on');
  // S12b: font, line spacing, motion and the bounded layout choices (tokens.css, shell.css).
  setData(root, 'font', ui.fontFamily, INTERFACE_DEFAULTS.fontFamily);
  setData(root, 'lineSpacing', ui.lineSpacing, INTERFACE_DEFAULTS.lineSpacing);
  setData(root, 'motion', ui.motion, INTERFACE_DEFAULTS.motion);
  setData(root, 'sidebarSide', ui.sidebarSide, INTERFACE_DEFAULTS.sidebarSide);
  setData(root, 'statusChip', ui.statusChip, INTERFACE_DEFAULTS.statusChip);
  setData(root, 'stripPlace', ui.stripPlace, INTERFACE_DEFAULTS.stripPlace);
  setData(root, 'chipsHidden', hiddenChips(ui), '');
  // How the sidebar starts next time (sidebar.js reads it before the settings arrive).
  try { localStorage.setItem(SIDEBAR_START_KEY, ui.sidebarStart); } catch { /* preference only */ }
  renderHint(ui.sendKey);
  setRichText({ math: ui.renderMaths, code: ui.colourCode });
}

/** Applies the interface settings from a settings object (or the defaults). */
export function applyInterface(settings) {
  const ui = interfaceOf(settings);
  apply(ui);
  try { localStorage.setItem(CACHE_KEY, JSON.stringify(ui)); } catch { /* preference only */ }
}

/** Applies the choice saved last time at once, before the settings arrive. */
export function applyCachedInterface() {
  let cached = null;
  try { cached = JSON.parse(localStorage.getItem(CACHE_KEY) || 'null'); } catch { /* preference only */ }
  apply(interfaceOf({ interface: cached }));
}

/** The send key in force now ('enter' | 'ctrl-enter'). */
export function sendKeyNow() {
  return document.documentElement.dataset.sendKey === 'ctrl-enter' ? 'ctrl-enter' : 'enter';
}
