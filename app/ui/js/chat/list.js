// The Chat page's chat list (pages/chat.js is the coordinator): grouped by day, search,
// pin, export, rename and delete, and the fold behind its toggle (Ctrl+B). The list is rebuilt
// only when its contents change; markList() updates the active and busy marks in place.

import { groupChats, resultsLabel, errorText } from './chatfmt.js';
import { iconButton } from './view.js';
import { svgIcon } from '../icons.js';
import { confirmDialog, promptDialog, toast } from './dialog.js';
import { openExportDialog } from './exportdialog.js';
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

  function listItem(chat) {
    const row = document.createElement('div');
    row.className = 'chat-item';
    row.dataset.id = chat.id;
    const open = document.createElement('button');
    open.type = 'button';
    open.className = 'chat-open';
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
    return row;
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

  function renderList() {
    const frag = document.createDocumentFragment();
    if (listError) {
      frag.append(listNote(`Could not load your chats. ${listError}`, true));
    } else if (!listLoaded) {
      frag.append(listNote('Loading chats…'));
    } else if (!summaries.length) {
      frag.append(listNote(query ? `No chats match "${query}".` : 'No chats yet. Say hello to start one.'));
    } else if (query) {
      const h = document.createElement('h3');
      h.className = 'chat-group';
      h.textContent = resultsLabel(summaries.length);
      frag.append(h, ...summaries.map(listItem));
    } else {
      for (const group of groupChats(summaries)) {
        const h = document.createElement('h3');
        h.className = 'chat-group';
        h.textContent = group.label;
        frag.append(h, ...group.chats.map(listItem));
      }
    }
    listEl.replaceChildren(frag);
    markList();
  }

  /** Active and busy marks only; the list itself is not rebuilt. */
  function markList() {
    const busy = ctx.busyIds();
    for (const row of listEl.querySelectorAll('.chat-item')) {
      const on = row.dataset.id === state.current?.chat.id;
      row.classList.toggle('active', on);
      row.classList.toggle('busy', busy.has(row.dataset.id));
      const open = row.firstElementChild;
      if (on) open.setAttribute('aria-current', 'true'); else open.removeAttribute('aria-current');
    }
  }

  let listSeq = 0;
  async function refreshList() {
    const seq = ++listSeq;
    try {
      const result = await api.list(query || undefined);
      if (seq !== listSeq) return;
      summaries = Array.isArray(result) ? result : [];
      if (!query) recentChats = summaries;
      listError = null;
    } catch (err) {
      if (seq !== listSeq) return;
      listError = errorText(err);
    }
    listLoaded = true;
    renderList();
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
