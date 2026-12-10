// S12a: the one sidebar (index.html `#sidebar`): New chat, Search, the pages, the chats and
// Settings at the bottom. It folds to icons with the top bar's toggle or Ctrl+B; the folded
// state is remembered (localStorage, a convenience only). In a narrow window
// (FOLD_MEDIA) it is folded by default and the toggle opens it over the page instead; picking a
// chat or a page, Esc, or a click outside folds it again (as the S6a chat list did).
//
// The pure part (`sidebarState`) runs under `node --test`.

import { svgIcon } from './icons.js';

/** Below this window width the sidebar starts folded and opens over the page. Matches shell.css. */
export const FOLD_MEDIA = '(max-width: 960px)';
export const FOLD_KEY = 'observatory.sidebar.folded';
/** S12b: Settings › Appearance › "Sidebar when Observatory starts" (remember | open | folded),
 *  cached here by settings/interface.js so the first frame is right. */
export const SIDEBAR_START_KEY = 'observatory.sidebar.start';

/** S12b: whether the sidebar starts folded: the start choice, else the remembered fold. */
export function startFolded(start, remembered) {
  if (start === 'open') return false;
  if (start === 'folded') return true;
  return Boolean(remembered);
}

/**
 * What the sidebar looks like: `{ mode: 'open' | 'folded' | 'overlay', expanded }`, from the
 * remembered fold (`folded`), whether the window is narrow, and whether the overlay is open.
 * `expanded` is what the toggle's aria-expanded says (the full sidebar with the chats is shown).
 */
export function sidebarState({ folded, narrow, overlay }) {
  if (narrow) return overlay ? { mode: 'overlay', expanded: true } : { mode: 'folded', expanded: false };
  return folded ? { mode: 'folded', expanded: false } : { mode: 'open', expanded: true };
}

/** The toggle's words for a state. */
export function toggleLabel(expanded) {
  return expanded ? 'Fold the sidebar' : 'Show the sidebar';
}

function recall(storage) {
  try { return startFolded(storage?.getItem(SIDEBAR_START_KEY), storage?.getItem(FOLD_KEY) === '1'); } catch { return false; }
}
function remember(storage, folded) {
  try { storage?.setItem(FOLD_KEY, folded ? '1' : '0'); } catch { /* a convenience only */ }
}

/**
 * Starts the fold. `onSearch()` focuses the chat search (after unfolding). Returns
 * { toggle(show?), expanded(), closeOverlay(), reveal() }.
 */
export function startSidebar({ onSearch = () => {} } = {}) {
  const shell = document.querySelector('.shell');
  const sidebar = document.querySelector('#sidebar');
  const button = document.querySelector('#sidebar-toggle');
  const searchBtn = document.querySelector('#sidebar-search');
  let storage = null;
  try { storage = window.localStorage; } catch { /* no storage: not remembered */ }
  const narrowQuery = window.matchMedia?.(FOLD_MEDIA) ?? { matches: false, addEventListener() {} };
  let folded = recall(storage);
  let overlay = false;

  const state = () => sidebarState({ folded, narrow: narrowQuery.matches, overlay });

  function render() {
    const st = state();
    if (shell.dataset.sidebar !== st.mode) shell.dataset.sidebar = st.mode;
    button.setAttribute('aria-expanded', String(st.expanded));
    const label = toggleLabel(st.expanded);
    if (button.getAttribute('aria-label') !== label) button.setAttribute('aria-label', label);
    button.title = `${label} (Ctrl+B)`;
  }

  /** Shows (`show` true) or folds the sidebar; with no argument, switches it. */
  function toggle(show = !state().expanded) {
    if (narrowQuery.matches) overlay = show;
    else {
      folded = !show;
      remember(storage, folded);
    }
    render();
  }

  function closeOverlay() {
    if (!overlay) return;
    overlay = false;
    render();
  }

  /** Unfolds the sidebar (or opens the overlay) if it is folded, so the chats can be seen. */
  function reveal() {
    if (!state().expanded) toggle(true);
  }

  button.append(svgIcon(['M4 5h16v14H4Z', 'M9.5 5v14']));
  button.addEventListener('click', () => toggle());
  searchBtn?.addEventListener('click', () => {
    reveal();
    onSearch();
  });
  narrowQuery.addEventListener?.('change', () => { overlay = false; render(); });
  // A chat or a page picked in the overlay folds it again.
  sidebar.addEventListener('click', (e) => {
    if (overlay && e.target.closest('.chat-open, .side-link, #chat-new')) closeOverlay();
  });
  document.addEventListener('pointerdown', (e) => {
    if (overlay && !sidebar.contains(e.target) && !button.contains(e.target)) closeOverlay();
  });
  document.addEventListener('keydown', (e) => {
    if (document.querySelector('dialog[open]')) return;
    if (e.ctrlKey && !e.shiftKey && !e.altKey && !e.metaKey && e.key.toLowerCase() === 'b') {
      e.preventDefault();
      toggle();
    } else if (e.key === 'Escape' && overlay && sidebar.contains(document.activeElement)) {
      closeOverlay();
      button.focus();
    }
  });
  render();
  return { toggle, expanded: () => state().expanded, closeOverlay, reveal };
}
