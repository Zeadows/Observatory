// Chat page: LOCAL's chat (public/js/chat.js and sidebar.js) as an Observatory page.
// Chat list with search, rename and delete; a conversation per chat, built once and patched;
// streaming replies with reasoning, stop, edit the last message, regenerate and copy; a model
// picker. Everything goes through chat/api.js (the Phase 2c contract).
//
// Live-view rule (as on the Monitor): stream events only update the turn's state; the reply is
// drawn at most once per animation frame, and not at all while the page or the window is
// hidden or another chat is shown. It catches up when it becomes visible.

import { chatApi } from '../chat/api.js';
import {
  groupChats, resultsLabel, modelLabel, modelTitle, chooseModel, lastIndexOfRole, errorText,
} from '../chat/chatfmt.js';
import { newTurn, applyEvent, isLive, measuredFirstToken, liveMessage } from '../chat/stream.js';
import { ChatView, chatIcon, iconButton } from '../chat/view.js';
import { confirmDialog, promptDialog, toast } from '../chat/dialog.js';
import { navigate } from '../shell.js';

const MODEL_KEY = 'chat.model';
const SEARCH_DEBOUNCE_MS = 180;
const SAVE_WAIT_MS = 15000; // after turn_finished; then the reply shows as interrupted
const MAX_CACHED_VIEWS = 12;
const SUGGESTIONS = [
  'Explain how a rainbow forms, simply',
  'Help me write a short, friendly email',
  'Give me three ideas for a weekend project',
];

const $ = (sel) => document.querySelector(sel);

function savedModel() {
  try { return localStorage.getItem(MODEL_KEY); } catch { return null; }
}

function rememberModel(name) {
  try { localStorage.setItem(MODEL_KEY, name); } catch { /* preference only */ }
}

const now = () => performance.now();

/**
 * Starts the Chat page against the Tauri bridge. Returns { setActive(bool), actions } for the
 * shell. Never throws for "Ollama is off": that is a state the page shows.
 */
export function startChat(tauri) {
  const api = chatApi(tauri);
  const page = $('[data-page="chat"]');
  const listEl = $('#chat-list');
  const searchEl = $('#chat-search');
  const titleEl = $('#chat-title');
  const renameBtn = $('#chat-rename');
  const modelEl = $('#chat-model');
  const bannerEl = $('#chat-banner');
  const scrollEl = $('#chat-scroll');
  const jumpEl = $('#chat-jump');
  const formEl = $('#chat-composer');
  const inputEl = $('#chat-input');
  const sendEl = $('#chat-send');

  let active = false;
  let summaries = [];
  let listError = null;
  let listLoaded = false;
  let query = '';
  let models = { reachable: null, version: null, models: [], error: null };
  let modelsLoading = false;
  let selectedModel = null;
  const views = new Map(); // chat id → ChatView (built once)
  const turns = new Map(); // ChatView → running turn controller
  let current = null; // the ChatView on screen (chat.id null = a new chat not sent yet)
  let openToken = 0;
  let pendingIds = 0;

  const visible = () => active && !document.hidden;
  const shown = (view) => visible() && view === current;

  // ---- helpers ------------------------------------------------------------------------

  async function copyText(text, button) {
    try {
      await navigator.clipboard.writeText(text);
      if (!button) return;
      button.classList.add('copied');
      if (button.classList.contains('md-copy')) {
        button.textContent = 'Copied';
        setTimeout(() => { button.textContent = 'Copy'; button.classList.remove('copied'); }, 1400);
      } else {
        const old = button.firstElementChild;
        button.replaceChildren(chatIcon('check'));
        setTimeout(() => { button.replaceChildren(old); button.classList.remove('copied'); }, 1400);
      }
    } catch {
      toast('Could not copy. Select the text and press Ctrl+C instead.', { kind: 'error' });
    }
  }

  const nearBottom = () => scrollEl.scrollHeight - scrollEl.scrollTop - scrollEl.clientHeight < 120;
  const scrollToBottom = () => { scrollEl.scrollTop = scrollEl.scrollHeight; };

  function busyIds() {
    const ids = new Set();
    for (const ctl of turns.values()) if (ctl.view.chat.id) ids.add(ctl.view.chat.id);
    return ids;
  }

  // ---- chat list ----------------------------------------------------------------------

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
    open.addEventListener('click', () => openChat(chat.id));
    const actions = document.createElement('div');
    actions.className = 'chat-item-actions';
    const rename = iconButton('pencil', `Rename "${chat.title}"`, () => renameChat(chat.id, chat.title));
    const del = iconButton('trash', `Delete "${chat.title}"`, () => deleteChat(chat.id, chat.title), 'danger');
    rename.title = 'Rename';
    del.title = 'Delete';
    actions.append(rename, del);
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
    const busy = busyIds();
    for (const row of listEl.querySelectorAll('.chat-item')) {
      const on = row.dataset.id === current?.chat.id;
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
      if (current?.chat.id === id) renderHead();
      await refreshList();
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
  }

  async function deleteChat(id, title) {
    const running = busyIds().has(id);
    const ok = await confirmDialog({
      title: 'Delete this chat?',
      message: `"${title}" will be permanently deleted from this PC. This can't be undone.`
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
        if (ctl) endTurn(ctl, { deleted: true });
        if (view === current) newChat();
      }
      await refreshList();
      toast('Chat deleted.');
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
  }

  // ---- models and Ollama --------------------------------------------------------------

  function renderModels() {
    const list = models.models ?? [];
    const options = [];
    if (modelsLoading && models.reachable === null) {
      options.push(new Option('Loading models…', ''));
    } else if (!models.reachable) {
      options.push(new Option('Ollama is not running', ''));
    } else if (!list.length) {
      options.push(new Option('No models installed', ''));
    } else {
      for (const m of list) {
        const o = new Option(modelLabel(m), m.name);
        o.title = modelTitle(m);
        options.push(o);
      }
    }
    modelEl.replaceChildren(...options);
    modelEl.disabled = !list.length || !models.reachable;
    selectedModel = chooseModel(list, { chatModel: current?.model ?? current?.chat.model, saved: savedModel() });
    if (selectedModel) modelEl.value = selectedModel;
    const info = list.find((m) => m.name === selectedModel);
    modelEl.title = info ? modelTitle(info) : 'Model for the next reply';
    renderBanner();
    renderComposer();
  }

  function renderBanner() {
    let text = null;
    if (models.reachable === false) {
      text = "Can't reach Ollama. Start Ollama, then try again.";
      if (models.error) text += ` (${models.error})`;
    } else if (models.reachable && !models.models?.length) {
      text = 'No local models are installed. Install one with "ollama pull llama3.2", then try again.';
    }
    bannerEl.hidden = !text;
    if (!text) {
      bannerEl.replaceChildren();
      return;
    }
    const span = document.createElement('span');
    span.textContent = text;
    const retry = document.createElement('button');
    retry.type = 'button';
    retry.className = 'btn btn-small';
    retry.textContent = modelsLoading ? 'Checking…' : 'Try again';
    retry.disabled = modelsLoading;
    retry.addEventListener('click', loadModels);
    bannerEl.replaceChildren(chatIcon('alert', 'md'), span, retry);
  }

  async function loadModels() {
    if (modelsLoading) return;
    modelsLoading = true;
    renderBanner();
    try {
      const result = await api.models();
      models = {
        reachable: Boolean(result?.reachable),
        version: result?.version ?? null,
        models: Array.isArray(result?.models) ? result.models : [],
        error: result?.error ?? null,
      };
    } catch (err) {
      models = { reachable: false, version: null, models: [], error: errorText(err) };
    }
    modelsLoading = false;
    renderModels();
  }

  modelEl.addEventListener('change', () => {
    selectedModel = modelEl.value || null;
    if (!selectedModel) return;
    rememberModel(selectedModel);
    if (current) current.model = selectedModel;
    const info = models.models.find((m) => m.name === selectedModel);
    modelEl.title = info ? modelTitle(info) : '';
  });

  // ---- conversation ---------------------------------------------------------------------

  let emptyEl = null;
  function emptyState() {
    if (emptyEl) return emptyEl;
    emptyEl = document.createElement('div');
    emptyEl.className = 'chat-empty';
    const mark = document.createElement('div');
    mark.className = 'chat-empty-mark';
    mark.append(chatIcon('chat', 'lg'));
    const h = document.createElement('h2');
    h.textContent = 'What can I help with?';
    const p = document.createElement('p');
    p.textContent = 'Everything stays on this PC. No internet needed.';
    const chips = document.createElement('div');
    chips.className = 'suggestions';
    for (const s of SUGGESTIONS) {
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'suggestion';
      b.textContent = s;
      b.addEventListener('click', () => {
        inputEl.value = s;
        autosize();
        renderComposer();
        inputEl.focus();
      });
      chips.append(b);
    }
    emptyEl.append(mark, h, p, chips);
    return emptyEl;
  }

  /** Puts the current chat (or the empty state) in the scroller, without rebuilding it. */
  function renderStage() {
    const want = !current || current.isEmpty ? emptyState() : current.el;
    if (scrollEl.firstElementChild !== want) scrollEl.replaceChildren(want);
    scrollEl.classList.toggle('is-empty', want === emptyEl);
  }

  function renderHead() {
    const title = current?.chat.title || 'New chat';
    if (titleEl.textContent !== title) titleEl.textContent = title;
    titleEl.title = title;
    renameBtn.hidden = !current?.chat.id;
  }

  const handlers = {
    copy: copyText,
    edit: (view, msg, text) => editLast(view, msg, text),
    regenerate: (view) => regenerate(view),
    retry: (view) => regenerate(view),
  };

  function newDraft() {
    return new ChatView({ id: null, title: 'New chat', messages: [] }, handlers);
  }

  function show(view, { focus = true } = {}) {
    if (current && current !== view) current.scrollTop = scrollEl.scrollTop;
    current?.cancelEdit();
    current = view;
    renderStage();
    renderHead();
    renderModels();
    markList();
    const ctl = turns.get(view);
    if (ctl) drawTurn(ctl);
    if (view.scrollTop === null || ctl) scrollToBottom();
    else scrollEl.scrollTop = view.scrollTop;
    updateJump();
    if (focus && active) inputEl.focus();
  }

  function newChat() {
    if (current && current.chat.id === null && current.isEmpty) {
      inputEl.focus();
      return;
    }
    show(newDraft());
  }

  function trimCache() {
    if (views.size <= MAX_CACHED_VIEWS) return;
    for (const [id, view] of views) {
      if (views.size <= MAX_CACHED_VIEWS) break;
      if (view !== current && !turns.has(view)) views.delete(id);
    }
  }

  async function openChat(id) {
    if (current?.chat.id === id) {
      inputEl.focus();
      return;
    }
    const token = ++openToken;
    let view = views.get(id);
    if (!view) {
      try {
        const chat = await api.get(id);
        if (token !== openToken) return;
        if (!chat) {
          toast('That chat no longer exists.', { kind: 'error' });
          refreshList();
          return;
        }
        chat.messages = Array.isArray(chat.messages) ? chat.messages : [];
        view = new ChatView(chat, handlers);
        views.set(id, view);
        trimCache();
      } catch (err) {
        if (token === openToken) toast(`Could not open the chat. ${errorText(err)}`, { kind: 'error' });
        return;
      }
    }
    show(view);
  }

  // ---- composer -------------------------------------------------------------------------

  function autosize() {
    inputEl.style.height = 'auto';
    inputEl.style.height = `${Math.min(inputEl.scrollHeight, 240)}px`;
  }

  function sendBlocker() {
    if (!models.reachable) return models.reachable === null ? 'Checking Ollama…' : 'Ollama is not running';
    if (!selectedModel) return 'Install a model first';
    if (!inputEl.value.trim()) return 'Type a message first';
    return null;
  }

  function renderComposer() {
    const ctl = current && turns.get(current);
    const stopMode = Boolean(ctl);
    sendEl.classList.toggle('is-stop', stopMode);
    const icon = stopMode ? 'stop' : 'send';
    if (sendEl.dataset.icon !== icon) {
      sendEl.dataset.icon = icon;
      sendEl.replaceChildren(chatIcon(icon, 'md'));
    }
    if (stopMode) {
      sendEl.disabled = ctl.stopping;
      sendEl.setAttribute('aria-label', 'Stop');
      sendEl.title = ctl.stopping ? 'Stopping…' : 'Stop (Esc)';
    } else {
      const blocker = sendBlocker();
      sendEl.disabled = Boolean(blocker);
      sendEl.setAttribute('aria-label', 'Send');
      sendEl.title = blocker ?? 'Send (Enter)';
    }
    inputEl.placeholder = models.reachable === false ? 'Start Ollama to chat' : 'Message your local AI';
  }

  // ---- turns ----------------------------------------------------------------------------

  /** Draws the live reply for `ctl` now, if its chat is on screen. */
  function drawTurn(ctl) {
    ctl.frame = 0;
    if (!ctl.live || !shown(ctl.view)) {
      ctl.dirty = true;
      return;
    }
    ctl.dirty = false;
    const stick = nearBottom();
    ctl.live.render(ctl.turn, { stopping: ctl.stopping });
    if (stick) scrollToBottom();
    updateJump();
  }

  function schedule(ctl) {
    if (ctl.frame || !shown(ctl.view)) {
      ctl.dirty = true;
      return;
    }
    ctl.frame = requestAnimationFrame(() => drawTurn(ctl));
  }

  function onStart(ctl) {
    const { view, turn } = ctl;
    if (!view.chat.id && turn.chatId) {
      view.chat.id = turn.chatId;
      views.set(turn.chatId, view);
    }
    if (turn.summary?.title) view.chat.title = turn.summary.title;
    if (turn.userMessage && ctl.pendingId) view.replace(ctl.pendingId, turn.userMessage);
    ctl.pendingId = null;
    ctl.live.setId(turn.assistantId);
    if (view === current) renderHead();
    if (ctl.stopRequested) stop(view);
    refreshList();
  }

  /** Ends a turn: swaps in the stored (or interrupted) message and frees the chat. */
  function endTurn(ctl, { message = null, deleted = false } = {}) {
    if (ctl.ended) return;
    ctl.ended = true;
    clearTimeout(ctl.saveTimer);
    if (ctl.frame) cancelAnimationFrame(ctl.frame);
    const { view, turn } = ctl;
    turns.delete(view);
    if (deleted) return;
    const extra = { firstTokenMs: turn.stats?.time_to_first_token_ms ?? measuredFirstToken(turn) };
    const stick = view === current && nearBottom();
    view.finishLive(message ?? liveMessage(turn, { model: ctl.model, interrupted: true }), extra);
    if (turn.summary?.title) view.chat.title = turn.summary.title;
    view.chat.model = ctl.model;
    view.setBusy(false);
    if (view === current) {
      renderHead();
      renderComposer();
      if (stick) scrollToBottom();
      updateJump();
    } else if (message?.error) {
      toast(`A reply in "${view.chat.title}" failed: ${message.error}`, { kind: 'error', timeout: 7000 });
    }
    markList();
    refreshList();
  }

  function onEvent(ctl, ev) {
    if (ctl.ended) return;
    const changed = applyEvent(ctl.turn, ev, now());
    if (changed.has('start')) onStart(ctl);
    if (changed.has('saved')) {
      endTurn(ctl, { message: ctl.turn.saved ?? liveMessage(ctl.turn, { model: ctl.model }) });
      return;
    }
    if (changed.has('finished')) {
      // The stored message should follow at once. If it never comes, say so.
      clearTimeout(ctl.saveTimer);
      ctl.saveTimer = setTimeout(() => endTurn(ctl), SAVE_WAIT_MS);
    }
    if (changed.size) schedule(ctl);
  }

  /**
   * Runs one reply in `view`. `call(onEvent)` starts it (chat_send / chat_edit /
   * chat_regenerate); `undo()` puts the view back if the core refuses before it starts.
   */
  async function runTurn(view, { call, undo, pendingId = null }) {
    const ctl = {
      view, turn: newTurn(now()), model: selectedModel, pendingId,
      live: null, frame: 0, dirty: false, stopping: false, stopRequested: false, ended: false, saveTimer: 0,
    };
    turns.set(view, ctl);
    ctl.live = view.startLive();
    view.setBusy(true);
    renderStage();
    if (view === current) {
      renderComposer();
      scrollToBottom();
    }
    markList();
    schedule(ctl);
    try {
      await call((ev) => onEvent(ctl, ev));
    } catch (err) {
      if (ctl.ended) return;
      const text = errorText(err);
      if (ctl.turn.chatId) {
        // Refused after it started (should not happen): keep what was written.
        ctl.turn.error = text;
        endTurn(ctl);
        return;
      }
      ctl.ended = true;
      if (ctl.frame) cancelAnimationFrame(ctl.frame);
      turns.delete(view);
      view.dropLive();
      undo();
      view.setBusy(false);
      if (view === current) {
        renderStage();
        renderComposer();
      }
      markList();
      toast(text, { kind: 'error', timeout: 7000 });
      if (/model|ollama/i.test(text)) loadModels();
    }
  }

  function send() {
    const view = current;
    if (!view || turns.has(view) || sendBlocker()) return;
    const text = inputEl.value;
    inputEl.value = '';
    autosize();
    const pendingId = `pending-${++pendingIds}`;
    view.append({ id: pendingId, role: 'user', content: text, createdAt: new Date().toISOString(), pending: true });
    const chatId = view.chat.id;
    const model = selectedModel;
    runTurn(view, {
      pendingId,
      call: (onEv) => api.send({ chatId, content: text, model }, onEv),
      undo: () => {
        const i = view.rows.findIndex((r) => r.msg.id === pendingId);
        if (i >= 0) view.truncate(i);
        // Give the words back, as LOCAL does, unless something new was typed meanwhile.
        if (view === current && !inputEl.value) {
          inputEl.value = text;
          autosize();
        }
      },
    });
  }

  function editLast(view, msg, text) {
    if (turns.has(view) || !view.chat.id || !selectedModel || !models.reachable) {
      if (!models.reachable || !selectedModel) toast(sendBlocker() ?? 'Not available right now.', { kind: 'error' });
      return;
    }
    const i = view.chat.messages.indexOf(msg);
    if (i < 0 || i !== lastIndexOfRole(view.chat.messages, 'user')) return;
    const before = view.chat.messages.slice();
    view.truncate(i);
    const pendingId = `pending-${++pendingIds}`;
    view.append({ ...msg, id: pendingId, content: text, pending: true });
    const chatId = view.chat.id;
    const model = selectedModel;
    runTurn(view, {
      pendingId,
      call: (onEv) => api.edit({ chatId, messageId: msg.id, content: text, model }, onEv),
      undo: () => view.restore(before),
    });
  }

  function regenerate(view) {
    if (turns.has(view) || !view.chat.id) return;
    if (!models.reachable || !selectedModel) {
      toast(sendBlocker() ?? 'Not available right now.', { kind: 'error' });
      return;
    }
    const before = view.chat.messages.slice();
    const last = before.length - 1;
    if (before[last]?.role === 'assistant') view.truncate(last);
    const chatId = view.chat.id;
    const model = selectedModel;
    runTurn(view, {
      call: (onEv) => api.regenerate({ chatId, model }, onEv),
      undo: () => view.restore(before),
    });
  }

  function stop(view = current) {
    const ctl = view && turns.get(view);
    if (!ctl || ctl.stopping || !isLive(ctl.turn)) return;
    if (!ctl.turn.chatId) {
      ctl.stopRequested = true; // sent as soon as the core says which chat it is
    } else {
      api.stop(ctl.turn.chatId).catch((err) => toast(errorText(err), { kind: 'error' }));
    }
    ctl.stopping = true;
    schedule(ctl);
    if (view === current) renderComposer();
  }

  formEl.addEventListener('submit', (e) => {
    e.preventDefault();
    if (current && turns.has(current)) stop();
    else send();
  });
  inputEl.addEventListener('input', () => {
    autosize();
    renderComposer();
  });
  inputEl.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      if (!(current && turns.has(current))) send();
    }
  });
  document.addEventListener('keydown', (e) => {
    if (e.ctrlKey && e.shiftKey && !e.altKey && e.key.toLowerCase() === 'o') {
      e.preventDefault();
      navigate('chat', newChat);
      return;
    }
    if (e.key === 'Escape' && active && current && turns.has(current) && !document.querySelector('dialog[open]')) {
      stop();
    }
  });

  $('#chat-new').addEventListener('click', newChat);
  renameBtn.addEventListener('click', () => {
    if (current?.chat.id) renameChat(current.chat.id, current.chat.title);
  });

  // Code-block Copy buttons and links inside replies (delegated: replies are built once).
  function linkAction(link) {
    // 2c: links never navigate the app window. 2d: open them in the system browser through the
    // opener plugin. Until then, copy the address so it can be pasted into a browser.
    copyText(link.dataset.href).then(() => {
      toast('Link copied. Paste it into your browser. Opening links directly comes in a later phase.');
    });
  }
  scrollEl.addEventListener('click', (e) => {
    const link = e.target.closest('a.md-link');
    if (link) {
      e.preventDefault();
      linkAction(link);
      return;
    }
    const copy = e.target.closest('[data-copy="code"]');
    if (copy) copyText(copy.closest('.md-code')?.querySelector('pre')?.textContent ?? '', copy);
  });
  scrollEl.addEventListener('keydown', (e) => {
    const link = e.target.closest?.('a.md-link');
    if (link && e.key === 'Enter') {
      e.preventDefault();
      linkAction(link);
    }
  });

  // "Jump to latest" when scrolled up from the end of a long chat.
  let jumpFrame = 0;
  function updateJump() {
    const hide = !current || current.isEmpty || nearBottom();
    if (jumpEl.hidden !== hide) jumpEl.hidden = hide;
  }
  scrollEl.addEventListener('scroll', () => {
    if (jumpFrame) return;
    jumpFrame = requestAnimationFrame(() => {
      jumpFrame = 0;
      updateJump();
    });
  }, { passive: true });
  jumpEl.append(chatIcon('arrowDown'), document.createTextNode('Latest'));
  jumpEl.addEventListener('click', () => {
    scrollEl.scrollTo({ top: scrollEl.scrollHeight, behavior: 'smooth' });
  });

  function catchUp() {
    if (!visible()) return;
    const ctl = current && turns.get(current);
    if (ctl?.dirty) drawTurn(ctl);
    updateJump();
    // Ollama may have been started meanwhile (LOCAL re-checks when the tab comes back).
    if (models.reachable === false || (models.reachable && !models.models.length)) loadModels();
  }
  document.addEventListener('visibilitychange', catchUp);

  show(newDraft(), { focus: false });
  renderList();
  refreshList();
  loadModels();
  page.dataset.ready = 'true';

  return {
    setActive(on) {
      active = on;
      if (on) {
        catchUp();
        if (!document.querySelector('dialog[open]')) inputEl.focus();
      }
    },
    actions: [
      {
        id: 'chat:new', label: 'Chat: new chat', hint: 'Start a new conversation (Ctrl+Shift+O)',
        route: 'chat', run: newChat,
      },
      {
        id: 'chat:search', label: 'Chat: search chats', hint: 'Find a chat by its title or what was said',
        route: 'chat', run: () => { searchEl.focus(); searchEl.select(); },
      },
    ],
  };
}
