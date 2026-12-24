// The canvas's colours, read from the page's own theme tokens (css/tokens.css), so the graph
// follows every theme, the custom ones too. Canvas drawing can't use CSS variables, so they are
// read once here and again when the theme changes.

import { parseColour } from '../settings/appearancefmt.js';

/** Colours a box or group can have: [id, name, token]. */
export const WF_COLOURS = [
  ['red', 'Red', '--code-tag'],
  ['orange', 'Orange', '--series-4'],
  ['yellow', 'Yellow', '--warn'],
  ['green', 'Green', '--ok'],
  ['teal', 'Teal', '--code-type'],
  ['blue', 'Blue', '--info'],
  ['purple', 'Purple', '--code-keyword'],
];

const KIND_TOKENS = {
  text: '--code-string', number: '--code-number', toggle: '--code-tag', list: '--code-function', data: '--code-keyword', any: '--muted',
};

const colourOf = (text) => parseColour(text, { alpha: true });

const css = ([r, g, b, a]) => (a >= 1 ? `rgb(${Math.round(r)}, ${Math.round(g)}, ${Math.round(b)})` : `rgba(${Math.round(r)}, ${Math.round(g)}, ${Math.round(b)}, ${a})`);

/** `share` (0–1) of `b` mixed into `a`. */
export function mixColour(a, b, share) {
  const x = colourOf(a);
  const y = colourOf(b);
  if (!x || !y) return a;
  return css([0, 1, 2].map((i) => x[i] + (y[i] - x[i]) * share).concat(1));
}

export function fadeColour(colour, alpha) {
  const c = colourOf(colour);
  return c ? css([c[0], c[1], c[2], alpha]) : colour;
}

/** The colours and fonts now. `read(name)` gives a CSS variable's value. */
export function readPalette(read) {
  const v = (name, fallback) => {
    const text = read(name)?.trim();
    // var() chains are resolved by the browser; anything else that isn't a plain colour is not used.
    return colourOf(text) ? text : fallback;
  };
  const text = v('--text', '#e6e8eb');
  const box = v('--surface', '#15181d');
  const canvas = v('--bg', '#0f1115');
  const tint = new Map(WF_COLOURS.map(([id, , token]) => [id, v(token, '#8ea2ff')]));
  const kinds = Object.fromEntries(Object.entries(KIND_TOKENS).map(([kind, token]) => [kind, v(token, '#8f97a3')]));
  return {
    canvas,
    dots: mixColour(canvas, text, 0.13),
    box,
    boxTitle: v('--surface-3', '#242a32'),
    boxLine: v('--border-strong', '#313842'),
    field: v('--surface-2', '#1b1f25'),
    fieldLine: mixColour(v('--border-strong', '#313842'), v('--border-field', '#6b7482'), 0.35),
    text,
    text2: v('--text-2', '#b4bac3'),
    muted: v('--muted', '#8f97a3'),
    accent: v('--accent', '#5fd1bf'),
    onAccent: v('--on-accent', '#06201c'),
    ok: v('--ok', '#57d68d'),
    warn: v('--warn', '#f2b84b'),
    bad: v('--bad', '#ff7a7a'),
    info: v('--info', '#8ea2ff'),
    ring: v('--focus-ring', '#5fd1bf'),
    kinds,
    tint,
    font: read('--font')?.trim() || 'sans-serif',
    mono: read('--font-mono')?.trim() || 'monospace',
  };
}

/** Reads the palette now and calls `onChange(palette)` whenever the app's look changes. */
export function watchPalette(onChange) {
  const root = document.documentElement;
  const now = () => {
    const style = getComputedStyle(root);
    return readPalette((name) => style.getPropertyValue(name));
  };
  let queued = false;
  const later = () => {
    if (queued) return;
    queued = true;
    requestAnimationFrame(() => {
      queued = false;
      onChange(now());
    });
  };
  const seen = new MutationObserver(later);
  seen.observe(root, { attributes: true });
  // The custom theme and custom CSS live in <style> elements of the head.
  seen.observe(document.head, { childList: true, subtree: true, characterData: true });
  matchMedia('(prefers-color-scheme: light)').addEventListener('change', later);
  return now();
}
