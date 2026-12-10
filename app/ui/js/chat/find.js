// Find in the open chat (Ctrl+F): a small bar over the conversation. Matches are marked with
// the CSS Custom Highlight API (`::highlight(find-match)` in features.css), so the messages'
// DOM is never changed. Enter / Shift+Enter (or the arrows) go to the next / previous match,
// Esc closes. Matching is in findfmt.js. Words split by formatting (a **bold** part in the
// middle of the search term) are not found as one match, but a code block coloured into token
// spans (S11) is searched as one piece, so it counts the same before and after colouring.
//
// S6a: in a long chat most messages are placeholders (msgwindow.js). Their matches are counted
// from the message text (findfmt.messagePieces); going to one draws that message in full first,
// and only drawn messages are highlighted. The counter covers the whole chat.

import { findMatches, stepIndex, counterText, MAX_MATCHES, messagePieces, joinPieces, pointIn } from './findfmt.js';
import { chatIcon } from './view.js';
import { announce } from '../announce.js';
import { RICHTEXT_CHANGED } from './richtext.js';

// S11: maths is not searched (drawn, it is KaTeX's two renderings, not the text), and
// findfmt.messagePieces leaves it out too, so drawn and placeholder messages count alike.
const SKIP = '.msg-actions, .tool-chips, .ask-card, .edit-box, button, svg, .msg-status, .md-code-head, .md-math';
// A text node's code element: a coloured block's token texts are one piece.
const codeOf = (node) => node.parentElement?.closest('code') ?? null;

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
 * `host`: the element the bar sits in (the conversation column). `root()`: the open chat's
 * ChatView (null when none). `scroller`: the scrolling element.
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
  // Spoken through the shared announcer (S6b), only when you search or move, never on the quiet
  // re-counts while a reply streams.
  const prev = btn('up', 'Previous match (Shift+Enter)', () => go(-1));
  const next = btn('arrowDown', 'Next match (Enter)', () => go(1));
  const close = btn('close', 'Close (Esc)', () => hide());
  bar.append(input, count, prev, next, close);
  host.append(bar);

  const supported = typeof CSS !== 'undefined' && 'highlights' in CSS && typeof Highlight === 'function';
  // Each match is { range } (a drawn message) or { stub, id } (a placeholder's).
  let matches = [];
  let index = -1;
  let capped = false;
  // A placeholder's text pieces, kept per message object (they never change).
  const pieces = new WeakMap();

  function textNodes(el, hideReasoning) {
    const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT, {
      acceptNode(n) {
        const p = n.parentElement;
        // Blank text counts inside code: a coloured block's spaces are text nodes of their own.
        if (!p || !n.data || (!n.data.trim() && !p.closest('code'))) return NodeFilter.FILTER_REJECT;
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

  function piecesOf(msg, reasoning) {
    let p = pieces.get(msg);
    if (!p || p.reasoning !== reasoning) {
      p = { reasoning, list: messagePieces(msg, { reasoning }) };
      pieces.set(msg, p);
    }
    return p.list;
  }

  const ranges = () => matches.filter((m) => m.range).map((m) => m.range);

  function paint({ speak = false } = {}) {
    const current = matches[index]?.range;
    if (supported) {
      CSS.highlights.set('find-match', new Highlight(...ranges()));
      if (current) CSS.highlights.set('find-current', new Highlight(current));
      else CSS.highlights.delete('find-current');
    }
    // S6a: the message with the current match stays drawn while it is current.
    const holder = current?.startContainer.parentElement?.closest('.msg[data-id]');
    root()?.hold?.(holder?.dataset.id ?? matches[index]?.id ?? null);
    const text = counterText(index, matches.length, input.value, capped);
    if (count.textContent !== text) {
      count.textContent = text;
      if (speak) announce(text, { key: 'chat-find' });
    }
    count.classList.toggle('is-none', Boolean(input.value.trim()) && !matches.length);
    prev.disabled = matches.length < 2;
    next.disabled = matches.length < 2;
  }

  /** Finds every match in the open chat, in order. `quiet`: keep the place, do not scroll. */
  function search({ keepIndex = false, quiet = false } = {}) {
    const view = root();
    const el = view?.el;
    const q = input.value;
    matches = [];
    capped = false;
    if (el && q.trim()) {
      const hideReasoning = Boolean(el.closest('.hide-reasoning'));
      for (const child of el.children) {
        if (child.hidden) continue;
        const room = MAX_MATCHES - matches.length;
        const msg = view.stubMessage?.(child);
        if (msg) {
          for (const piece of piecesOf(msg, !hideReasoning)) {
            for (let k = findMatches(piece, q, MAX_MATCHES - matches.length).length; k > 0; k--) {
              matches.push({ stub: child, id: msg.id });
            }
          }
        } else {
          for (const piece of joinPieces(textNodes(child, hideReasoning), codeOf)) {
            for (const m of findMatches(piece.text, q, MAX_MATCHES - matches.length)) {
              const from = pointIn(piece, m.start);
              const to = pointIn(piece, m.end, true);
              const r = new Range();
              r.setStart(from.node, from.offset);
              r.setEnd(to.node, to.offset);
              matches.push({ range: r });
            }
            if (matches.length >= MAX_MATCHES) break;
          }
        }
        if (room > 0 && matches.length >= MAX_MATCHES) {
          capped = true;
          break;
        }
      }
    }
    index = matches.length ? (keepIndex ? Math.min(Math.max(index, 0), matches.length - 1) : 0) : -1;
    paint({ speak: !quiet });
    if (!quiet) reveal();
  }

  /**
   * Scrolls the current match into the middle of the conversation (opening folded reasoning).
   * A placeholder's match draws its message first, then finds the matches again.
   */
  function reveal() {
    const m = matches[index];
    if (!m) return;
    if (m.stub) {
      const view = root();
      view?.ensure(m.id);
      search({ keepIndex: true, quiet: true });
      const again = matches[index];
      if (!again?.range) {
        // The drawn message matched differently: show the message itself.
        view?.el.querySelector(`.msg[data-id="${CSS.escape(m.id)}"]`)?.scrollIntoView({ block: 'center' });
        return;
      }
    }
    const r = matches[index].range;
    const details = r.startContainer.parentElement?.closest('details:not([open])');
    if (details) details.open = true;
    const box = r.getBoundingClientRect();
    const view = scroller.getBoundingClientRect();
    if (box.top < view.top + 40 || box.bottom > view.bottom - 40) {
      scroller.scrollTop += box.top - view.top - view.height / 2;
    }
  }

  function go(dir) {
    // The chat may have changed since (a reply arrived, a message was drawn or dropped):
    // search again before moving.
    if (matches.some((m) => (m.range ? !m.range.startContainer.isConnected : !m.stub.isConnected))) {
      search({ keepIndex: true, quiet: true });
    }
    index = stepIndex(index, matches.length, dir);
    paint({ speak: true });
    reveal();
  }

  function clear() {
    matches = [];
    index = -1;
    root()?.hold?.(null);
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

  // Drawing or dropping messages while scrolling (S6a) re-finds at most once per frame.
  let frame = 0;
  const refind = () => {
    if (bar.hidden || frame) return;
    frame = requestAnimationFrame(() => {
      frame = 0;
      if (!bar.hidden) search({ keepIndex: true, quiet: true });
    });
  };
  // S11: colouring a code block or drawing maths replaces its children, which drops the
  // highlights on them; find again (in place, quietly) when that lands while the bar is open.
  host.addEventListener(RICHTEXT_CHANGED, refind);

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
    /**
     * Another chat is shown, or the chat changed: search again if the bar is open. `quiet`
     * (messages were drawn or dropped while scrolling): keep the place and do not scroll.
     */
    refresh({ quiet = false } = {}) {
      if (bar.hidden) return;
      if (!quiet) {
        search();
        return;
      }
      refind();
    },
  };
}
