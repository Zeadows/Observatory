// The chat self-test's S11 step (maths and coloured code), page side; the core checks the
// report in app/src-tauri/src/diag/selftest.rs (`verify_richtext`). In the real WebView, under
// the app's real CSP and the worker policy: a reply's Markdown is rendered on the Chat page,
// KaTeX loads from the app's files (off screen) and draws the maths, Prism's worker colours the code, and
// every Content-Security-Policy violation while it runs is reported.

import { renderMarkdown } from './chat/render.js';
import { drawAllNow } from './chat/richtext.js';

const SAMPLE = [
  'Console leak $\\rightarrow$ Decompilation, and \\(e^{i\\pi}+1=0\\); prices $5 and $10 stay text.',
  '',
  '$$',
  'x = \\frac{-b \\pm \\sqrt{b^2-4ac}}{2a}',
  '$$',
  '',
  'Broken: $\\notacommand{x}$. Untrusted: $\\href{https://example.com}{a}\\url{https://example.com}\\includegraphics{https://example.com/a.png}\\htmlClass{md-link}{b}\\htmlStyle{position:fixed}{c}$',
  '',
  '```rust',
  'fn main() { let n: u32 = 1; println!("{n}"); }',
  '```',
  '',
  '```html',
  '<img src=x onerror="alert(1)"><script>alert(2)</script>',
  '```',
].join('\n');

/** Runs the step; returns the `richtext` part of the report. */
export async function runRichTextSelftest() {
  const out = {};
  const violations = [];
  const onViolation = (e) => violations.push(`${e.effectiveDirective || e.violatedDirective} ${e.blockedURI || ''}`.trim());
  document.addEventListener('securitypolicyviolation', onViolation);
  const host = document.createElement('div');
  // Off screen but laid out, so the fonts are really used and loaded.
  host.className = 'selftest-holder md';
  try {
    host.append(renderMarkdown(SAMPLE));
    document.body.append(host);
    await drawAllNow(host);
    if (document.fonts?.ready) await document.fonts.ready;
    const maths = [...host.querySelectorAll('.md-math')];
    out.mathStates = maths.map((m) => m.dataset.math);
    out.annotation = host.querySelector('annotation[encoding="application/x-tex"]')?.textContent ?? null;
    out.mathml = Boolean(host.querySelector('.katex-mathml math'));
    out.displayBlock = Boolean(host.querySelector('.md-math-display .katex-display'));
    out.errorTitle = maths.find((m) => m.dataset.math === 'error')?.title ?? null;
    out.pricesText = host.querySelector('p')?.textContent.includes('prices $5 and $10 stay text') ?? false;
    // Untrusted commands made nothing that links, loads or restyles.
    out.untrusted = host.querySelectorAll('.md-math a, .md-math img, .md-math [href], .md-math [src], .md-math .md-link').length;
    out.fixedStyle = [...host.querySelectorAll('.md-math [style]')].some((n) => /position/.test(n.getAttribute('style')));
    out.katexFont = [...(document.fonts ?? [])].some((f) => f.family.replace(/["']/g, '') === 'KaTeX_Main' && f.status === 'loaded');
    const [rust, html] = host.querySelectorAll('code[data-lang]');
    out.rustColoured = rust?.dataset.coloured ?? null;
    out.rustKeyword = rust?.querySelector('.tok-keyword')?.textContent ?? null;
    out.rustText = rust?.textContent === 'fn main() { let n: u32 = 1; println!("{n}"); }';
    out.htmlColoured = html?.dataset.coloured ?? null;
    out.htmlText = html?.textContent === '<img src=x onerror="alert(1)"><script>alert(2)</script>';
    out.htmlElements = html ? [...html.querySelectorAll('*')].filter((n) => n.tagName !== 'SPAN').length : -1;
    out.prismOnPage = typeof globalThis.Prism !== 'undefined';
  } catch (err) {
    out.error = String(err?.message ?? err);
  } finally {
    host.remove();
    // Late violations (a font, the worker's scripts) surface asynchronously.
    await new Promise((r) => setTimeout(r, 200));
    document.removeEventListener('securitypolicyviolation', onViolation);
    out.cspViolations = violations;
  }
  return out;
}
