// S11: maths (KaTeX 0.19.1, MIT, app/ui/vendor/katex) and coloured code (Prism 1.30.0, MIT,
// app/ui/vendor/prism) in replies. chat/render.js makes the elements with the source text in
// them; this module draws them later, only when they come near the view, so a huge reply never
// blocks the page:
// - maths is drawn on the page a few milliseconds at a time. KaTeX (script and stylesheet)
//   loads the first time it is needed, from the app's own files (the CSP allows only 'self');
// - code is cut into tokens in a worker (chat/prismworker.js, one block at a time, each with a
//   time limit), because some inputs make Prism's patterns take seconds: a block that runs over
//   is left plain and the worker is replaced. Prism never runs on the page itself.
//
// Model text is untrusted:
// - maths is drawn by `katex.render` into a fresh element, with `trust: false` (no \href, \url,
//   \includegraphics, \htmlClass, \htmlId, \htmlStyle, \htmlData), small `maxSize` and
//   `maxExpand`, and MathML for screen readers. A parse error shows the source, muted, with the
//   reason in its tooltip. (`throwOnError` is true and the error is caught here: KaTeX's own
//   error span sets its colour through a `style` attribute, which the CSP blocks.)
// - code: the worker returns Prism's token stream (plain data); codefmt.tokenTree keeps only the
//   `tok-*` classes in its allowlist, and the page builds spans and text nodes itself. Prism's
//   HTML output and its plugins are never used.
// - nothing here writes HTML strings. Copy, Preview, exports and find work on the source.

import { codeLanguage, codeWithinLimits, tokenTree, treeText } from './codefmt.js';

/** The options for every KaTeX call (S11; tests/richtext.test.js checks them). */
export const KATEX_OPTIONS = Object.freeze({
  throwOnError: true, // caught in drawMath: the source is shown instead
  trust: false,
  strict: 'ignore',
  maxSize: 10, // em, for \rule, \kern and sizes
  maxExpand: 500,
  output: 'htmlAndMathml',
});

const KATEX_JS = '/vendor/katex/katex.min.js';
const KATEX_CSS = '/vendor/katex/katex.min.css';
const PRISM_WORKER = '/js/chat/prismworker.js';

/** How long one slice of drawing maths may take before the page gets the thread back. */
const SLICE_MS = 8;
/** One code block may take the worker this long; past it the block stays plain. */
export const CODE_TIMEOUT_MS = 1500;
/**
 * A new worker may take this long to load Prism's files and say it is ready. Kept apart from
 * CODE_TIMEOUT_MS so a cold start never uses up the first block's time.
 */
export const WORKER_START_MS = 10000;
/**
 * Sent (bubbling) from a code block or maths element whose children were replaced: find.js
 * finds again, since its highlights on the old children are gone.
 */
export const RICHTEXT_CHANGED = 'richtext-changed';
/** Drawn this far outside the view, so scrolling rarely shows the source first. */
const MARGIN = '600px 0px';
const CACHE_MAX = 300;

const flags = { math: true, code: true };
const info = new WeakMap(); // element → { kind: 'math', tex, display, raw, over } | { kind: 'code', lang, text }
const cache = new Map(); // `${display}|${tex}` → a drawn element to clone (least recently used first)
const queue = new Set();
let observer = null;
let scheduled = false;

const now = () => (typeof performance !== 'undefined' ? performance.now() : Date.now());

// ---- KaTeX, loaded on first use -------------------------------------------------------------

function loadScript(src) {
  return new Promise((resolve, reject) => {
    const s = document.createElement('script');
    s.src = src;
    s.addEventListener('load', () => resolve(), { once: true });
    s.addEventListener('error', () => reject(new Error(`could not load ${src}`)), { once: true });
    document.head.append(s);
  });
}

function loadCss(href) {
  return new Promise((resolve, reject) => {
    const link = document.createElement('link');
    link.rel = 'stylesheet';
    link.href = href;
    link.dataset.katex = '';
    link.addEventListener('load', () => resolve(), { once: true });
    link.addEventListener('error', () => reject(new Error(`could not load ${href}`)), { once: true });
    document.head.append(link);
  });
}

const katexReady = () => typeof globalThis.katex?.render === 'function'
  && typeof document.querySelector === 'function' && Boolean(document.querySelector('[data-katex]'));

let katexLoading = null; // a promise while loading; 'failed' after a failure

/** True when KaTeX is ready, 'failed' when it could not load, false while it loads. */
function needKatex() {
  if (katexReady()) return true;
  if (katexLoading === 'failed') return 'failed';
  katexLoading ??= Promise.all([
    document.querySelector('[data-katex]') ? null : loadCss(KATEX_CSS),
    typeof globalThis.katex?.render === 'function' ? null : loadScript(KATEX_JS),
  ]).then(() => {
    if (!katexReady()) throw new Error('KaTeX did not start');
    katexLoading = null;
  }).catch(() => {
    katexLoading = 'failed';
  }).finally(schedule);
  return false;
}

// ---- the queue: draw what comes near the view -----------------------------------------------

function schedule() {
  if (scheduled || !queue.size) return;
  scheduled = true;
  setTimeout(pump, 0);
}

function pump() {
  scheduled = false;
  const start = now();
  let sliced = false;
  for (const el of queue) {
    if (now() - start > SLICE_MS) {
      sliced = true;
      break;
    }
    const i = info.get(el);
    if (!i || !el.isConnected) {
      queue.delete(el);
      continue;
    }
    if (i.kind === 'math' && wants(el, i) && needKatex() === false) continue; // drawn once it loads
    queue.delete(el);
    sync(el, i);
  }
  // Maths waiting for KaTeX stays queued; its loading schedules the next pass.
  if (sliced) schedule();
}

function watcher() {
  if (observer || typeof IntersectionObserver !== 'function') return observer;
  observer = new IntersectionObserver((entries) => {
    // Watched until first seen: an element is often made before its message is on the page.
    for (const e of entries) {
      if (!e.isIntersecting) continue;
      observer.unobserve(e.target);
      queue.add(e.target);
    }
    schedule();
  }, { rootMargin: MARGIN });
  return observer;
}

/** Draws `el` once it comes near the view (nothing happens where there is no observer). */
function watch(el) {
  watcher()?.observe(el);
}

// ---- maths --------------------------------------------------------------------------------

const mathKey = (i) => `${i.display ? 1 : 0}|${i.tex}`;

/** Tells find.js (and anything else listening) that `el`'s children were replaced. */
function changed(el) {
  if (el.isConnected && typeof Event === 'function') el.dispatchEvent(new Event(RICHTEXT_CHANGED, { bubbles: true }));
}

/** The source, as typed, in place of the maths; `state`: why. */
function showSource(el, i, state, title = '') {
  if (el.dataset.math !== state || el.textContent !== i.raw) {
    el.textContent = i.raw;
    changed(el);
  }
  el.dataset.math = state;
  if (title) el.title = title;
  else el.removeAttribute?.('title');
}

/**
 * KaTeX's output for `i` in a fresh element: { node } or { error }. Never throws. A drawn
 * expression is kept (at most CACHE_MAX), so a reply that is re-drawn while it streams shows
 * the same maths at once instead of its source for a moment.
 */
export function drawMath(i) {
  const key = mathKey(i);
  const hit = cache.get(key);
  if (hit) {
    cache.delete(key);
    cache.set(key, hit);
    return { node: hit.cloneNode(true) };
  }
  const host = document.createElement('span');
  host.className = 'md-math-out';
  try {
    globalThis.katex.render(i.tex, host, { ...KATEX_OPTIONS, displayMode: Boolean(i.display) });
  } catch (err) {
    return { error: String(err?.message ?? err).slice(0, 300) };
  }
  cache.set(key, host.cloneNode(true));
  if (cache.size > CACHE_MAX) cache.delete(cache.keys().next().value);
  return { node: host };
}

function overTitle(i) {
  return i.over === 'length'
    ? 'Not drawn: this maths is longer than 4,000 characters.'
    : 'Not drawn: this reply has more than 400 pieces of maths.';
}

/**
 * An element for a math node (chat/markdown.js): its source now, drawn later. `block`: a
 * display block of its own (a <div>), otherwise inline (a <span>, display or not).
 */
export function mathElement(node, block = false) {
  const el = document.createElement(block ? 'div' : 'span');
  el.className = node.display ? 'md-math md-math-display' : 'md-math';
  const i = { kind: 'math', tex: String(node.tex ?? ''), display: Boolean(node.display), raw: String(node.raw ?? node.tex ?? ''), over: node.over ?? null };
  info.set(el, i);
  if (i.over) {
    showSource(el, i, 'over', overTitle(i));
    return el;
  }
  showSource(el, i, 'source');
  // Already drawn once (a streaming reply is re-drawn often): no flash of the source.
  if (flags.math && katexReady() && cache.has(mathKey(i))) sync(el, i);
  else if (flags.math) watch(el);
  return el;
}

// ---- code ---------------------------------------------------------------------------------

/** Spans for a codefmt.tokenTree, with text nodes only. */
function tokenNodes(tree, parent) {
  for (const t of tree) {
    if (typeof t === 'string') {
      parent.append(document.createTextNode(t));
    } else {
      const span = document.createElement('span');
      span.className = t.classes.join(' ');
      tokenNodes(t.children, span);
      parent.append(span);
    }
  }
  return parent;
}

/**
 * The coloured form of `text` from Prism's token stream for it, as a DocumentFragment, or null
 * when the tokens' text is not exactly `text` (which never happens, but would change what Copy
 * copies).
 */
export function colourTokens(stream, text) {
  if (!stream) return null;
  const tree = tokenTree(stream);
  if (treeText(tree) !== text) return null;
  return tokenNodes(tree, document.createDocumentFragment());
}

// One worker, one block at a time, so each block's time limit is its own.
let worker = null;
let ready = null; // the current worker's start: a promise of true (ready) or false (failed)
let chain = Promise.resolve();
const makeWorker = () => new Worker(PRISM_WORKER);

function stopWorker(w) {
  try { w.terminate(); } catch { /* already gone */ }
  if (worker === w) {
    worker = null;
    ready = null;
  }
}

/**
 * The worker, started if need be: resolves true once it has loaded Prism and answered
 * { ready: true }, false if it failed or took longer than WORKER_START_MS (the next block tries
 * a fresh one).
 */
function startWorker() {
  if (worker && ready) return ready;
  let w;
  try {
    w = makeWorker();
  } catch {
    return Promise.resolve(false);
  }
  worker = w;
  ready = new Promise((resolve) => {
    const timer = setTimeout(() => {
      stopWorker(w);
      resolve(false);
    }, WORKER_START_MS);
    w.onmessage = (e) => {
      if (e.data?.ready !== true) return;
      clearTimeout(timer);
      w.onmessage = w.onerror = null;
      resolve(true);
    };
    w.onerror = () => {
      clearTimeout(timer);
      stopWorker(w);
      resolve(false);
    };
  });
  return ready;
}

/** Prism's tokens for `text` in `lang`, from the worker; null on a timeout or any failure. */
export function tokenize(text, lang) {
  const job = chain.then(async () => {
    if (!(await startWorker())) return null;
    const w = worker;
    return new Promise((resolve) => {
      // Counted from the moment the ready worker gets the block.
      const timer = setTimeout(() => {
        // Too slow (some inputs make Prism's patterns take seconds): stop it and start afresh.
        stopWorker(w);
        resolve(null);
      }, CODE_TIMEOUT_MS);
      w.onmessage = (e) => {
        clearTimeout(timer);
        w.onmessage = w.onerror = null;
        resolve(e.data?.tokens ?? null);
      };
      w.onerror = () => {
        clearTimeout(timer);
        stopWorker(w);
        resolve(null);
      };
      w.postMessage({ text, lang });
    });
  });
  chain = job;
  return job;
}

/**
 * S11: colours a finished code block's <code> later, when it comes near the view, if its fence
 * label names a language Observatory colours and it is within the size limits. Its text stays
 * exactly the block's text.
 */
export function colourCode(codeEl, label, text) {
  const lang = codeLanguage(label);
  if (!lang || !codeWithinLimits(text)) return;
  info.set(codeEl, { kind: 'code', lang, text });
  codeEl.dataset.lang = lang;
  if (flags.code) watch(codeEl);
}

async function colourNow(el, i) {
  el.dataset.coloured = 'pending';
  const stream = await tokenize(i.text, i.lang);
  if (el.dataset.coloured !== 'pending') return; // switched off meanwhile
  const frag = flags.code ? colourTokens(stream, i.text) : null;
  if (!frag) {
    el.dataset.coloured = 'plain'; // unknown, too slow or failed: stays plain, not tried again
    return;
  }
  el.replaceChildren(frag);
  el.dataset.coloured = 'yes';
  changed(el);
}

// ---- keeping elements in step with the settings -------------------------------------------

/** Whether `el` still has to be drawn or coloured for the settings. */
function wants(el, i) {
  if (i.kind === 'math') return flags.math && !i.over && el.dataset.math !== 'drawn' && el.dataset.math !== 'error';
  return flags.code && !el.dataset.coloured;
}

/** Brings one element in line with the settings now (code: starts its colouring). */
function sync(el, i) {
  if (i.kind === 'math') {
    if (i.over) return showSource(el, i, 'over', overTitle(i));
    if (!flags.math) return showSource(el, i, 'off');
    if (el.dataset.math === 'drawn' || el.dataset.math === 'error') return undefined;
    if (!katexReady()) return showSource(el, i, 'source'); // KaTeX could not be loaded
    const drawn = drawMath(i);
    if (drawn.error) return showSource(el, i, 'error', `This maths could not be drawn. ${drawn.error}`);
    el.replaceChildren(drawn.node);
    el.dataset.math = 'drawn';
    el.removeAttribute?.('title');
    changed(el);
    return undefined;
  }
  if (!flags.code) {
    if (el.dataset.coloured) {
      delete el.dataset.coloured;
      if (el.textContent !== i.text || el.childNodes.length !== 1) {
        el.textContent = i.text;
        changed(el);
      }
    }
    return undefined;
  }
  if (!el.dataset.coloured) colourNow(el, i);
  return undefined;
}

/**
 * Brings the maths and code under `root` in line with the settings: switching off shows the
 * source at once; switching on draws them as they come near the view. pages/chat.js calls this
 * when it shows a chat again, since a chat that was not shown missed the change.
 */
export function refreshRichText(root = document) {
  for (const el of root.querySelectorAll?.('.md-math, code[data-lang]') ?? []) {
    const i = info.get(el);
    if (!i) continue;
    if (wants(el, i)) watch(el);
    else sync(el, i);
  }
}

/** S11: Settings › Interface › "Render maths" and "Colour code". */
export function setRichText({ math = true, code = true } = {}) {
  if (flags.math === Boolean(math) && flags.code === Boolean(code)) return;
  flags.math = Boolean(math);
  flags.code = Boolean(code);
  if (typeof document !== 'undefined' && document.querySelectorAll) refreshRichText(document);
}

/**
 * Draws and colours everything under `root` now, loading KaTeX first (the self-test uses this;
 * the page itself works lazily). Resolves when done.
 */
export async function drawAllNow(root) {
  if (flags.math && root.querySelector('.md-math') && needKatex() === false) await katexLoading;
  const work = [];
  for (const el of root.querySelectorAll('.md-math, code[data-lang]')) {
    const i = info.get(el);
    if (!i) continue;
    if (i.kind === 'code' && flags.code && !el.dataset.coloured) work.push(colourNow(el, i));
    else sync(el, i);
  }
  await Promise.all(work);
}

// ---- copying a selection with maths in it --------------------------------------------------

/**
 * Copying selected text that includes drawn maths copies each expression's source (with its
 * delimiters) instead of KaTeX's two renderings of it. Selections without maths are left to the
 * browser.
 */
export function startMathCopy(target = document) {
  target.addEventListener('copy', (e) => {
    const sel = typeof getSelection === 'function' ? getSelection() : null;
    if (!sel || sel.isCollapsed || !sel.rangeCount || !e.clipboardData) return;
    const range = sel.getRangeAt(0);
    const common = range.commonAncestorContainer;
    const commonEl = common.nodeType === 1 ? common : common.parentElement;
    const inside = commonEl?.closest('.md-math');
    let text;
    if (inside) {
      text = info.get(inside)?.raw;
    } else {
      const originals = [...(commonEl?.querySelectorAll('.md-math[data-math="drawn"]') ?? [])].filter((m) => range.intersectsNode(m));
      if (!originals.length) return;
      const frag = range.cloneContents();
      const clones = frag.querySelectorAll('.md-math[data-math="drawn"]');
      if (clones.length !== originals.length) return;
      clones.forEach((c, k) => c.replaceWith(document.createTextNode(info.get(originals[k])?.raw ?? '')));
      // innerText keeps the line breaks between paragraphs; it needs the copy laid out.
      const box = document.createElement('div');
      box.className = 'md md-copy-box';
      box.append(frag);
      document.body.append(box);
      text = box.innerText;
      box.remove();
    }
    if (typeof text !== 'string') return;
    e.clipboardData.setData('text/plain', text);
    e.preventDefault();
  });
}
