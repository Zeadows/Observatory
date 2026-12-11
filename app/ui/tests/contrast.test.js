// S6b: WCAG contrast of the theme tokens in css/tokens.css, computed from the file itself, so a
// future colour change cannot silently fail AA. Text needs 4.5:1 (WCAG 1.4.3); the focus ring,
// field borders, chart lines and other non-text parts need 3:1 (WCAG 1.4.11, 2.4.13).
// Run: node --test "app/ui/tests/*.test.js"
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const css = (name) => readFileSync(fileURLToPath(new URL(`../css/${name}`, import.meta.url)), 'utf8');
const TOKENS = css('tokens.css');

/** The custom properties declared in the first `{ … }` block after `selector`. */
function block(source, selector) {
  const at = source.indexOf(selector);
  assert.ok(at >= 0, `tokens.css has no block for ${selector}`);
  // S12a: a selector that ends with its own '{' (':root {') starts there; before, the search
  // skipped it and read the next block, so the "dark" theme was really the light one.
  const open = source.indexOf('{', at + selector.length - (selector.endsWith('{') ? 1 : 0));
  const close = source.indexOf('}', open);
  const vars = {};
  for (const m of source.slice(open + 1, close).matchAll(/(--[\w-]+)\s*:\s*([^;]+);/g)) vars[m[1]] = m[2].trim();
  return vars;
}

const DARK = block(TOKENS, ':root {');
// S12b: "System" sets no data-theme, so the system's light block never mixes with a preset.
const LIGHT_SYSTEM = block(TOKENS, ':root:not([data-theme])');
const LIGHT_CHOSEN = block(TOKENS, ':root[data-theme="light"]');
// S12b: the presets of Settings › Appearance; each must pass AA like dark and light.
const PRESETS = ['midnight', 'high-contrast', 'warm'];
const PRESET_BLOCKS = Object.fromEntries(PRESETS.map((p) => [p, block(TOKENS, `:root[data-theme="${p}"]`)]));
// Every theme overrides only colours; everything else comes from the dark block.
const THEMES = {
  dark: DARK,
  light: { ...DARK, ...LIGHT_CHOSEN },
  ...Object.fromEntries(PRESETS.map((p) => [p, { ...DARK, ...PRESET_BLOCKS[p] }])),
};

/** [r, g, b, a] from #rrggbb or rgb(r g b / a); resolves var(--x). */
function colour(theme, value) {
  const v = String(value).trim();
  const ref = /^var\((--[\w-]+)\)$/.exec(v);
  if (ref) return colour(theme, theme[ref[1]]);
  const hex = /^#([0-9a-f]{6})$/i.exec(v);
  if (hex) return [0, 2, 4].map((i) => parseInt(hex[1].slice(i, i + 2), 16)).concat(1);
  const rgb = /^rgb\(\s*(\d+)\s+(\d+)\s+(\d+)\s*(?:\/\s*([\d.]+))?\s*\)$/.exec(v);
  if (rgb) return [Number(rgb[1]), Number(rgb[2]), Number(rgb[3]), rgb[4] === undefined ? 1 : Number(rgb[4])];
  throw new Error(`not a colour: ${value}`);
}

/** A translucent colour painted over an opaque one. */
function over(top, under) {
  const a = top[3];
  return [0, 1, 2].map((i) => top[i] * a + under[i] * (1 - a)).concat(1);
}

function luminance([r, g, b]) {
  const lin = (c) => { const s = c / 255; return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4; };
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
}

export function ratio(a, b) {
  const x = luminance(a);
  const y = luminance(b);
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
}

/** Contrast of `fg` on `bg` in `theme`; either may be a token, a colour or [colour, underToken]. */
function contrast(themeName, fg, bg) {
  const theme = THEMES[themeName];
  const solid = (c) => (Array.isArray(c) ? over(colour(theme, c[0]), colour(theme, c[1])) : colour(theme, c));
  return ratio(solid(fg), solid(bg));
}

const SURFACES = ['var(--bg)', 'var(--bg-rail)', 'var(--surface)', 'var(--surface-2)', 'var(--surface-3)'];
const MAIN_SURFACES = SURFACES.slice(0, 4); // where status words and links appear
const SHELL_SURFACES = ['var(--bg-titlebar)', 'var(--bg-sidebar)', 'var(--bg-composer)', 'var(--bg-hover)', 'var(--bg-selected)', 'var(--bg-chip-hover)'];

// [foreground, backgrounds, minimum, what it is]
const PAIRS = [
  ['var(--text)', SURFACES, 4.5, 'body text'],
  ['var(--text-2)', SURFACES, 4.5, 'secondary text'],
  ['var(--muted)', SURFACES, 4.5, 'hints, "Default: …" lines, timestamps, group headings'],
  ['var(--accent)', MAIN_SURFACES, 4.5, 'links, the active tab and other accent text'],
  ['var(--accent)', [['var(--accent-soft)', 'var(--surface)'], ['var(--accent-soft)', 'var(--bg)']], 4.5, 'the selected tab or result (accent on its soft wash)'],
  ['var(--on-accent)', ['var(--accent)'], 4.5, 'primary buttons'],
  ['var(--on-bad)', ['var(--bad)'], 4.5, 'danger buttons ("Delete all chats")'],
  ['var(--ok)', MAIN_SURFACES, 4.5, 'success text'],
  ['var(--warn)', MAIN_SURFACES, 4.5, 'warning text'],
  ['var(--bad)', MAIN_SURFACES, 4.5, 'error text'],
  ['var(--bad)', [['rgb(255 122 122 / .1)', 'var(--bg)'], ['rgb(255 122 122 / .08)', 'var(--surface)']], 4.5, 'error banners and notes'],
  ['var(--info)', MAIN_SURFACES, 4.5, 'the Experimental badge'],
  ['var(--focus-ring)', SURFACES, 3, 'the keyboard focus ring'],
  ['var(--border-field)', ['var(--bg)', 'var(--surface)', 'var(--surface-2)'], 3, 'text box and list borders'],
  ['var(--series-1)', ['var(--surface)'], 3, 'chart line 1'],
  ['var(--series-2)', ['var(--surface)'], 3, 'chart line 2'],
  ['var(--series-3)', ['var(--surface)'], 3, 'chart line 3'],
  ['var(--series-4)', ['var(--surface)'], 3, 'chart line 4'],
  // S11: coloured code, on the code block (surface) and wherever a block can sit.
  ...['keyword', 'string', 'comment', 'number', 'function', 'type', 'tag', 'attr', 'punct'].map((t) => (
    [`var(--code-${t})`, MAIN_SURFACES, 4.5, `code colouring: ${t}`])),
  // S12a: the shell's own surfaces (top bar, sidebar, message box, hover and selected rows).
  ...['var(--text)', 'var(--text-2)', 'var(--muted)'].map((fg) => [fg, SHELL_SURFACES, 4.5, 'text in the top bar, sidebar and message box']),
  ['var(--accent)', ['var(--bg-sidebar)', 'var(--bg-composer)', 'var(--bg-titlebar)'], 4.5, 'accent words in the sidebar and message box'],
  ['var(--on-win-close)', ['var(--win-close-hover)'], 4.5, 'the close button under the pointer'],
];

for (const name of Object.keys(THEMES)) {
  test(`${name} theme: every text and control colour meets WCAG AA`, () => {
    const failures = [];
    for (const [fg, bgs, min, what] of PAIRS) {
      for (const bg of bgs) {
        const r = contrast(name, fg, bg);
        if (r < min) failures.push(`${fg} on ${Array.isArray(bg) ? bg.join(' over ') : bg}: ${r.toFixed(2)} < ${min} (${what})`);
      }
    }
    assert.deepEqual(failures, []);
  });
}

for (const name of Object.keys(THEMES)) {
  test(`${name} theme: the Coding badge and tools strip stay readable`, () => {
    const theme = THEMES[name];
    const coding = colour(theme, 'var(--coding)');
    const wash = (alpha, surface) => over([...coding.slice(0, 3), alpha], colour(theme, `var(${surface})`));
    // The badge sits on a 12 % wash over the page; the strip's words on a 7 % wash over the box.
    for (const [what, fg, bg] of [
      ['badge words', coding, wash(0.12, '--bg')],
      ['strip title', coding, wash(0.07, '--bg-composer')],
      ['strip muted words', colour(theme, 'var(--muted)'), wash(0.07, '--bg-composer')],
      ['strip chips', colour(theme, 'var(--text-2)'), wash(0.07, '--bg-composer')],
    ]) {
      const r = ratio(fg, bg);
      assert.ok(r >= 4.5, `${what}: ${r.toFixed(2)} < 4.5`);
    }
  });
}

test('the contrast formula matches known WCAG values', () => {
  assert.equal(ratio([0, 0, 0], [255, 255, 255]).toFixed(1), '21.0');
  assert.equal(ratio([255, 255, 255], [255, 255, 255]), 1);
  assert.equal(ratio([118, 118, 118], [255, 255, 255]).toFixed(2), '4.54'); // #767676, the classic AA grey
});

test('the light theme is the same whether chosen in Settings or followed from Windows', () => {
  assert.deepEqual(LIGHT_SYSTEM, LIGHT_CHOSEN);
});

test('every preset sets every colour the light theme sets, so no other theme shows through', () => {
  const colours = Object.keys(LIGHT_CHOSEN).sort();
  for (const p of PRESETS) assert.deepEqual(Object.keys(PRESET_BLOCKS[p]).sort(), colours, p);
  // The presets the Rust core accepts are exactly these (settings/appearance.rs THEMES).
  for (const p of PRESETS) assert.match(TOKENS, new RegExp(`:root\\[data-theme="${p}"\\]`));
});

test('focus is a solid outline, and Windows contrast themes and reduced motion are handled', () => {
  const app = css('app.css');
  assert.match(app, /:focus-visible\s*\{\s*outline:\s*2px solid var\(--focus-ring\)/);
  assert.match(app, /@media \(forced-colors: active\)/);
  assert.match(app, /outline: 2px solid Highlight !important/);
  assert.match(TOKENS, /@media \(prefers-reduced-motion: reduce\)[\s\S]*animation-duration: 0\.01ms !important/);
  // The focus token is an opaque ring now, not a faint translucent glow.
  for (const t of Object.values(THEMES)) assert.equal(t['--focus'], '0 0 0 2px var(--focus-ring)');
});
