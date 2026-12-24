// Builds page elements from the chat/markdown.js tree, ported from LOCAL (public/js/render.js).
// Only createElement / createTextNode / textContent and a short list of attributes are used;
// model text never goes through an HTML-string API.
//
// Links carry no href, so nothing in a reply can navigate the app window. The URL sits in
// `data-href` and the title; the page decides what a click does (since 2d-1: the core's
// `open_external` checks it and opens it in the default browser; right-click offers to copy
// it). Images are never loaded.
//
// S11: maths and finished code blocks get their source text here, and chat/richtext.js draws
// them (KaTeX, Prism) once they come near the view.

import { parseMarkdown, safeHref } from './markdown.js';
import { mathElement, colourCode } from './richtext.js';

// Every tag this renderer can produce.
export const MD_TAGS = new Set([
  'p', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'pre', 'code', 'div', 'span', 'button',
  'ul', 'ol', 'li', 'blockquote', 'hr', 'table', 'thead', 'tbody', 'tr', 'th', 'td',
  'strong', 'em', 'del', 'a', 'br', 'input',
]);

function el(tag, className, text) {
  if (!MD_TAGS.has(tag)) throw new Error(`Tag not allowed: ${tag}`);
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function linkEl(href, label) {
  const safe = safeHref(href); // checked again here, not only in the parser
  if (!safe) return el('span', 'md-image-ref', label);
  const a = el('a', 'md-link');
  a.dataset.href = safe;
  a.title = safe;
  a.tabIndex = 0;
  a.setAttribute('role', 'link');
  if (label !== undefined) a.textContent = label;
  return a;
}

function inline(parent, nodes) {
  for (const n of nodes) {
    switch (n.type) {
      case 'text':
        parent.append(document.createTextNode(n.text));
        break;
      case 'code':
        parent.append(el('code', 'md-inline-code', n.text));
        break;
      case 'strong':
      case 'em':
      case 'del': {
        const node = el(n.type);
        inline(node, n.children);
        parent.append(node);
        break;
      }
      case 'link': {
        const a = linkEl(n.href);
        inline(a, n.children);
        parent.append(a);
        // Security review 2026-12-09: words that don't name the real host get it beside them,
        // and words that read as another address make a click ask first (pages/chat.js).
        if (n.mismatch && n.host && a.tagName === 'A') {
          if (n.deceptive) a.dataset.deceptive = '1';
          parent.append(el('span', 'md-link-host', ` (${n.host})`));
        }
        break;
      }
      case 'image': {
        // Never loaded. A labelled reference; a link only if the address is safe.
        const label = `[image: ${n.alt || 'no description'}]`;
        parent.append(n.href ? linkEl(n.href, label) : el('span', 'md-image-ref', label));
        break;
      }
      case 'br':
        parent.append(el('br'));
        break;
      case 'math':
        parent.append(mathElement(n));
        break;
      default:
        break;
    }
  }
}

/**
 * Whether a code block can be previewed (LOCAL render.js `isPreviewable`): a finished block
 * marked html/htm/xhtml, or unmarked but starting like a whole page.
 */
export function isPreviewable(block) {
  if (block.open || !block.text?.trim()) return false;
  const lang = String(block.lang || '').trim().toLowerCase();
  if (lang === 'html' || lang === 'htm' || lang === 'xhtml') return true;
  return !lang && /^\s*(<!doctype html|<html[\s>])/i.test(block.text);
}

function codeBlock(block) {
  const wrap = el('div', 'md-code');
  const head = el('div', 'md-code-head');
  head.append(el('span', 'md-code-lang', block.lang || 'text'));
  const tools = el('span', 'md-code-tools');
  // The page opens the preview panel (chat/preview.js); nothing runs from here.
  if (isPreviewable(block)) {
    const preview = el('button', 'md-copy md-preview', 'Preview');
    preview.type = 'button';
    preview.setAttribute('aria-label', 'Preview this page (offline, JavaScript off)');
    preview.dataset.preview = 'code';
    tools.append(preview);
  }
  const btn = el('button', 'md-copy', 'Copy');
  btn.type = 'button';
  btn.setAttribute('aria-label', 'Copy code');
  btn.dataset.copy = 'code';
  tools.append(btn);
  head.append(tools);
  const pre = el('pre');
  const code = el('code', null, block.text);
  // Coloured only once the block is finished, so a streaming block never flickers.
  if (!block.open) colourCode(code, block.lang, block.text);
  pre.append(code);
  wrap.append(head, pre);
  return wrap;
}

function listBlock(block) {
  const root = el(block.ordered ? 'ol' : 'ul');
  if (block.ordered && block.start !== 1) root.setAttribute('start', String(block.start));
  const stack = [[0, root]]; // [level, list element]
  let lastLi = null;
  for (const item of block.items) {
    while (stack.length > 1 && item.level < stack[stack.length - 1][0]) stack.pop();
    if (item.level > stack[stack.length - 1][0] && lastLi) {
      const sub = el(item.ordered ? 'ol' : 'ul');
      if (item.ordered && item.start !== 1) sub.setAttribute('start', String(item.start));
      lastLi.append(sub);
      stack.push([item.level, sub]);
    }
    const li = el('li');
    if (item.task !== null && item.task !== undefined) {
      li.className = 'md-task';
      const box = el('input');
      box.type = 'checkbox';
      box.disabled = true;
      box.checked = Boolean(item.task);
      li.append(box, document.createTextNode(' '));
    }
    inline(li, item.children);
    stack[stack.length - 1][1].append(li);
    lastLi = li;
  }
  return root;
}

function tableBlock(block) {
  const wrap = el('div', 'md-table-wrap');
  const table = el('table');
  const thead = el('thead');
  const tr = el('tr');
  block.head.forEach((cell, k) => {
    const th = el('th', block.align[k] ? `align-${block.align[k]}` : null);
    inline(th, cell);
    tr.append(th);
  });
  thead.append(tr);
  const tbody = el('tbody');
  for (const row of block.rows) {
    const r = el('tr');
    row.forEach((cell, k) => {
      const td = el('td', block.align[k] ? `align-${block.align[k]}` : null);
      inline(td, cell);
      r.append(td);
    });
    tbody.append(r);
  }
  table.append(thead, tbody);
  wrap.append(table);
  return wrap;
}

/** One block of the tree as an element. */
export function blockEl(b) {
  switch (b.type) {
    case 'paragraph': {
      const p = el('p');
      inline(p, b.children);
      return p;
    }
    case 'heading': {
      const h = el(`h${b.level}`);
      inline(h, b.children);
      return h;
    }
    case 'code':
      return codeBlock(b);
    case 'list':
      return listBlock(b);
    case 'quote': {
      const q = el('blockquote');
      for (const c of b.children) q.append(blockEl(c));
      return q;
    }
    case 'hr':
      return el('hr');
    case 'table':
      return tableBlock(b);
    case 'math':
      return mathElement(b, true);
    default:
      return el('div');
  }
}

/** Model text as a fresh <div class="md">, for finished messages. */
export function renderMarkdown(text) {
  const root = el('div', 'md');
  for (const b of parseMarkdown(text)) root.append(blockEl(b));
  return root;
}

/** After an update that took `cost` ms, the next waits `cost * LIVE_BUDGET` (at most a second). */
const LIVE_BUDGET = 4;
const LIVE_MAX_WAIT_MS = 1000;
/** Updates cheaper than this are never delayed (every normal reply). */
const LIVE_FREE_MS = 4;

/**
 * A <div class="md"> that follows growing text. Each update re-parses the text (linear time)
 * but rebuilds only the blocks whose parse changed, normally just the last one, so a long reply
 * is not rebuilt for every token. Call `update` at most once per animation frame.
 *
 * Review 07 G1: on a very long reply even a linear parse per frame adds up, so once an update
 * costs more than a few milliseconds the next one waits four times as long (parsing then takes
 * at most about a fifth of the time). A skipped text is kept and drawn when the wait ends, so
 * the last text always shows. `clock` is for tests: { now(), later(fn, ms), cancel(id) }.
 */
export class LiveMarkdown {
  constructor(clock = {}) {
    this.el = el('div', 'md');
    this.keys = [];
    this.text = null;
    this.now = clock.now ?? (() => performance.now());
    this.later = clock.later ?? ((fn, ms) => setTimeout(fn, ms));
    this.cancel = clock.cancel ?? ((id) => clearTimeout(id));
    this.readyAt = 0;
    this.timer = null;
    this.pending = null;
  }

  update(text) {
    const start = this.now();
    if (start < this.readyAt) {
      this.pending = text;
      if (this.timer === null) {
        this.timer = this.later(() => {
          this.timer = null;
          const next = this.pending;
          this.pending = null;
          if (next !== null) this.update(next);
        }, this.readyAt - start);
      }
      return;
    }
    this.pending = null;
    if (this.timer !== null) {
      this.cancel(this.timer);
      this.timer = null;
    }
    if (text === this.text) return;
    this.#render(text);
    const end = this.now();
    const cost = end - start;
    this.readyAt = cost < LIVE_FREE_MS ? 0 : end + Math.min(LIVE_MAX_WAIT_MS, cost * LIVE_BUDGET);
  }

  #render(text) {
    this.text = text;
    const blocks = parseMarkdown(text);
    const nodes = this.el.children;
    blocks.forEach((b, i) => {
      const key = JSON.stringify(b);
      if (this.keys[i] === key) return;
      this.keys[i] = key;
      const node = blockEl(b);
      if (nodes[i]) nodes[i].replaceWith(node);
      else this.el.append(node);
    });
    while (nodes.length > blocks.length) nodes[nodes.length - 1].remove();
    this.keys.length = blocks.length;
  }
}

/**
 * Makes the links and code-block buttons of every reply drawn inside `host` work (delegated,
 * because replies are built once). `onLink(link)`, `onCopy(text, button)` and `onPreview(code)` are
 * the page's (chat/replyactions.js). Anything that shows renderMarkdown's output needs this.
 */
export function wireReplyControls(host, { onLink, onCopy, onPreview }) {
  host.addEventListener('click', (e) => {
    const link = e.target.closest('a.md-link');
    if (link) {
      e.preventDefault();
      onLink(link);
      return;
    }
    const code = () => e.target.closest('.md-code')?.querySelector('pre')?.textContent ?? '';
    const copy = e.target.closest('[data-copy="code"]');
    if (copy) onCopy(code(), copy);
    else if (e.target.closest('[data-preview="code"]')) onPreview(code());
  });
  host.addEventListener('keydown', (e) => {
    const link = e.target.closest?.('a.md-link');
    if (link && e.key === 'Enter') {
      e.preventDefault();
      onLink(link);
    }
  });
}
