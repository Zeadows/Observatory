// Find in the open chat (Ctrl+F): a small bar over the conversation. Matches are marked with
// the CSS Custom Highlight API (`::highlight(find-match)` in features.css), so the messages'
// DOM is never changed. Enter / Shift+Enter (or the arrows) go to the next / previous match,
// Esc closes. Matching is in findfmt.js. Words split by formatting (a **bold** part in the
// middle of the search term) are not found as one match.

import { findMatches, stepIndex, counterText, MAX_MATCHES } from './findfmt.js';
import { chatIcon } from './view.js';

const SKIP = '.msg-actions, .tool-chips, .ask-card, .edit-box, button, svg, .msg-status, .md-code-head';

function btn(icon, label, onClick) {
  const b = document.createElement('button');
  b.type = 'button';
  b.className = 'icon-btn small';
  b.title = label;
  b.setAttribute('aria-label', label);
  b.append(chatIcon(icon));
  b.addEventListener('click', onClick);
  return b;
}

/**
 * `host`: the element the bar sits in (the conversation column). `root()`: the element holding
 * the open chat's messages (null when none). `scroller`: the scrolling element.
 */
export function startFind({ host, root, scroller }) {
  const bar = document.createElement('div');
  bar.className = 'find-bar';
  bar.hidden = true;
  bar.setAttribute('role', 'search');
  const input = document.createElement('input');
  input.type = 'search';
  input.className = 'find-input';
  input.placeholder = 'Find in this chat';
  input.setAttribute('aria-label', 'Find in this chat');
  input.spellcheck = false;
  const count = document.createElement('span');
  count.className = 'find-count num';
  count.setAttribute('aria-live', 'polite');
  const prev = btn('up', 'Previous match (Shift+Enter)', () => go(-1));
  const next = btn('arrowDown', 'Next match (Enter)', () => go(1));
  const close = btn('close', 'Close (Esc)', () => hide());
  bar.append(input, count, prev, next, close);
  host.append(bar);

  const supported = typeof CSS !== 'undefined' && 'highlights' in CSS && typeof Highlight === 'function';
  let ranges = [];
  let index = -1;
  let capped = false;

  function textNodes(el) {
    const hideReasoning = Boolean(el.closest('.hide-reasoning'));
    const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT, {
      acceptNode(n) {
        const p = n.parentElement;
        if (!p || !n.data.trim()) return NodeFilter.FILTER_REJECT;
        if (p.closest(SKIP)) return NodeFilter.FILTER_REJECT;
        if (hideReasoning && p.closest('.reasoning')) return NodeFilter.FILTER_REJECT;
        if (p.closest('[hidden]')) return NodeFilter.FILTER_REJECT;
        return NodeFilter.FILTER_ACCEPT;
      },
    });
    const out = [];
    for (let n = walker.nextNode(); n; n = walker.nextNode()) out.push(n);
    return out;
  }

  function paint() {
    if (supported) {
      CSS.highlights.set('find-match', new Highlight(...ranges));
      if (ranges[index]) CSS.highlights.set('find-current', new Highlight(ranges[index]));
      else CSS.highlights.delete('find-current');
    }
    const text = counterText(index, ranges.length, input.value, capped);
    if (count.textContent !== text) count.textContent = text;
    count.classList.toggle('is-none', Boolean(input.value.trim()) && !ranges.length);
    prev.disabled = ranges.length < 2;
    next.disabled = ranges.length < 2;
  }

  function search({ keepIndex = false } = {}) {
    const el = root();
    const q = input.value;
    ranges = [];
    capped = false;
    if (el && q.trim()) {
      for (const node of textNodes(el)) {
        for (const m of findMatches(node.data, q, MAX_MATCHES - ranges.length)) {
          const r = new Range();
          r.setStart(node, m.start);
          r.setEnd(node, m.end);
          ranges.push(r);
        }
        if (ranges.length >= MAX_MATCHES) {
          capped = true;
          break;
        }
      }
    }
    index = ranges.length ? (keepIndex ? Math.min(Math.max(index, 0), ranges.length - 1) : 0) : -1;
    paint();
    reveal();
  }

  /** Scrolls the current match into the middle of the conversation (opening folded reasoning). */
  function reveal() {
    const r = ranges[index];
    if (!r) return;
    const details = r.startContainer.parentElement?.closest('details:not([open])');
    if (details) details.open = true;
    const box = r.getBoundingClientRect();
    const view = scroller.getBoundingClientRect();
    if (box.top < view.top + 40 || box.bottom > view.bottom - 40) {
      scroller.scrollTop += box.top - view.top - view.height / 2;
    }
  }

  function go(dir) {
    // The chat may have changed since (a reply arrived): search again before moving.
    if (ranges.some((r) => !r.startContainer.isConnected)) search({ keepIndex: true });
    index = stepIndex(index, ranges.length, dir);
    paint();
    reveal();
  }

  function clear() {
    ranges = [];
    index = -1;
    if (supported) {
      CSS.highlights.delete('find-match');
      CSS.highlights.delete('find-current');
    }
  }

  function hide() {
    if (bar.hidden) return;
    bar.hidden = true;
    clear();
    document.querySelector('#chat-input')?.focus();
  }

  input.addEventListener('input', () => search());
  input.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      go(e.shiftKey ? -1 : 1);
    } else if (e.key === 'Escape') {
      // Kept here: Esc on the page would also stop a running reply.
      e.preventDefault();
      e.stopPropagation();
      hide();
    }
  });

  return {
    bar,
    get isOpen() { return !bar.hidden; },
    open() {
      bar.hidden = false;
      const picked = window.getSelection?.()?.toString().trim();
      if (picked && picked.length <= 200 && !picked.includes('\n')) input.value = picked;
      input.focus();
      input.select();
      search();
    },
    hide,
    /** Another chat is shown, or the chat changed: search again if the bar is open. */
    refresh() {
      if (!bar.hidden) search();
    },
  };
}
