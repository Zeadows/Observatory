// S12b: puts the custom theme and custom CSS on the page, and runs safe mode.
//
// - The custom theme's tokens (settings.appearance.tokens, checked by the Rust core) are set on
//   <html> through the CSSOM (`style.setProperty`), which the CSP allows; a few tokens are
//   derived from them so the rest of the window follows (appearancefmt.js derivedTokens).
// - Custom CSS goes into one constructed stylesheet (`CSSStyleSheet.replaceSync` and
//   `document.adoptedStyleSheets`). The CSP (`style-src 'self'`, no 'unsafe-inline') blocks a
//   `<style>` element, even one filled through textContent; a constructed sheet is not inline
//   markup, so it is allowed, and `replaceSync` ignores `@import` on its own. The Rust core has
//   already refused `@import`, `url(` and anything else that loads, and the CSP's img-src and
//   font-src would block a load anyway.
// - Safe mode (Shift held at start, or --safe-mode): neither is applied, and a banner offers
//   "Turn custom CSS off" and "Keep for this session".
// - `preview(tokens)` shows a draft (the colour pickers, the edit mode) without saving it.

import { TOKEN_SPECS } from '../appearance.js';
import { derivedTokens, readability } from './appearancefmt.js';
import { el } from '../dom.js';
import { announce } from '../announce.js';
import { plainError } from '../errorfmt.js';

/** Tokens the page derives from a custom theme (never saved). */
const DERIVED = ['--bg-rail', '--surface-2', '--surface-3', '--focus-ring', '--accent-soft', '--on-accent', '--border-strong'];

/** Whether this web view can apply custom CSS (constructed stylesheets). */
export function cssSupported(doc = globalThis.document) {
  return Boolean(doc && 'adoptedStyleSheets' in doc && typeof globalThis.CSSStyleSheet === 'function'
    && 'replaceSync' in globalThis.CSSStyleSheet.prototype);
}

/**
 * Starts the appearance. `settings` is the shared store; `safeMode` comes from the core's
 * start-up status. Returns { sync, preview, tokens, saved, warnings, safe, cssSupported,
 * cssError, onChange }.
 */
export function createAppearance({ settings, safeMode = false, toast = () => {} }) {
  const root = document.documentElement;
  let themeOff = Boolean(safeMode); // the custom theme is not applied (safe mode)
  let cssOff = Boolean(safeMode); // custom CSS is not applied (safe mode)
  let saved = {};
  let draft = null;
  let sheet = null;
  let cssError = null;
  let written = '';
  const listeners = new Set();
  const supported = cssSupported();

  function writeTokens(tokens) {
    const key = JSON.stringify(tokens ?? null) + (root.dataset.theme ?? '');
    if (key === written) return;
    written = key;
    for (const t of [...Object.keys(TOKEN_SPECS), ...DERIVED]) root.style.removeProperty(t);
    if (!tokens) return;
    for (const [name, value] of Object.entries(tokens)) {
      if (TOKEN_SPECS[name] && typeof value === 'string') root.style.setProperty(name, value);
    }
    const computed = getComputedStyle(root);
    const derived = derivedTokens(tokens, (t) => computed.getPropertyValue(t).trim());
    for (const [name, value] of Object.entries(derived)) root.style.setProperty(name, value);
  }

  function applyCss() {
    cssError = null;
    const a = settings.current?.appearance;
    const on = !cssOff && a?.customCssOn === true && typeof a.customCss === 'string' && a.customCss !== '';
    if (!supported) return;
    if (!on) {
      if (sheet && document.adoptedStyleSheets.includes(sheet)) {
        document.adoptedStyleSheets = document.adoptedStyleSheets.filter((s) => s !== sheet);
      }
      return;
    }
    try {
      sheet ??= new CSSStyleSheet();
      sheet.replaceSync(a.customCss);
      if (!document.adoptedStyleSheets.includes(sheet)) document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
    } catch (err) {
      cssError = plainError(err, 'The web view refused it.');
    }
  }

  function apply() {
    writeTokens(themeOff ? null : (draft ?? saved));
    applyCss();
    for (const fn of listeners) {
      try { fn(); } catch (err) { console.error(err); }
    }
  }

  // ---- safe mode ---------------------------------------------------------------------------
  let banner = null;
  function closeBanner() {
    banner?.remove();
    banner = null;
  }
  function showBanner() {
    const host = document.querySelector('.content');
    if (!host || banner) return;
    banner = el('div', 'safe-banner');
    banner.setAttribute('role', 'status');
    const text = el('p', 'safe-banner-text');
    text.append(el('strong', '', 'Safe mode. '),
      document.createTextNode('Observatory started without your custom CSS and custom colours, because Shift was held down while it started (or it was started with --safe-mode). Everything else works as usual.'));
    const off = el('button', 'btn btn-small btn-primary', 'Turn custom CSS off');
    off.type = 'button';
    off.title = 'Switch custom CSS off for good, and bring your custom colours back now';
    const keep = el('button', 'btn btn-small', 'Keep for this session');
    keep.type = 'button';
    keep.title = 'Leave custom CSS and custom colours off until Observatory restarts';
    off.addEventListener('click', async () => {
      off.disabled = true;
      try {
        await settings.save({ appearance: { customCssOn: false } });
        themeOff = false; // the colours are bounded tokens; the CSS was the likely cause
        closeBanner();
        apply();
        toast('Custom CSS is off. Settings › Appearance › Custom CSS turns it back on.');
      } catch (err) {
        off.disabled = false;
        toast(plainError(err), { kind: 'error' });
      }
    });
    keep.addEventListener('click', () => {
      closeBanner();
      announce('Safe mode stays on until Observatory restarts.');
      document.querySelector('#page-title')?.focus?.();
    });
    const actions = el('div', 'safe-banner-actions');
    actions.append(off, keep);
    banner.append(text, actions);
    const error = host.querySelector('#error');
    if (error) error.after(banner);
    else host.prepend(banner);
    announce('Safe mode: custom CSS and custom colours are off for now.', { priority: 'assertive' });
  }
  if (safeMode) showBanner();

  function sync() {
    const tokens = settings.current?.appearance?.tokens;
    saved = tokens && typeof tokens === 'object' ? { ...tokens } : {};
    apply();
  }
  settings.onChange(sync);
  // "System" can flip between light and dark while Observatory runs: derive again.
  window.matchMedia?.('(prefers-color-scheme: dark)')?.addEventListener?.('change', () => {
    written = '';
    apply();
  });
  sync();

  const computed = (t) => getComputedStyle(root).getPropertyValue(t).trim();
  return {
    sync,
    /** Shows `tokens` without saving (null: back to the saved theme). */
    preview(tokens) {
      draft = tokens ? { ...tokens } : null;
      apply();
    },
    /** The tokens on screen now (the draft, or the saved ones). */
    tokens: () => ({ ...(draft ?? saved) }),
    saved: () => ({ ...saved }),
    /** A token's value as the page computes it now. */
    value: computed,
    /** Readability warnings for what is on screen (see appearancefmt.readability). */
    warnings: (opts) => readability(computed, opts),
    /** Safe mode: { theme, css } are off. */
    safe: () => ({ theme: themeOff, css: cssOff, on: Boolean(safeMode) }),
    cssSupported: supported,
    cssError: () => cssError,
    onChange(fn) {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
  };
}
