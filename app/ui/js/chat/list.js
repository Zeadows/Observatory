// The Chat page's chat list (pages/chat.js is the coordinator): grouped by day, search,
// pin, export, rename and delete, and the fold behind its toggle (Ctrl+B). The list is rebuilt
// only when its contents change; markList() updates the active and busy marks in place.
//
// S6a: the list is virtualised. Only the rows in view (and a buffer) are in the page; spacers
// stand in for the rest (the maths is in virtualfmt.js). Each group is a `role="list"` whose
// rows carry aria-setsize / aria-posinset, so a screen reader still hears "3 of 120". One chat
// is the list's tab stop (roving tabindex): Up / Down, Home / End and Page Up / Page Down move
// between chats, F2 renames and Delete moves the chat to the trash. The row with the tab stop
// is always kept drawn, so focus is never lost while scrolling, and the scroll position is
// kept when the list changes.

import { groupChats, resultsLabel, errorText } from './chatfmt.js';
import { announce } from '../announce.js';
import { iconButton } from './view.js';
import { svgIcon } from '../icons.js';
import { confirmDialog, promptDialog, toast } from './dialog.js';
import { openExportDialog } from './exportdialog.js';
import { listRows, estimateRow, offsetsOf, windowOf, rangesWith, anchorAt, scrollFor, moveIndex } from './virtualfmt.js';
import { $ } from '../dom.js';

const SEARCH_DEBOUNCE_MS = 180;
// Below this window width the chat list folds away behind its toggle (Ctrl+B); matches app.css.
const FOLD_LIST_MEDIA = '(max-width: 960px)';
const LIST_KEY = 'chat.listCollapsed';

export function startChatList(ctx) {
  const { page, listEl, searchEl, inputEl, mainEl } = ctx.dom;
  const { api, state, views, turns } = ctx;

  let summaries = [];
  let listError = null;
  let listLoaded = false;
  let query = '';
  let recentChats = []; // the newest chats (unfiltered list), for the Ctrl+K palette

  // ---- the virtual list's state ----
  let rows = []; // listRows(): headings and chats
  let offsets = new Float64Array(1);
  const heights = new Map(); // row key → measured height (kept across rebuilds)
  let made = new Map(); // row key → its element (for the current rows only)
  let drawn = ''; // the ranges drawn now, to skip redrawing the same thing
  let tabKey = null; // the chat row that is the list's tab stop
  let listMode = null; // 'groups' | 'results' | 'note'

  const heightOf = (row) => heights.get(row.key) ?? estimateRow(row);
  const indexOfKey = (key) => (key ? rows.findIndex((r) => r.key === key) : -1);

  function setTabStop(row, on) {
    const open = row.querySelector('.chat-open');
    if (open) open.tabIndex = on ? 0 : -1;
    for (const b of row.querySelectorAll('.chat-item-actions button')) b.tabIndex = on ? 0 : -1;
  }

  function listItem(r) {
    const { chat } = r;
    const row = document.createElement('div');
    row.className = 'chat-item';
    row.dataset.id = chat.id;
    row.dataset.key = r.key;
    row.setAttribute('role', 'listitem');
    row.setAttribute('aria-setsize', String(r.size));
    row.setAttribute('aria-posinset', String(r.pos));
    const open = document.createElement('button');
    open.type = 'button';
    open.className = 'chat-open';
    open.setAttribute('aria-keyshortcuts', 'F2 Delete');
    const title = document.createElement('span');
    title.className = 'chat-item-title';
    title.textContent = chat.title || 'New chat';
    open.append(title);
    if (chat.snippet) {
      const snip = document.createElement('span');
      snip.className = 'chat-item-snippet';
      snip.textContent = chat.snippet;
      open.append(snip);
    }
    open.addEventListener('click', () => ctx.openChat(chat.id));
    const actions = document.createElement('div');
    actions.className = 'chat-item-actions';
    const pinned = chat.pinned === true;
    if (pinned) row.classList.add('is-pinned');
    const pin = iconButton('pin', `${pinned ? 'Unpin' : 'Pin'} "${chat.title}"`, () => pinChat(chat.id, !pinned));
    pin.title = pinned ? 'Unpin' : 'Pin to the top';
    pin.setAttribute('aria-pressed', String(pinned));
    const exp = iconButton('download', `Export "${chat.title}"`, () => openExportDialog(api, chat.id, chat.title));
    exp.title = 'Export…';
    const rename = iconButton('pencil', `Rename "${chat.title}"`, () => renameChat(chat.id, chat.title));
    const del = iconButton('trash', `Delete "${chat.title}"`, () => deleteChat(chat.id, chat.title), 'danger');
    rename.title = 'Rename';
    del.title = 'Delete';
    actions.append(pin, exp, rename, del);
    row.append(open, actions);
    setTabStop(row, r.key === tabKey);
    markRow(row, ctx.busyIds());
    return row;
  }

  function heading(r) {
    const h = document.createElement('h3');
    h.className = 'chat-group';
    if (r.group === 0) h.classList.add('is-first');
    h.dataset.key = r.key;
    h.textContent = r.label;
    return h;
  }

  function listNote(text, retry) {
    const p = document.createElement('div');
    p.className = 'chat-list-empty';
    p.textContent = text;
    if (retry) {
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'btn btn-small';
      b.textContent = 'Try again';
      b.addEventListener('click', refreshList);
      p.append(b);
    }
    return p;
  }

  function pad(height) {
    const d = document.createElement('div');
    d.className = 'vlist-pad';
    d.setAttribute('aria-hidden', 'true');
    d.style.height = `${Math.max(0, Math.round(height))}px`;
    return d;
  }

  /** The element for row `i`, made once per list contents. */
  function elementFor(i) {
    const r = rows[i];
    let el = made.get(r.key);
    if (!el) {
      el = r.kind === 'group' ? heading(r) : listItem(r);
      made.set(r.key, el);
    }
    return el;
  }

  /**
   * Draws the rows in view (at scroll position `top`, the current one by default), plus the
   * tab stop row. Skipped when the same rows are already drawn, unless `force`.
   */
  function draw({ top = listEl.scrollTop, force = false } = {}) {
    if (listMode === 'note') return;
    const height = listEl.clientHeight || 800; // hidden: draw a screenful anyway
    const win = windowOf(offsets, top, height);
    const ranges = rangesWith(win, [indexOfKey(tabKey)]);
    const sig = ranges.map((x) => x.join('-')).join(',');
    if (!force && sig === drawn) return;
    drawn = sig;
    const focused = listEl.contains(document.activeElement) ? document.activeElement : null;
    const frag = document.createDocumentFragment();
    let at = 0;
    for (const [a, b] of ranges) {
      frag.append(pad(offsets[a] - offsets[at]));
      let list = null;
      for (let i = a; i < b; i++) {
        const r = rows[i];
        if (r.kind === 'group') {
          list = null;
          frag.append(elementFor(i));
          continue;
        }
        if (!list || list.dataset.group !== String(r.group)) {
          list = document.createElement('div');
          list.className = 'chat-group-list';
          list.setAttribute('role', 'list');
          list.dataset.group = String(r.group);
          const label = rows.find((x) => x.kind === 'group' && x.group === r.group)?.label;
          if (label) list.setAttribute('aria-label', label);
          frag.append(list);
        }
        list.append(elementFor(i));
      }
      at = b;
    }
    frag.append(pad(offsets[rows.length] - offsets[at]));
    listEl.replaceChildren(frag);
    // Moving an element out and back drops its focus: give it back without scrolling.
    if (focused?.isConnected && document.activeElement !== focused) focused.focus({ preventScroll: true });
    if (listEl.scrollTop !== top) listEl.scrollTop = top;
    measure(ranges);
  }

  /** Measures the rows just drawn; when an estimate was wrong, the spacers are corrected. */
  function measure(ranges) {
    if (!listEl.clientHeight) return; // hidden: nothing to measure
    let changed = false;
    for (const [a, b] of ranges) {
      for (let i = a; i < b; i++) {
        const el = made.get(rows[i].key);
        const h = el?.offsetHeight;
        if (h && Math.abs(h - heightOf(rows[i])) > 0.5) {
          heights.set(rows[i].key, h);
          changed = true;
        }
      }
    }
    if (!changed) return;
    offsets = offsetsOf(rows, heightOf);
    const pads = listEl.querySelectorAll(':scope > .vlist-pad');
    let at = 0;
    ranges.forEach(([a, b], k) => {
      if (pads[k]) pads[k].style.height = `${Math.round(offsets[a] - offsets[at])}px`;
      at = b;
    });
    const last = pads[pads.length - 1];
    if (last) last.style.height = `${Math.round(offsets[rows.length] - offsets[at])}px`;
  }

  function renderList() {
    const note = (text, retry) => {
      listMode = 'note';
      rows = [];
      made = new Map();
      drawn = '';
      listEl.dataset.total = '0';
      listEl.replaceChildren(listNote(text, retry));
    };
    if (listError) return note(`Could not load your chats. ${listError}`, true);
    if (!listLoaded) return note('Loading chats…');
    if (!summaries.length) return note(query ? `No chats match "${query}".` : 'No chats yet. Say hello to start one.');
    const mode = query ? 'results' : 'groups';
    // Kept across the rebuild: the row at the top of the view (unless at the very top, where
    // new chats should show), and only within the same kind of list.
    const top = listEl.scrollTop;
    const anchor = mode === listMode && top > 1 ? anchorAt(rows, offsets, top) : null;
    // And the focus: the same button of the same chat, or the chat now in its place.
    const focusedRow = listEl.contains(document.activeElement) ? document.activeElement.closest('.chat-item') : null;
    const focus = focusedRow ? {
      key: focusedRow.dataset.key,
      at: indexOfKey(focusedRow.dataset.key),
      part: [...focusedRow.querySelectorAll('button')].indexOf(document.activeElement),
    } : null;
    const groups = query ? [{ label: resultsLabel(summaries.length), chats: summaries }] : groupChats(summaries);
    rows = listRows(groups);
    made = new Map();
    offsets = offsetsOf(rows, heightOf);
    if (focus && indexOfKey(focus.key) < 0) {
      // The focused chat is gone (deleted): the next one takes its place.
      const near = rows.slice(Math.min(focus.at, rows.length - 1)).find((r) => r.kind === 'chat')
        ?? [...rows].reverse().find((r) => r.kind === 'chat');
      focus.key = near?.key ?? null;
      focus.part = 0;
    }
    if (focus?.key) tabKey = focus.key;
    if (indexOfKey(tabKey) < 0) {
      const active = state.current?.chat.id;
      tabKey = rows.find((r) => r.kind === 'chat' && r.id === active)?.key
        ?? rows.find((r) => r.kind === 'chat')?.key ?? null;
    }
    listEl.dataset.total = String(summaries.length);
    const keepTop = mode !== listMode ? 0 : (scrollFor(anchor, rows, offsets) ?? (top > 1 ? top : 0));
    listMode = mode;
    draw({ top: Math.max(0, Math.min(keepTop, offsets[rows.length])), force: true });
    if (focus?.key) {
      const el = made.get(focus.key);
      const buttons = el ? [...el.querySelectorAll('button')] : [];
      (buttons[focus.part] ?? buttons[0])?.focus({ preventScroll: true });
    }
  }

  function markRow(row, busy) {
    const on = row.dataset.id === state.current?.chat.id;
    row.classList.toggle('active', on);
    row.classList.toggle('busy', busy.has(row.dataset.id));
    const open = row.firstElementChild;
    if (on) open.setAttribute('aria-current', 'true'); else open.removeAttribute('aria-current');
  }

  /** Active and busy marks only; the list itself is not rebuilt. */
  function markList() {
    const busy = ctx.busyIds();
    for (const row of listEl.querySelectorAll('.chat-item')) markRow(row, busy);
  }

  // Scrolling draws the rows coming into view, once per frame.
  let scrollFrame = 0;
  listEl.addEventListener('scroll', () => {
    if (scrollFrame) return;
    scrollFrame = requestAnimationFrame(() => {
      scrollFrame = 0;
      draw();
    });
  }, { passive: true });
  // Shown again, or resized: the visible part changed.
  new ResizeObserver(() => draw({ force: true })).observe(listEl);

  /** Moves the tab stop to row `i`, scrolls it into view and focuses it. */
  function focusRow(i) {
    const r = rows[i];
    if (!r || r.kind !== 'chat') return;
    const old = made.get(tabKey);
    if (old) setTabStop(old, false);
    tabKey = r.key;
    const h = listEl.clientHeight;
    let top = listEl.scrollTop;
    // The first chat of a group brings its heading into view too.
    const from = rows[i - 1]?.kind === 'group' ? i - 1 : i;
    if (offsets[from] < top) top = offsets[from];
    else if (offsets[i + 1] > top + h) top = offsets[i + 1] - h;
    draw({ top, force: true });
    const el = made.get(r.key);
    setTabStop(el, true);
    el.querySelector('.chat-open')?.focus({ preventScroll: true });
  }

  // The tab stop follows focus (a click or Tab into a row).
  listEl.addEventListener('focusin', (e) => {
    const row = e.target.closest?.('.chat-item');
    if (!row || row.dataset.key === tabKey) return;
    const old = made.get(tabKey);
    if (old) setTabStop(old, false);
    tabKey = row.dataset.key;
    setTabStop(row, true);
  });

  listEl.addEventListener('keydown', (e) => {
    const row = e.target.closest?.('.chat-item');
    if (!row || e.ctrlKey || e.altKey || e.metaKey) return;
    const r = rows[indexOfKey(row.dataset.key)];
    if (!r) return;
    if (e.key === 'F2' && !e.shiftKey) {
      e.preventDefault();
      renameChat(r.id, r.chat.title);
      return;
    }
    if (e.key === 'Delete' && !e.shiftKey) {
      e.preventDefault();
      deleteChat(r.id, r.chat.title);
      return;
    }
    if (e.shiftKey) return;
    const page = Math.max(1, Math.floor(listEl.clientHeight / (heights.get(r.key) ?? estimateRow(r))) - 1);
    const next = moveIndex(rows, indexOfKey(r.key), e.key, page);
    if (next < 0) return;
    e.preventDefault();
    focusRow(next);
  });

  let listSeq = 0;
  let spokenQuery = ''; // the search whose result count was last announced
  async function refreshList() {
    const seq = ++listSeq;
    const asked = query;
    let found = null;
    try {
      const result = await api.list(query || undefined);
      if (seq !== listSeq) return;
      summaries = Array.isArray(result) ? result : [];
      if (!query) recentChats = summaries;
      listError = null;
      found = summaries.length;
    } catch (err) {
      if (seq !== listSeq) return;
      listError = errorText(err);
    }
    listLoaded = true;
    renderList();
    // S6b's announcer: the count once per new search (not on every refresh while it is shown).
    if (!asked) spokenQuery = '';
    else if (found !== null && asked !== spokenQuery) {
      spokenQuery = asked;
      announce(found ? `${resultsLabel(found)} in your chats.` : `No chats match "${asked}".`, { key: 'chat-search' });
    }
  }

  let searchTimer = 0;
  searchEl.addEventListener('input', () => {
    clearTimeout(searchTimer);
    searchTimer = setTimeout(() => {
      query = searchEl.value.trim();
      refreshList();
    }, SEARCH_DEBOUNCE_MS);
  });
  searchEl.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') {
      // Search now instead of waiting for the typing pause.
      e.preventDefault();
      clearTimeout(searchTimer);
      query = searchEl.value.trim();
      refreshList();
    } else if (e.key === 'Escape' && searchEl.value) {
      e.preventDefault();
      e.stopPropagation();
      searchEl.value = '';
      clearTimeout(searchTimer);
      query = '';
      refreshList();
    }
  });

  async function renameChat(id, oldTitle) {
    const title = await promptDialog({ title: 'Rename chat', label: 'Name', value: oldTitle });
    if (!title || title === oldTitle) return;
    try {
      await api.rename(id, title);
      const view = views.get(id);
      if (view) {
        view.chat.title = title;
        view.chat.titleSetByUser = true;
      }
      if (state.current?.chat.id === id) ctx.renderHead();
      await refreshList();
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
  }

  async function pinChat(id, pinned) {
    try {
      await api.pin(id, pinned);
      await refreshList();
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
  }

  async function deleteChat(id, title) {
    const running = ctx.busyIds().has(id);
    const ok = await confirmDialog({
      title: 'Delete this chat?',
      message: `"${title}" moves to the trash with the files sent in it. You can restore it from Settings › Data › Trash for 30 days.`
        + (running ? ' The reply being written will be stopped.' : ''),
      confirmLabel: 'Delete',
      danger: true,
    });
    if (!ok) return;
    try {
      await api.remove(id);
      const view = views.get(id);
      views.delete(id);
      if (view) {
        const ctl = turns.get(view);
        if (ctl) ctx.endTurn(ctl, { deleted: true });
        ctx.stopWatching(view);
        if (view === state.current) ctx.newChat();
      }
      await refreshList();
      toast('Chat moved to the trash.');
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
  }

  // ---- the chat list: docked, or folded behind its toggle (Ctrl+B) ----------------------
  // Wide windows: the toggle hides or shows the docked list (remembered). Narrow windows
  // (FOLD_LIST_MEDIA): the list is folded away and the toggle shows it over the conversation;
  // picking a chat, Esc or a click outside folds it again.
  const listToggle = $('#chat-list-toggle');
  const sideEl = $('.chat-side');
  const narrowList = matchMedia(FOLD_LIST_MEDIA);
  let listCollapsed = false;
  try { listCollapsed = localStorage.getItem(LIST_KEY) === '1'; } catch { /* preference only */ }
  let listOpen = false;
  const listShown = () => (narrowList.matches ? listOpen : !listCollapsed);

  function renderListFold() {
    const narrow = narrowList.matches;
    page.classList.toggle('list-collapsed', !narrow && listCollapsed);
    page.classList.toggle('list-open', narrow && listOpen);
    const shown = listShown();
    listToggle.setAttribute('aria-expanded', String(shown));
    const label = shown ? 'Hide the chat list' : 'Show the chat list';
    listToggle.setAttribute('aria-label', label);
    listToggle.title = `${label} (Ctrl+B)`;
  }

  function toggleList(show = !listShown()) {
    if (narrowList.matches) {
      listOpen = show;
    } else {
      listCollapsed = !show;
      try { localStorage.setItem(LIST_KEY, listCollapsed ? '1' : '0'); } catch { /* preference only */ }
    }
    renderListFold();
    if (show && narrowList.matches) searchEl.focus();
  }

  function foldListOverlay() {
    if (!listOpen) return;
    listOpen = false;
    renderListFold();
  }

  /** Wires the toggle, Ctrl+B and closing the fold. The coordinator calls it after the other
   * parts start, so its key handler runs after theirs. */
  function wireListFold() {
    listToggle.append(svgIcon(['M4 5h16v14H4Z', 'M10 5v14']));
    listToggle.firstElementChild.classList.add('icon-sm');
    listToggle.addEventListener('click', () => toggleList());
    narrowList.addEventListener('change', () => { listOpen = false; renderListFold(); });
    listEl.addEventListener('click', (e) => { if (e.target.closest('.chat-open')) foldListOverlay(); });
    $('#chat-new').addEventListener('click', foldListOverlay);
    mainEl.addEventListener('pointerdown', (e) => { if (listOpen && !sideEl.contains(e.target)) foldListOverlay(); });
    document.addEventListener('keydown', (e) => {
      if (!state.active || document.querySelector('dialog[open]')) return;
      if (e.ctrlKey && !e.shiftKey && !e.altKey && e.key.toLowerCase() === 'b') {
        e.preventDefault();
        toggleList();
      } else if (e.key === 'Escape' && listOpen && sideEl.contains(document.activeElement)) {
        foldListOverlay();
        inputEl.focus();
      }
    });
    renderListFold();
  }

  return {
    renderList, markList, refreshList, renameChat, pinChat, toggleList, listShown, wireListFold,
    recentChats: () => recentChats,
    summaryFor: (id) => summaries.find((x) => x.id === id),
  };
}
