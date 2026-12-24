// S8a: the setup's short tour: four coach marks, each a small non-modal panel beside the thing
// it explains, with Back, Next and End tour. Focus moves to the panel, Escape ends the tour,
// and each mark is said aloud (S6b announcer). The marked thing gets an outline only (no
// change to what it does). Text nodes only.

import { el, setText, setHidden } from '../dom.js';
import { announce } from '../announce.js';

/**
 * The marks. `target` is tried first, then `fallback`; `page` is shown first.
 * Exported for the tests (every mark names its page and a target).
 */
export const TOUR_MARKS = [
  {
    page: 'chat', target: '#chat-input', fallback: '#chat-composer',
    title: 'Type here',
    text: 'Write your message and press Enter. Attach files with the paperclip, or drop them on the chat.',
  },
  {
    page: 'chat', target: '#chat-meter:not([hidden])', fallback: '.composer-chips',
    title: 'The context meter',
    text: 'Once a chat has messages, a meter in the message box shows how much of the model’s context the chat uses. Near full, start a new chat or summarise.',
  },
  {
    page: 'chat', target: '.msg-versions', fallback: '#chat-scroll',
    title: 'Reply versions',
    text: 'Press Try again on a reply, or edit your message, and each answer is kept. Arrows such as ‹ 1 / 2 › beside the reply switch between versions.',
  },
  {
    page: 'chat', target: '#status-chip:not([hidden])', fallback: '#rail-areas',
    title: 'Monitor and Local AI',
    text: 'The status chip at the top shows whether local AI (Ollama) is running; click it to turn it on or off. The Monitor (in the sidebar) shows the processor, memory and graphics card live.',
  },
];

/**
 * Runs the tour. `navigate(page, then)` shows a page. Resolves when it ends (finished, ended
 * or Escape). `marks` can be replaced in tests.
 */
export function runTour({ navigate, marks = TOUR_MARKS }) {
  return new Promise((resolve) => {
    const panel = el('div', 'coach');
    panel.setAttribute('role', 'dialog');
    panel.setAttribute('aria-modal', 'false');
    panel.setAttribute('aria-labelledby', 'coach-title');
    panel.tabIndex = -1;
    const count = el('p', 'coach-count num');
    const title = el('h2', 'coach-title');
    title.id = 'coach-title';
    const text = el('p', 'coach-text');
    const bar = el('div', 'coach-bar');
    const back = el('button', 'btn btn-small', 'Back');
    back.type = 'button';
    const end = el('button', 'btn-link', 'End tour');
    end.type = 'button';
    const next = el('button', 'btn btn-small btn-primary', 'Next');
    next.type = 'button';
    bar.append(end, back, next);
    panel.append(count, title, text, bar);
    document.body.append(panel);

    let i = 0;
    let marked = null;

    function unmark() {
      marked?.classList.remove('coach-target');
      marked = null;
    }

    function place(target) {
      const r = target?.getBoundingClientRect();
      const w = Math.min(320, window.innerWidth - 32);
      let left = 16;
      let top = 80;
      if (r && r.width) {
        left = Math.min(Math.max(16, r.left), window.innerWidth - w - 16);
        // Below the target when there is room, otherwise above it.
        top = r.bottom + 12 + 180 < window.innerHeight ? r.bottom + 12 : Math.max(16, r.top - 192);
      }
      // Position through the CSSOM (the page's CSP allows it; no inline style attribute).
      panel.style.left = `${Math.round(left)}px`;
      panel.style.top = `${Math.round(top)}px`;
      panel.style.width = `${Math.round(w)}px`;
    }

    function show() {
      const m = marks[i];
      unmark();
      navigate(m.page, () => {
        const target = document.querySelector(m.target) ?? document.querySelector(m.fallback);
        if (target) {
          target.classList.add('coach-target');
          marked = target;
        }
        place(target);
      });
      setText(count, `${i + 1} of ${marks.length}`);
      setText(title, m.title);
      setText(text, m.text);
      setHidden(back, i === 0);
      setText(next, i === marks.length - 1 ? 'Finish' : 'Next');
      panel.focus();
      announce(`Tour, ${i + 1} of ${marks.length}: ${m.title}. ${m.text}`);
    }

    function finish() {
      unmark();
      document.removeEventListener('keydown', onKey, true);
      panel.remove();
      resolve();
    }

    function onKey(e) {
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        finish();
      }
    }

    back.addEventListener('click', () => {
      i = Math.max(0, i - 1);
      show();
    });
    next.addEventListener('click', () => {
      if (i >= marks.length - 1) finish();
      else {
        i += 1;
        show();
      }
    });
    end.addEventListener('click', finish);
    document.addEventListener('keydown', onKey, true);
    show();
  });
}
