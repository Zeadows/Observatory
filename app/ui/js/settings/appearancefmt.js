// S12b: personalisation's pure parts: colours, contrast, the tokens a theme derives, readability
// warnings, and the words for a profile's changes. Runs under `node --test`. The Rust core
// (settings/appearance.rs) checks every value that is saved; this only previews and explains.

import { TOKEN_SPECS } from '../appearance.js';
import {
  TEXT_SIZES, DENSITIES, SIDE_CHAT, CHAT_WIDTHS, FONTS, LINE_SPACINGS, SIDEBAR_SIDES,
  SIDEBAR_STARTS, STATUS_PLACES, MOTIONS,
} from './interfacefmt.js';
import { THEMES } from './prefs.js';

/** AA for normal text. */
export const AA_TEXT = 4.5;
/** Custom CSS may be at most 64 KB (Rust: MAX_CSS_BYTES). */
export const MAX_CSS_BYTES = 64 * 1024;

/**
 * [r, g, b] from `#rgb`, `#rrggbb`, or `rgb(r, g, b)` / `rgb(r g b)` (as the Rust core accepts),
 * or null. With `{ alpha: true }` it also reads the computed forms `rgb(r g b / a)` and
 * `rgba(r, g, b, a)` and returns [r, g, b, a].
 */
export function parseColour(text, { alpha = false } = {}) {
  const t = String(text ?? '').trim();
  if (t.length > 40) return null;
  const hex = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(t);
  if (hex) {
    const h = hex[1].length === 3 ? [...hex[1]].map((c) => c + c).join('') : hex[1];
    const rgb = [0, 2, 4].map((i) => parseInt(h.slice(i, i + 2), 16));
    return alpha ? [...rgb, 1] : rgb;
  }
  const m = /^rgba?\(\s*(\d{1,3})\s*[, ]\s*(\d{1,3})\s*[, ]\s*(\d{1,3})\s*(?:[,/]\s*([\d.]+%?)\s*)?\)$/i.exec(t);
  if (!m) return null;
  const rgb = [m[1], m[2], m[3]].map(Number);
  if (rgb.some((n) => n > 255)) return null;
  if (m[4] !== undefined) {
    if (!alpha) return null;
    const a = m[4].endsWith('%') ? Number(m[4].slice(0, -1)) / 100 : Number(m[4]);
    return Number.isFinite(a) ? [...rgb, Math.min(1, Math.max(0, a))] : null;
  }
  if (/^rgba/i.test(t)) return null;
  return alpha ? [...rgb, 1] : rgb;
}

/** `#rrggbb` for [r, g, b]. */
export function toHex([r, g, b]) {
  return `#${[r, g, b].map((n) => Math.round(n).toString(16).padStart(2, '0')).join('')}`;
}

function luminance([r, g, b]) {
  const lin = (c) => { const s = c / 255; return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4; };
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
}

/** WCAG contrast ratio of two [r, g, b] colours, 1 to 21. */
export function contrastRatio(a, b) {
  const x = luminance(a);
  const y = luminance(b);
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
}

/** `a` mixed toward `b` by `t` (0 to 1). */
export function mix(a, b, t) {
  return [0, 1, 2].map((i) => a[i] + (b[i] - a[i]) * t);
}

/** A translucent colour painted over an opaque one. */
function over([r, g, b, a], under) {
  return [r, g, b].map((c, i) => c * a + under[i] * (1 - a));
}

/**
 * The tokens a custom theme derives from the main colours it sets, so the rest of the window
 * follows: a darker rail (top bar and sidebar) from the background, raised panels from the
 * panels, the focus ring and soft wash from the accent, and readable text on the accent. A
 * token the theme sets itself is never derived. `base(token)` gives the theme's base colour.
 */
export function derivedTokens(tokens, base) {
  const out = {};
  const get = (t) => parseColour(tokens[t]) ?? parseColour(base(t));
  const bg = parseColour(tokens['--bg']);
  if (bg) {
    const light = luminance(bg) > 0.4;
    out['--bg-rail'] = toHex(mix(bg, [0, 0, 0], light ? 0.035 : 0.28));
  }
  const surface = parseColour(tokens['--surface']);
  const text = get('--text');
  if (surface && text) {
    if (!tokens['--surface-2']) out['--surface-2'] = toHex(mix(surface, text, 0.05));
    out['--surface-3'] = toHex(mix(surface, text, 0.1));
  }
  const accent = parseColour(tokens['--accent']);
  if (accent) {
    out['--focus-ring'] = toHex(accent);
    out['--accent-soft'] = `rgb(${accent.join(' ')} / 0.12)`;
    if (!tokens['--on-accent']) {
      const onBlack = contrastRatio(accent, [0, 0, 0]);
      const onWhite = contrastRatio(accent, [255, 255, 255]);
      out['--on-accent'] = onBlack >= onWhite ? '#000000' : '#ffffff';
    }
  }
  const border = parseColour(tokens['--border']);
  if (border && text) out['--border-strong'] = toHex(mix(border, text, 0.15));
  return out;
}

/** The text-on-background pairs checked (the Rust core's READABILITY_PAIRS). */
export const READABILITY_PAIRS = [
  ['--text', '--bg'], ['--text', '--surface'], ['--text', '--surface-2'], ['--text', '--bg-sidebar'],
  ['--text', '--bg-titlebar'], ['--text', '--bg-composer'], ['--text-2', '--bg'], ['--text-2', '--surface'],
  ['--muted', '--bg'], ['--muted', '--surface'], ['--muted', '--bg-sidebar'], ['--accent', '--bg'],
  ['--accent', '--surface'], ['--on-accent', '--accent'],
];

const PAIR_WORDS = {
  '--surface-2': 'raised panels', '--bg-sidebar': 'the sidebar', '--bg-titlebar': 'the top bar', '--bg-composer': 'the message box',
};
const tokenWords = (t) => PAIR_WORDS[t] ?? (TOKEN_SPECS[t]?.label ?? t).toLowerCase();

/**
 * Readability warnings: every pair below AA, as { fg, bg, ratio, text }. `colour(token)` gives
 * a token's value as the page computes it (null when unknown). `only`: check only pairs that
 * touch one of these tokens (an area's panel). Warnings never block anything.
 */
export function readability(colour, { only = null } = {}) {
  const out = [];
  for (const [fg, bg] of READABILITY_PAIRS) {
    if (only && !only.includes(fg) && !only.includes(bg)) continue;
    const back = parseColour(colour(bg), { alpha: true });
    const front = parseColour(colour(fg), { alpha: true });
    if (!back || !front) continue;
    const under = back.slice(0, 3);
    const ratio = contrastRatio(over(front, under), under);
    if (ratio < AA_TEXT) {
      const name = tokenWords(fg);
      out.push({
        fg, bg, ratio,
        text: `${name.charAt(0).toUpperCase()}${name.slice(1)} on ${tokenWords(bg)} is hard to read (${(Math.floor(ratio * 10) / 10).toFixed(1)}:1; at least 4.5:1 is needed).`,
      });
    }
  }
  return out;
}

/** A pixel value for a size token, clamped to its bounds, as stored ("12px"); null if not a number. */
export function sizeValue(token, value) {
  const spec = TOKEN_SPECS[token];
  const n = Number(String(value ?? '').trim().replace(/px$/, ''));
  if (!spec || spec.kind !== 'px' || String(value ?? '').trim() === '' || !Number.isFinite(n)) return null;
  const v = Math.min(spec.max, Math.max(spec.min, Math.round(n * 10) / 10));
  return `${v}px`;
}

/** Equal token maps (same keys, same values). */
export function sameTokens(a, b) {
  const x = Object.entries(a ?? {});
  return x.length === Object.keys(b ?? {}).length && x.every(([k, v]) => b[k] === v);
}

/** The custom CSS size as the counter shows it ("1.2 KB of 64 KB"). */
export function cssSize(text) {
  const bytes = new TextEncoder().encode(String(text ?? '')).length;
  const kb = bytes / 1024;
  return { bytes, over: bytes > MAX_CSS_BYTES, text: `${kb < 10 ? kb.toFixed(1) : Math.round(kb)} KB of 64 KB` };
}

// ---- profiles ----------------------------------------------------------------------------

const CHOICE_LISTS = {
  theme: THEMES, textSize: TEXT_SIZES, density: DENSITIES, sendKey: [['enter', 'Enter'], ['ctrl-enter', 'Ctrl+Enter']],
  sideChat: SIDE_CHAT, chatWidth: CHAT_WIDTHS, fontFamily: FONTS, lineSpacing: LINE_SPACINGS, sidebarSide: SIDEBAR_SIDES,
  sidebarStart: SIDEBAR_STARTS, statusChip: STATUS_PLACES, stripPlace: [['top', 'Top'], ['bottom', 'Bottom']], motion: MOTIONS,
};

/** How a profile change's value reads ("Dark", "On", "3 custom colours"). */
export function valueWords(key, value) {
  if (key === 'tokens') {
    const n = Object.keys(value ?? {}).length;
    return n === 0 ? 'None' : n === 1 ? '1 custom colour or size' : `${n} custom colours and sizes`;
  }
  if (typeof value === 'boolean') {
    if (key.startsWith('chip')) return value ? 'Shown' : 'Hidden';
    return value ? 'On' : 'Off';
  }
  const list = CHOICE_LISTS[key];
  return list?.find(([k]) => k === value)?.[1] ?? String(value ?? '—');
}

/** One line per change: "Theme: System → Dark". */
export function changeLines(changes) {
  return (Array.isArray(changes) ? changes : []).map((c) => `${c.label}: ${valueWords(c.key, c.from)} → ${valueWords(c.key, c.to)}`);
}

/** The settings a profile saved from the current settings holds (never permissions). */
export function profileFromSettings(s) {
  const ui = s?.interface && typeof s.interface === 'object' ? s.interface : {};
  return {
    theme: typeof s?.theme === 'string' ? s.theme : 'system',
    showReasoning: s?.showReasoning === true,
    interface: { ...ui },
    appearance: { tokens: { ...(s?.appearance?.tokens ?? {}) } },
  };
}

/** The theme a custom theme is made on: the chosen preset, or what "System" shows now. */
export function baseTheme(theme, prefersDark) {
  if (theme && theme !== 'system') return theme;
  return prefersDark ? 'dark' : 'light';
}

/** A theme name that is not taken yet ("My theme", "My theme 2", …). */
export function freeName(wanted, taken) {
  const names = new Set((taken ?? []).map((n) => String(n).toLowerCase()));
  const base = String(wanted ?? '').trim() || 'My theme';
  if (!names.has(base.toLowerCase())) return base;
  for (let i = 2; i < 100; i++) if (!names.has(`${base} ${i}`.toLowerCase())) return `${base} ${i}`;
  return `${base} ${Date.now()}`;
}
