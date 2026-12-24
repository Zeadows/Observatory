// Chat page: LOCAL's chat (public/js/chat.js, sidebar.js and context.js) as an Observatory page.
// Chat list with search, rename and delete; a conversation per chat, built once and patched;
// streaming replies with reasoning, stop, edit your messages, try again and copy; a model
// picker with the model's thinking switch; the context meter and its "start a new chat"
// banner; attachments (chat/attachments.js: attach button, paste, drag and drop, chips and
// their preview). Chats go through chat/api.js, settings through settings/store.js (the contract in
// docs/architecture/2026-12-09-phase2c-chat-contract.md).
//
// This file is the coordinator. It owns the page's shared state and the open conversation, and
// starts the parts, which talk to each other through one `ctx` object (each part adds its
// functions to it):
//   chat/list.js          the chat list (in the sidebar since S12a), search, pin, rename, delete
//   chat/models.js        the model picker, the Ollama banner, the thinking switch
//   chat/meter.js         the context meter, its banner and details dialog
//   chat/emptystate.js    the start screen of a new chat, with starter suggestions
//   chat/turns.js         running a reply, its stream, stop, replies started before a reload
//   chat/compact.js       S5: summarise older messages, a new chat with a summary, undo
//   chat/branchpanel.js   S15: the branch tree, replay, and files from another branch
//   chat/composer.js      the message box, Send/Stop and attaching files
//   chat/knowledgechip.js S16: which knowledge collections the chat may search
//   chat/replyactions.js  copy, preview and links inside replies
//   chat/commands.js      the Ctrl+K palette commands
//
// Live-view rule (as on the Monitor): stream events only update the turn's state; the reply is
// drawn at most once per animation frame, and not at all while the page or the window is
// hidden or another chat is shown. It catches up when it becomes visible.

import { chatApi } from '../chat/api.js';
import { errorText, selectedModelBlocker, isRemoteId } from '../chat/chatfmt.js';
import { ChatView, chatIcon, viewFrom } from '../chat/view.js';
import { AttachmentTray, sentChip, previewAttachment } from '../chat/attachments.js';
import { toast } from '../chat/dialog.js';
import { undoResultText } from '../chat/difffmt.js';
import { navigate, sidebarControl } from '../shell.js';
import { startSideChat } from '../chat/side.js';
import { startBranchPanel } from '../chat/branchpanel.js';
import { startDevBar } from '../chat/devbar.js';
import { startFind } from '../chat/find.js';
import { startFitCheck } from '../chat/fitpicker.js';
import { startChatList } from '../chat/list.js';
import { startModelPicker } from '../chat/models.js';
import { startMeter } from '../chat/meter.js';
import { startEmptyState } from '../chat/emptystate.js';
import { startTurns } from '../chat/turns.js';
import { startCompaction } from '../chat/compact.js';
import { startComposer } from '../chat/composer.js';
import { draftFrom, memoryOn } from '../chat/memoryfmt.js';
import { noteForm } from '../settings/noteform.js';
import { startKnowledgeChip } from '../chat/knowledgechip.js';
import { startHistoryNote } from '../chat/historynote.js';
import { startReplyActions } from '../chat/replyactions.js';
import { startAskBar } from '../chat/askbar.js';
import { chatCommands } from '../chat/commands.js';
import { $ } from '../dom.js';
import { interfaceOf } from '../settings/interfacefmt.js';
import { refreshRichText } from '../chat/richtext.js';

const MAX_CACHED_VIEWS = 12;
// The conversation's own width (not the window's: the sidebar and the side chat take room):
// below COMPACT_BELOW the message box's chips drop their labels and the model picker shows names
// only; below NARROW_BELOW the context meter hides its numbers too; below TIGHT_BELOW the model
// picker narrows further (S12a: the controls moved from the header into the message box).
const COMPACT_BELOW = 780;
const NARROW_BELOW = 620;
const TIGHT_BELOW = 520;

/**
 * The open chats' views by chat id. A view that leaves the cache (dropped, replaced or
 * cleared) is disposed, so its windowing observer lets go of its rows (S6a review).
 */
class ViewCache extends Map {
  set(id, view) {
    const old = this.get(id);
    if (old && old !== view) old.dispose?.();
    return super.set(id, view);
  }

  delete(id) {
    this.get(id)?.dispose?.();
    return super.delete(id);
  }

  clear() {
    for (const view of this.values()) view.dispose?.();
    super.clear();
  }
}

/**
 * Starts the Chat page against the Tauri bridge and the shared settings (settings/store.js).
 * Returns { setActive(bool), actions, recentChats } for the shell. Never throws for "Ollama is
 * off": that is a state the page shows.
 */
export function startChat(tauri, settings) {
  const api = chatApi(tauri);
  const dom = {
    page: $('.page[data-page="chat"]'), // not .content, which carries data-page too
    listEl: $('#chat-list'),
    searchEl: $('#chat-search'),
    titleEl: $('#chat-title'),
    renameBtn: $('#chat-rename'),
    modelEl: $('#chat-model'),
    destinationNoteEl: $('#chat-destination-note'),
    historyNoteEl: $('#chat-history-note'),
    bannerEl: $('#chat-banner'),
    scrollEl: $('#chat-scroll'),
    jumpEl: $('#chat-jump'),
    formEl: $('#chat-composer'),
    inputEl: $('#chat-input'),
    sendEl: $('#chat-send'),
    meterEl: $('#chat-meter'),
    compactButton: $('#chat-compact'),
    meterFill: $('#chat-meter-fill'),
    meterTextEl: $('#chat-meter-text'),
    thinkEl: $('#chat-think'),
    thinkText: $('#chat-think-text'),
    ctxBannerEl: $('#chat-context-banner'),
    mainEl: $('.chat-main'),
    attachBtn: $('#chat-attach'),
    fileInput: $('#chat-file'),
    dropEl: $('#chat-drop'),
    startersEl: $('#chat-starters'),
  };
  const { page, titleEl, renameBtn, scrollEl, jumpEl, inputEl, mainEl } = dom;

  const state = {
    active: false,
    current: null, // the ChatView on screen (chat.id null = a new chat not sent yet)
    models: { reachable: null, version: null, models: [], error: null },
    selectedModel: null,
  };
  const views = new ViewCache(); // chat id → ChatView (built once)
  const turns = new Map(); // ChatView → running turn controller
  const waiting = new Map(); // ChatView → { timer, stopping } for replies this page did not start
  const details = new Map(); // model → its details (thinking, context) or null when unknown
  let openToken = 0;

  // The parts call each other through ctx (filled in below, before anything can call them).
  const ctx = { api, settings, dom, state, views, turns, waiting, details, side: null, find: null, sidebar: sidebarControl };

  /** Whether the model picked now can see images (null until its details are known). */
  const modelVision = () => {
    const d = state.selectedModel ? details.get(state.selectedModel) : null;
    return d ? Boolean(d.vision) : null;
  };
  const openAttachment = (meta) => previewAttachment(api, meta, { vision: modelVision() });
  ctx.tray = new AttachmentTray({
    api,
    el: $('#chat-tray'),
    onChange: () => ctx.renderComposer(),
    vision: modelVision,
    model: () => state.selectedModel,
    onOpen: openAttachment,
  });

  // 2d-4: the Chat / Developer switch and the folders bar above the message box.
  ctx.devBar = startDevBar({
    settings,
    formEl: dom.formEl,
    headTools: $('.composer-tools'), // S12a: the permission chip sits in the message box
    tray: ctx.tray,
    details: () => (state.selectedModel ? details.get(state.selectedModel) ?? null : null),
    busy: () => turns.size > 0,
    remote: () => isRemoteId(state.selectedModel),
    onChange: () => ctx.syncEmpty?.(),
  });

  // The fit labels in the model picker (chat/fitpicker.js): reads only, never loads a model.
  ctx.fit = startFitCheck({
    invoke: (cmd, args) => tauri.core.invoke(cmd, args),
    api: settings.api,
    details,
    onChange: () => ctx.renderModels(),
  });

  const visible = () => state.active && !document.hidden;
  const shown = (view) => visible() && view === state.current;
  const nearBottom = () => scrollEl.scrollHeight - scrollEl.scrollTop - scrollEl.clientHeight < 120;
  const scrollToBottom = () => { scrollEl.scrollTop = scrollEl.scrollHeight; };
  const detail = () => settings.current?.transcriptDetail ?? 'normal';
  const showReasoning = () => ['thinking', 'verbose'].includes(detail());

  // ---- the open conversation -----------------------------------------------------------

  /** Puts the current chat (or the empty state) in the scroller, without rebuilding it. */
  function renderStage() {
    const empty = !state.current || state.current.isEmpty;
    const want = empty ? ctx.emptyState() : state.current.el;
    if (scrollEl.firstElementChild !== want) {
      scrollEl.replaceChildren(want);
      // S11: a chat shown again catches up with a "Render maths" or "Colour code" change.
      if (!empty) refreshRichText(want);
    }
    scrollEl.classList.toggle('is-empty', empty);
    // S12a: a new chat is a centred start screen: the message box in the middle, starter
    // suggestions under it. The first message brings the normal layout back.
    mainEl.classList.toggle('is-start', empty);
    if (dom.startersEl.hidden !== !empty) dom.startersEl.hidden = !empty;
  }

  function renderHead() {
    const title = state.current?.chat.title || 'New chat';
    if (titleEl.textContent !== title) titleEl.textContent = title;
    titleEl.title = title;
    renameBtn.hidden = !state.current?.chat.id;
    ctx.devBar?.setChat(state.current?.chat.id ?? null); // the permission indicator follows the chat
    ctx.side?.sync();
    ctx.knowledge?.sync(); // S16: so does the Knowledge chip
    ctx.branches?.sync();
  }

  const handlers = {
    copy: (text, button) => ctx.copyText(text, button),
    modelBlocker: () => selectedModelBlocker(state.models, state.selectedModel),
    edit: (view, msg, text) => ctx.editMessage(view, msg, text),
    regenerate: (view, msg) => ctx.regenerate(view, msg),
    replay: (view, msg) => ctx.branches.openReplay(view, msg),
    transcriptDetail: detail,
    approvePlan: (view, msg, mode) => ctx.approvePlan(view, msg, mode),
    retry: (view) => ctx.regenerate(view),
    fileChip: (meta) => sentChip(api, meta, openAttachment),
    requestBody: (chatId, messageId) => api.requestBody(chatId, messageId),
    knowledgeUsed: (chatId, messageId) => api.knowledgeUsed(chatId, messageId),
    remember: (view, msg, text) => rememberThis(view, msg, text), // H7
    // S5: the overflow error's actions and the summary line above summarised messages.
    overflow: (view, id) => ctx.overflowAction(view, id),
    summaryView: (view, a) => ctx.summaryView(view, a),
    summaryUndo: (view, a) => ctx.summaryUndo(view, a),
    // S6a: versions of a message, and windowed rendering of long chats.
    switchVersion: (view, shownId, otherId, dir) => ctx.switchVersion(view, shownId, otherId, dir),
    scroller: () => scrollEl,
    asksChanged: (view) => { if (view === state.current) ctx.askBar?.sync(); },
    windowChanged: (view) => { if (view === state.current) ctx.find?.refresh({ quiet: true }); },
  };

  /** H7: "Remember this": a draft from the reply, saved only from the form. */
  async function rememberThis(view, msg, text) {
    const chatId = view.chat.id;
    if (!chatId) return;
    try {
      const scopes = await api.memoryTargets(chatId);
      if (!scopes.length) {
        toast('This chat has no memory to save to. Project notes need a Coding chat with a workspace folder; notes about you have their own switch in Library › Memory.', { kind: 'error', timeout: 8000 });
        return;
      }
      const saved = await noteForm({
        title: 'Remember this', scopes, note: draftFrom(text),
        sub: 'A note for future chats. Shorten it to what a new chat needs to know.',
        save: (note) => api.memorySave({ ...note, chatId, messageId: msg.id }),
      });
      if (saved) toast(saved.flagged ? 'Saved. It reads like instructions to a model, so it is marked in Library › Memory.' : 'Saved to memory. You can edit it in Library › Memory.');
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
  }

  const makeView = (chat, versions = null) => new ChatView(chat, handlers, { versions });
  const newDraft = () => makeView({ id: null, title: 'New chat', messages: [] });

  /** S6a: how far the message `id` is from the top of the conversation's view (px), or null. */
  function rowOffset(view, id) {
    const el = id ? view.el.querySelector(`.msg[data-id="${CSS.escape(id)}"]`) : null;
    return el ? el.getBoundingClientRect().top - scrollEl.getBoundingClientRect().top : null;
  }

  /** S6a: scrolls so the message `id` is `offset` px from the top of the view (as before a switch). */
  function keepRowAt(view, id, offset) {
    const el = id ? view.ensure(id) : null;
    if (!el) return;
    if (offset === null) {
      el.scrollIntoView({ block: 'nearest' });
      return;
    }
    scrollEl.scrollTop += el.getBoundingClientRect().top - scrollEl.getBoundingClientRect().top - offset;
  }

  /** S15: goes to a message of the conversation shown (drawn in full first). */
  function scrollToMessage(view, id) {
    const at = view.chat.messages.findIndex((m) => m.id === id);
    if (at === 0) scrollEl.scrollTop = 0;
    else if (at > 0) keepRowAt(view, id, 12);
    updateJump();
  }

  function show(view, { focus = true } = {}) {
    const { current } = state;
    if (current && current !== view) current.scrollTop = scrollEl.scrollTop;
    current?.cancelEdit();
    state.current = view;
    const atEnd = view.scrollTop === null || turns.has(view) || waiting.has(view);
    // S6a: a long chat opening at its end draws its last screenfuls in full first.
    if (atEnd) view.prepareTail((scrollEl.clientHeight || 900) * 2);
    renderStage();
    renderHead();
    ctx.renderModels();
    ctx.markList();
    const ctl = turns.get(view);
    if (ctl) ctx.drawTurn(ctl);
    ctx.askBar?.sync();
    if (atEnd) scrollToBottom();
    else scrollEl.scrollTop = view.scrollTop;
    updateJump();
    ctx.renderMeter();
    ctx.find?.refresh();
    if (focus && state.active && !ctx.find?.isOpen) inputEl.focus();
  }

  function newChat() {
    const { current } = state;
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
      if (view !== state.current && !turns.has(view) && !waiting.has(view) && !ctx.approvingPlan(view)) views.delete(id);
    }
  }

  /** S12a: a chat picked in the sidebar, from any page: Chat opens first. */
  function openFromList(id) {
    if (state.active) openChat(id);
    else navigate('chat', () => openChat(id));
  }

  async function openChat(id) {
    if (state.current?.chat.id === id) {
      inputEl.focus();
      return;
    }
    const token = ++openToken;
    let view = views.get(id);
    if (!view || view.stale) {
      try {
        const reply = (await api.get(id)) ?? {};
        const { chat, busy, asking } = reply;
        if (token !== openToken) return;
        if (!chat) {
          toast('That chat no longer exists.', { kind: 'error' });
          ctx.refreshList();
          return;
        }
        view = viewFrom(makeView, reply, view);
        views.set(id, view);
        trimCache();
        if (busy) {
          ctx.watchBusy(view);
          view.setAsking(asking ?? null); // a lookup waiting for Allow / Deny since before a reload
        }
      } catch (err) {
        if (token === openToken) toast(`Could not open the chat. ${errorText(err)}`, { kind: 'error' });
        return;
      }
    }
    show(view);
  }

  /** S18a: the quick ask box asked in this chat, or its answer is saved. */
  async function chatChanged(id) {
    ctx.refreshList();
    const view = views.get(id);
    // A chat this page writes or watches already follows its reply.
    if (!view || turns.has(view) || waiting.has(view)) return;
    if (view !== state.current) {
      view.stale = true; // read again when it is opened
      return;
    }
    if (view.editing) return; // never under text being typed; reopening the chat shows it
    let reply = null;
    try { reply = await api.get(id); } catch { return; }
    if (!reply?.chat || state.current !== view || view.editing || turns.has(view) || waiting.has(view)) return;
    const fresh = viewFrom(makeView, reply, view);
    views.set(id, fresh);
    show(fresh, { focus: false });
    if (reply.busy) ctx.watchBusy(fresh);
  }

  /** "Jump to latest" when scrolled up from the end of a long chat. */
  function updateJump() {
    const hide = !state.current || state.current.isEmpty || nearBottom();
    if (jumpEl.hidden !== hide) jumpEl.hidden = hide;
  }

  // S12a: the chat search is in the sidebar, so it works from any page; it unfolds first.
  const searchAll = () => {
    sidebarControl()?.reveal();
    dom.searchEl.focus();
    dom.searchEl.select();
  };

  Object.assign(ctx, {
    visible, shown, nearBottom, scrollToBottom, showReasoning, renderStage, renderHead, makeView, rowOffset, keepRowAt, scrollToMessage,
    show, newChat, openChat, openFromList, updateJump, searchAll,
  });

  // ---- the parts (started in this order, so their listeners run in the same order) ---------

  Object.assign(ctx, startChatList(ctx));
  Object.assign(ctx, startModelPicker(ctx));
  Object.assign(ctx, startMeter(ctx));
  Object.assign(ctx, startEmptyState(ctx));
  Object.assign(ctx, startTurns(ctx));
  Object.assign(ctx, startCompaction(ctx));

  // A step waiting for approval is also shown just above the message box (chat/askbar.js).
  ctx.askBar = startAskBar({
    after: dom.destinationNoteEl,
    scroller: scrollEl,
    input: inputEl,
    view: () => state.current,
  });

  // The permission engine's ask card (chat/askcard.js) answers for the chat on screen: Deny,
  // Allow once, Allow for this chat, or Always for this folder (confirmed natively by Rust).
  scrollEl.addEventListener('observatory:lookup-answer', async (e) => {
    const { lookupId, allow, scope, stale, done, failed } = e.detail ?? {};
    const chatId = state.current?.chat.id;
    if (!chatId || !lookupId) return;
    try {
      const waited = await api.lookupAnswer(chatId, lookupId, allow, scope ?? 'once');
      if (!waited) stale?.();
      else done?.();
      if (waited && allow && scope !== 'once') ctx.devBar.refresh(); // approvals, saved rules
    } catch (err) {
      failed?.(errorText(err));
    }
  });

  // H2: Undo from a change's dialog or a reply's Changes row (chat/toolchips.js). Rust puts
  // back only what the model changed, and refuses (saying why) wherever a file changed since.
  document.addEventListener('observatory:undo', async (e) => {
    const { messageId, step, done, failed } = e.detail ?? {};
    const view = state.current;
    const chatId = view?.chat.id;
    if (!chatId || !messageId) return;
    if (ctx.replyRunning()) {
      failed?.('Wait for the reply to finish, then undo.');
      return;
    }
    try {
      const report = await api.undo(chatId, messageId, Number.isInteger(step) ? step : null);
      if (report?.message && view === state.current) view.replace(messageId, report.message);
      const { text, kind } = undoResultText(report);
      done?.(text, kind === 'ok');
      toast(text, kind === 'ok' ? {} : { kind: 'error', timeout: 10000 });
      ctx.branches.sync(); // S15: what other branches left on disk, and what they can undo now
    } catch (err) {
      failed?.(errorText(err));
      toast(errorText(err), { kind: 'error' });
    }
  });

  // The saved history choice for another computer, with "Ask next time" (chat/historynote.js).
  ctx.historyNote = startHistoryNote({
    api,
    el: dom.historyNoteEl,
    textEl: dom.historyNoteEl.querySelector('.history-note-text'),
    button: dom.historyNoteEl.querySelector('button'),
    chat: () => state.current?.chat.id ?? null,
    model: () => state.selectedModel,
    version: () => {
      const view = state.current;
      const messages = view?.chat.messages ?? [];
      return `${messages.length}|${messages.at(-1)?.id ?? ''}|${Boolean(view && (turns.has(view) || waiting.has(view)))}`;
    },
    afterForget: () => inputEl.focus(),
  });

  ctx.knowledge = startKnowledgeChip(ctx); // S16, after the permission chip
  Object.assign(ctx, startComposer(ctx));
  document.addEventListener('keydown', (e) => {
    if (e.ctrlKey && e.shiftKey && !e.altKey && e.key.toLowerCase() === 'o') {
      e.preventDefault();
      navigate('chat', newChat);
      return;
    }
    if (e.key === 'Escape' && state.active && ctx.replyRunning() && !document.querySelector('dialog[open]') && !ctx.linkMenuOpen()) {
      ctx.stop();
    }
  });

  // S12a: New chat is in the sidebar, so it opens Chat from any page.
  $('#chat-new').addEventListener('click', () => (state.active ? newChat() : navigate('chat', newChat)));
  renameBtn.addEventListener('click', () => {
    if (state.current?.chat.id) ctx.renameChat(state.current.chat.id, state.current.chat.title);
  });

  Object.assign(ctx, startReplyActions(ctx));

  // ---- side chat (2d-5: chat/side.js) -------------------------------------------------------
  ctx.side = startSideChat({
    api,
    mainChatId: () => state.current?.chat.id ?? null,
    isVisible: () => state.active,
    onCopy: ctx.copyText,
    onLink: ctx.linkAction,
    onPreview: ctx.preview,
    onOpen: () => ctx.branches?.close({ restore: false }),
  });
  ctx.branches = startBranchPanel(ctx); // S15: takes Side chat's place while it is open
  document.addEventListener('keydown', (e) => {
    if (e.ctrlKey && e.shiftKey && !e.altKey && e.key.toLowerCase() === 's' && state.active && !document.querySelector('dialog[open]')) {
      e.preventDefault();
      ctx.side.toggle();
    }
  });

  // ---- find in this chat (Ctrl+F) and search all chats (Ctrl+Shift+F): chat/find.js ------
  ctx.find = startFind({
    host: mainEl,
    root: () => (state.current && !state.current.isEmpty ? state.current : null),
    scroller: scrollEl,
  });
  document.addEventListener('keydown', (e) => {
    if (!e.ctrlKey || e.altKey || e.key.toLowerCase() !== 'f' || document.querySelector('dialog[open]')) return;
    if (e.shiftKey) {
      e.preventDefault();
      searchAll();
    } else if (state.active) {
      e.preventDefault();
      ctx.find.open();
    }
  });

  // "Jump to latest" when scrolled up from the end of a long chat.
  let jumpFrame = 0;
  scrollEl.addEventListener('scroll', () => {
    if (jumpFrame) return;
    jumpFrame = requestAnimationFrame(() => {
      jumpFrame = 0;
      updateJump();
    });
  }, { passive: true });
  jumpEl.append(chatIcon('arrowDown'), document.createTextNode('Latest'));
  jumpEl.addEventListener('click', () => {
    // Reduced motion (S6b): jump at once instead of gliding.
    const still = window.matchMedia?.('(prefers-reduced-motion: reduce)').matches;
    scrollEl.scrollTo({ top: scrollEl.scrollHeight, behavior: still ? 'auto' : 'smooth' });
  });

  // ---- a narrow conversation: fewer labels in the header and under the message box ----------
  new ResizeObserver(() => {
    const width = mainEl.clientWidth;
    if (!width) return; // hidden page
    const compact = width < COMPACT_BELOW;
    mainEl.classList.toggle('is-narrow', width < NARROW_BELOW);
    mainEl.classList.toggle('is-tight', width < TIGHT_BELOW);
    mainEl.classList.toggle('is-compact', compact);
    ctx.setCompact(compact); // names only in the model picker
  }).observe(mainEl);

  // Settings changed (here or on the Settings page): reasoning, thinking, default model.
  let sideRouting = null;
  function applySettings() {
    page.classList.toggle('hide-reasoning', !showReasoning());
    page.dataset.transcript = detail();
    for (const group of page.querySelectorAll('.agent-steps, .agent-raw-step, .command-steps, .command-step')) {
      group.open = detail() === 'verbose';
    }
    ctx.renderModels();
    const saved = settings.current;
    const routing = JSON.stringify([saved?.model, saved?.remoteOllama?.address, saved?.remoteOllama?.only, saved?.compatibleServer?.address]);
    if (routing !== sideRouting) {
      sideRouting = routing;
      ctx.side.refreshDestination({ force: true });
    }
    ctx.syncEmpty();
    ctx.devBar.render();
    ctx.refreshEstimate(); // S5: a new context size or reply length changes the estimate
    for (const ctl of turns.values()) ctx.schedule(ctl);
  }
  settings.onChange(applySettings);
  // S8a: "Side chat when Chat opens" (Settings › Interface), applied once when the settings
  // first arrive. S12a: closed by default; a window session that already opened or closed it
  // (a reload) keeps that instead.
  let sideApplied = false;
  settings.onChange((s) => {
    document.documentElement.toggleAttribute('data-memory-on', memoryOn(s)); // H7: "Remember this"
    if (sideApplied || !s) return;
    sideApplied = true;
    if (ctx.side.sessionChose()) return;
    const want = interfaceOf(s).sideChat === 'open';
    if (ctx.side.isOpen() !== want) ctx.side.setOpen(want);
  });

  function catchUp() {
    if (!visible()) return;
    const ctl = state.current && turns.get(state.current);
    if (ctl?.dirty) ctx.drawTurn(ctl);
    ctx.side?.catchUp();
    updateJump();
    ctx.refreshEstimate(); // S5: settings (context size) may have changed meanwhile
    // Ollama may have been started meanwhile (LOCAL re-checks when the tab comes back).
    const { models } = state;
    if (models.reachable === false || (models.reachable && !models.models.length)) ctx.loadModels();
  }
  document.addEventListener('visibilitychange', catchUp);
  window.addEventListener('observatory:open-chat', (e) => navigate('chat', () => ctx.openChat(e.detail.id))); // H7: from Library › Memory
  window.addEventListener('observatory:chats-changed', () => ctx.refreshList()); // after an import
  // S8a: a model was downloaded, or Local AI was switched on or off: ask Ollama again.
  window.addEventListener('observatory:models-changed', () => ctx.loadModels());
  // Settings › Data › Delete all chats: forget every open chat and start afresh.
  window.addEventListener('observatory:chats-deleted', () => {
    for (const view of [...waiting.keys()]) ctx.stopWatching(view);
    views.clear();
    show(newDraft(), { focus: false });
    ctx.refreshList();
  });

  show(newDraft(), { focus: false });
  page.classList.toggle('hide-reasoning', !showReasoning());
  page.dataset.transcript = detail();
  ctx.renderList();
  ctx.refreshList();
  ctx.loadModels();
  page.dataset.ready = 'true';

  return {
    setActive(on) {
      state.active = on;
      if (on) {
        catchUp();
        if (!document.querySelector('dialog[open]')) inputEl.focus();
      }
    },
    actions: chatCommands(ctx),
    openChat: openFromList,
    chatChanged,
    /** The newest chats, for the palette ("open a chat by its title"). */
    recentChats: () => ctx.recentChats().map((c) => ({
      id: c.id, title: c.title || 'New chat', updatedAt: c.updated_at ?? c.updatedAt ?? null,
      open: () => openChat(c.id),
    })),
  };
}
