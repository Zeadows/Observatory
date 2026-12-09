// The search box at the top of Settings (S6b). It reads the cards and rows of every tab from
// the page each time the query changes (so rows built later, like loaded models or skills, are
// found too), shows only what matches from all tabs at once with a heading per section, and
// marks the matching words with the CSS Custom Highlight API (no change to the page's text).
// Clearing the search, or choosing a tab, puts the tabs back as they were. Ctrl+F or "/" on
// the Settings page focuses it; Esc clears it; Enter goes to the first match.

import { el, setText, setHidden } from '../dom.js';
import { svgIcon } from '../icons.js';
import { button } from './ui.js';
import { filterSettings, matchRanges, resultText } from './searchfmt.js';
import { announce } from '../announce.js';

const HIGHLIGHT = 'settings-search';
const SEARCH_ICON = ['M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14Z', 'M20 20l-4-4'];
const FOCUSABLE = 'input:not([type="hidden"]):not(:disabled), select:not(:disabled), textarea:not(:disabled), button:not(:disabled), [tabindex="0"]';

const isEditable = (t) => t instanceof Element && (t.closest('input, textarea, select, [contenteditable="true"]') !== null);

/**
 * `page` the Settings page, `tabsEl` its tab list, `panels` Map id → panel, `tabs` [{ id, label }],
 * `isActive()` whether Settings is shown, `showTab(id)` to open a tab after the search ends.
 * Returns { focus(), clear(), input }.
 */
export function buildSettingsSearch({ page, tabsEl, panels, tabs, isActive, showTab }) {
  const box = el('div', 'settings-search');
  box.setAttribute('role', 'search');
  const icon = svgIcon(SEARCH_ICON);
  icon.classList.add('icon-sm');
  const input = el('input', 'settings-search-input');
  input.type = 'search';
  input.id = 'settings-search';
  input.placeholder = 'Search settings';
  input.autocomplete = 'off';
  input.spellcheck = false;
  input.setAttribute('aria-label', 'Search settings');
  input.setAttribute('aria-keyshortcuts', 'Control+F /');
  input.setAttribute('aria-describedby', 'settings-search-result');
  const keys = el('span', 'settings-search-keys');
  keys.setAttribute('aria-hidden', 'true');
  keys.append(el('kbd', null, 'Ctrl F'));
  const result = el('p', 'settings-search-result');
  result.id = 'settings-search-result';
  box.append(icon, input, keys);
  const empty = el('div', 'settings-search-empty');
  empty.hidden = true;
  const emptyText = el('p', 'set-help');
  const clearBtn = button('Clear the search', 'btn btn-small');
  clearBtn.addEventListener('click', () => { clear(); input.focus(); });
  empty.append(emptyText, clearBtn);
  page.prepend(box, result);
  page.querySelector('.settings-panels')?.prepend(empty);

  // A heading per section, shown only while searching (the tabs say it otherwise).
  const headings = new Map();
  for (const t of tabs) {
    const h = el('h2', 'settings-search-heading', t.label);
    panels.get(t.id).prepend(h);
    headings.set(t.id, h);
  }

  let query = '';
  let firstHit = null;

  /** The page as searchable data, with the elements behind each id. */
  function read() {
    const els = new Map();
    let n = 0;
    const id = (node) => {
      const key = `s${n++}`;
      els.set(key, node);
      return key;
    };
    const sections = tabs.map((t) => ({
      id: t.id,
      label: t.label,
      cards: [...panels.get(t.id).querySelectorAll('.set-card')].map((card) => ({
        id: id(card),
        title: card.querySelector('.set-card-title')?.textContent ?? '',
        desc: card.querySelector('.set-desc')?.textContent ?? '',
        rows: [...card.querySelectorAll('.set-row')].filter((r) => r.querySelector('.set-label')).map((r) => ({
          id: id(r),
          label: r.querySelector('.set-label')?.textContent ?? '',
          help: r.querySelector('.set-help')?.textContent ?? '',
        })),
      })),
    }));
    return { sections, els };
  }

  function highlight(nodes, words) {
    const registry = globalThis.CSS?.highlights;
    if (!registry || typeof Highlight !== 'function') return;
    const ranges = [];
    for (const node of nodes) {
      if (!node) continue;
      const walker = document.createTreeWalker(node, NodeFilter.SHOW_TEXT);
      for (let t = walker.nextNode(); t; t = walker.nextNode()) {
        for (const [a, b] of matchRanges(t.data, words)) {
          const r = new Range();
          r.setStart(t, a);
          r.setEnd(t, b);
          ranges.push(r);
        }
      }
    }
    if (ranges.length) registry.set(HIGHLIGHT, new Highlight(...ranges));
    else registry.delete(HIGHLIGHT);
  }

  function reset() {
    page.classList.remove('is-searching');
    for (const node of page.querySelectorAll('.search-hit, .search-miss, .search-none')) {
      node.classList.remove('search-hit', 'search-miss', 'search-none');
    }
    for (const b of tabsEl.querySelectorAll('[role="tab"]')) b.removeAttribute('data-matches');
    globalThis.CSS?.highlights?.delete(HIGHLIGHT);
    setHidden(empty, true);
    firstHit = null;
  }

  function apply() {
    reset();
    const q = input.value.trim();
    query = q;
    setText(result, '');
    if (!q) return;
    const { sections, els } = read();
    const found = filterSettings(sections, q);
    page.classList.add('is-searching');
    const shown = new Map(found.sections.map((s) => [s.id, s]));
    const marked = [];
    for (const t of tabs) {
      const panel = panels.get(t.id);
      const hit = shown.get(t.id);
      const tabBtn = tabsEl.querySelector(`#settings-tab-${t.id}`);
      if (!hit) {
        tabBtn?.classList.add('search-none');
        continue;
      }
      panel.classList.add('search-hit');
      const cardsShown = new Map(hit.cards.map((c) => [c.id, c]));
      let count = 0;
      for (const c of sections.find((s) => s.id === t.id).cards) {
        const card = els.get(c.id);
        const show = cardsShown.get(c.id);
        if (!show) {
          card.classList.add('search-miss');
          continue;
        }
        if (show.whole) {
          count += 1;
          marked.push(card.querySelector('.set-card-title'), card.querySelector('.set-desc'));
          for (const r of c.rows) marked.push(els.get(r.id).querySelector('.set-row-text'));
          firstHit ??= card;
          continue;
        }
        marked.push(card.querySelector('.set-card-title'));
        const rows = new Set(show.rows);
        for (const r of c.rows) {
          const rowEl = els.get(r.id);
          if (rows.has(r.id)) {
            count += 1;
            marked.push(rowEl.querySelector('.set-row-text'));
            firstHit ??= rowEl;
          } else {
            rowEl.classList.add('search-miss');
          }
        }
      }
      // Panels whose content is not cards (a whole section match) still count once.
      if (!count && hit.whole) firstHit ??= panel;
      tabBtn?.setAttribute('data-matches', String(Math.max(count, hit.whole ? 1 : 0)));
      marked.push(headings.get(t.id));
    }
    highlight(marked, found.words);
    const text = resultText(found, q);
    setText(result, found.total ? text : '');
    setText(emptyText, found.total ? '' : text);
    setHidden(empty, Boolean(found.total));
    announce(text, { key: 'settings-search' });
  }

  function clear() {
    if (!input.value && !query) return;
    input.value = '';
    apply();
  }

  function goToFirst() {
    if (!firstHit) return;
    firstHit.scrollIntoView({ block: 'center' });
    const target = firstHit.matches?.(FOCUSABLE) ? firstHit : firstHit.querySelector(FOCUSABLE);
    target?.focus();
  }

  input.addEventListener('input', apply);
  input.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      if (input.value) clear();
      else input.blur();
    } else if (e.key === 'Enter') {
      e.preventDefault();
      goToFirst();
    }
  });
  // Choosing a tab ends the search and shows that tab as usual.
  tabsEl.addEventListener('click', () => { if (query) clear(); }, true);
  tabsEl.addEventListener('keydown', () => { if (query) clear(); }, true);

  document.addEventListener('keydown', (e) => {
    if (!isActive() || document.querySelector('dialog[open]')) return;
    const ctrlF = (e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === 'f';
    const slash = e.key === '/' && !e.ctrlKey && !e.metaKey && !e.altKey && !isEditable(e.target);
    if (!ctrlF && !slash) return;
    e.preventDefault();
    focus();
  });

  function focus() {
    input.focus();
    input.select();
  }

  return {
    input,
    focus,
    clear,
    /** Search for `text` (the palette's "Settings: search"). */
    search(text) {
      input.value = text ?? '';
      apply();
      focus();
    },
    /** After a tab opens by other means (palette, links), the search must not hide it. */
    end() {
      if (query) clear();
    },
    showTab,
  };
}
