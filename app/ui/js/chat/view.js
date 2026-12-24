// One chat's messages as DOM, ported from LOCAL's chat.js message elements. A ChatView is built
// once per chat and then patched: messages are appended, replaced or cut from the end, and the
// buttons that depend on position (Retry on the last reply) are toggled, never rebuilt.
// The reply being written is a LiveReply that follows the stream.
//
// S6a: any of your messages can be edited, and a message with other versions (an edit or "Try
// again" kept the old one; since S15 on any reply) shows "‹ 2 / 3 ›" to switch between them. Long chats are
// windowed (msgwindow.js): only the messages near the view are drawn in full.

import { svgIcon } from '../icons.js';
import { renderMarkdown, LiveMarkdown } from './render.js';
import { statsLine } from './chatfmt.js';
import { liveStatusText } from './stream.js';
import { replyTimeline } from './timelinefmt.js';
import { answerWithSeparateCheckLine, finalStatus } from './verifyfmt.js';
import { chipsRow, LiveChips, lookupChip, changesBar } from './toolchips.js';
import { commandSteps } from './commandsteps.js';
import { openSentView } from './sentview.js';
import { knowledgeUsed } from './knowledgeused.js';
import { memoryUsed } from './memoryused.js';
import { agentStopText } from './sentfmt.js';
import { isSendKey } from '../settings/interfacefmt.js';
import { sendKeyNow } from '../settings/interface.js';
import { setHidden, setText } from '../dom.js';
import { OVERFLOW_ACTIONS, overflowLine } from './estimatefmt.js';
import { activeSummaries, activeKey, dividerText } from './compactfmt.js';
import { WINDOW_MIN, MARGIN_PX, estimateHeight, tailStart, makeStub, workflowOrigin } from './msgwindow.js';
import { versionOf, versionLabel, versionName, versionNeighbour, versionKey, endVersions } from './versionfmt.js';
import { canReplay } from './replayfmt.js';
import { plainError } from '../errorfmt.js';
import { syncErrorDetails } from '../errorview.js';

/** Outline icons for the chat page (24 × 24 paths, LOCAL's set). */
export const CHAT_ICONS = {
  newChat: ['M12 20h9', 'M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z'],
  search: ['M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14Z', 'M20 20l-4-4'],
  trash: ['M4 7h16', 'M10 11v6', 'M14 11v6', 'M6 7l1 13h10l1-13', 'M9 7V4h6v3'],
  pencil: ['M16.5 3.5a2.1 2.1 0 0 1 3 3L8 18l-4 1 1-4Z'],
  copy: ['M9 9h11v11H9Z', 'M5 15H4V4h11v1'],
  check: ['M5 12l5 5L20 7'],
  refresh: ['M20 11a8 8 0 1 0-2.3 5.7', 'M20 4v7h-7'],
  stop: ['M7 7h10v10H7Z'],
  compact: ['M4 4h16', 'M4 20h16', 'M12 6v4m-2-2 2 2 2-2', 'M12 18v-4m-2 2 2-2 2 2'],
  send: ['M12 19V5', 'M6 11l6-6 6 6'],
  alert: ['M12 8v5', 'M12 16.5v.5', 'M10.3 3.9 2.6 17a2 2 0 0 0 1.7 3h15.4a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0Z'],
  spark: ['M12 3v4', 'M12 17v4', 'M3 12h4', 'M17 12h4', 'M6 6l2.5 2.5', 'M15.5 15.5 18 18', 'M18 6l-2.5 2.5', 'M8.5 15.5 6 18'],
  chat: ['M4 5h16v11H9l-5 4z'],
  arrowDown: ['M12 5v14', 'M6 13l6 6 6-6'],
  chevron: ['M9 6l6 6-6 6'],
  chevronLeft: ['M15 6l-6 6 6 6'],
  close: ['M6 6l12 12', 'M18 6 6 18'],
  gauge: ['M4 17a8 8 0 1 1 16 0', 'M12 17l4-5', 'M12 17h.01'],
  external: ['M14 4h6v6', 'M20 4l-9 9', 'M18 14v5H5V6h5'],
  clip: ['M20 11.5 12.4 19a4.6 4.6 0 0 1-6.5-6.5l8-8a3.1 3.1 0 0 1 4.4 4.4l-8 8a1.5 1.5 0 0 1-2.2-2.2l7.3-7.3'],
  file: ['M14 3H6v18h12V7Z', 'M14 3v4h4', 'M9 13h6', 'M9 17h4'],
  image: ['M4 5h16v14H4Z', 'M4 16l5-5 4 4 2.5-2.5L20 17', 'M15.5 9h.01'],
  upload: ['M12 15V4', 'M7 9l5-5 5 5', 'M5 15v4h14v-4'],
  bookmark: ['M7 4h10v16l-5-4-5 4Z'],
  branch: ['M7 5v14', 'M7 9h6a4 4 0 0 1 4 4v1', 'M14 11.5l3 3 3-3'],
  replay: ['M4 12a8 8 0 1 0 2.6-5.9', 'M4 4v5h5', 'M10.5 9.2v5.6l4.5-2.8Z'],
  panel: ['M4 5h16v14H4Z', 'M14 5v14', 'M16.5 9h1.5', 'M16.5 12h1.5'],
  eye: ['M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7S2 12 2 12Z', 'M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6Z'],
  up: ['M12 19V5', 'M6 11l6-6 6 6'],
  pin: ['M9 4h6', 'M10 4v5l-3 4h10l-3-4V4', 'M12 13v7'],
  download: ['M12 4v11', 'M7 10l5 5 5-5', 'M5 20h14'],
};

/** An icon from CHAT_ICONS; `size` is a CSS class suffix (sm = 15 px, md = 18 px). */
export function chatIcon(name, size = 'sm') {
  const svg = svgIcon(CHAT_ICONS[name] ?? []);
  svg.classList.add(`icon-${size}`);
  return svg;
}

/** A small icon button with an accessible name. */
export function iconButton(name, label, onClick, className = '') {
  const b = document.createElement('button');
  b.type = 'button';
  b.className = `icon-btn small ${className}`.trim();
  b.title = label;
  b.setAttribute('aria-label', label);
  b.append(chatIcon(name));
  b.addEventListener('click', (e) => onClick(e.currentTarget));
  return b;
}

/** The text selected inside `el`, or ''. */
function selectedIn(el) {
  const s = window.getSelection?.();
  return s && !s.isCollapsed && el.contains(s.anchorNode) && el.contains(s.focusNode) ? s.toString().trim() : '';
}

function div(className, text) {
  const d = document.createElement('div');
  d.className = className;
  if (text !== undefined) d.textContent = text;
  return d;
}

function reasoningBlock(live) {
  const details = document.createElement('details');
  details.className = 'reasoning';
  if (live) details.open = true;
  const summary = document.createElement('summary');
  summary.append(chatIcon('chevron'));
  const label = document.createElement('span');
  label.textContent = live ? 'Thinking…' : 'Reasoning';
  summary.append(label);
  const body = div('reasoning-body');
  details.append(summary, body);
  return { details, body, label };
}

function typingDots() {
  const dots = document.createElement('span');
  dots.className = 'typing';
  dots.setAttribute('aria-hidden', 'true');
  for (let i = 0; i < 3; i++) dots.append(document.createElement('i'));
  return dots;
}

/**
 * The reply being written. `render(turn)` writes only what changed since the last call, and
 * is called at most once per animation frame by the page.
 */
export class LiveReply {
  /**
   * `onCancel()`: the Cancel button shown while the core waits to retry (S5, D16).
   * `onAsks()`: the steps waiting for approval changed (the approval bar follows them).
   */
  constructor({ onCancel = null, onAsks = null } = {}) {
    this.el = document.createElement('article');
    this.el.className = 'msg msg-assistant is-live';
    this.reasoning = reasoningBlock(true);
    this.reasoning.details.hidden = true;
    this.thinkingMd = new LiveMarkdown();
    this.reasoning.body.append(this.thinkingMd.el);
    // The text and the steps it led to, in the order they happened.
    this.flow = div('reply-flow');
    this.blocks = [];
    this.asks = [];
    this.onAsks = onAsks;
    this.status = div('msg-status');
    this.dots = typingDots();
    this.note = document.createElement('span');
    this.note.className = 'msg-meta live-note';
    this.cancel = document.createElement('button');
    this.cancel.type = 'button';
    this.cancel.className = 'btn btn-small live-cancel';
    this.cancel.textContent = 'Cancel';
    this.cancel.hidden = true;
    this.cancel.addEventListener('click', () => onCancel?.());
    this.status.append(this.dots, this.note, this.cancel);
    this.compaction = div('set-help msg-context-note');
    this.compaction.setAttribute('role', 'status');
    this.compaction.hidden = true;
    this.el.append(this.compaction, this.reasoning.details, this.flow, this.status);
    this.collapsed = false;
    this.#renderFlow({ content: '' });
  }

  /** Draws the blocks of text and steps; only the newest ones ever change. */
  #renderFlow(turn) {
    const blocks = replyTimeline(turn.content, turn.skills ?? [], turn.lookups ?? []);
    blocks.forEach((block, i) => {
      if (this.blocks[i] && this.blocks[i].type !== block.type) {
        for (const old of this.blocks.splice(i)) old.el.remove();
      }
      let slot = this.blocks[i];
      if (!slot) {
        if (block.type === 'text') {
          const md = new LiveMarkdown();
          slot = { type: 'text', el: div('msg-body'), md };
          slot.el.append(md.el);
        } else {
          const chips = new LiveChips(); // skills loaded and lookups made while it writes (2d-3/4)
          slot = { type: 'steps', el: chips.el, chips };
        }
        this.blocks.push(slot);
        this.flow.append(slot.el);
      }
      if (slot.type === 'text') slot.md.update(block.text);
      else slot.chips.update(block);
    });
    for (const old of this.blocks.splice(blocks.length)) old.el.remove();
  }

  setId(id) {
    if (id) this.el.dataset.id = id;
  }

  render(turn, { stopping = false, showReasoning = true } = {}) {
    if (turn.thinking) {
      setHidden(this.reasoning.details, false);
      const body = this.reasoning.body;
      const stick = body.scrollHeight - body.scrollTop - body.clientHeight < 24;
      this.thinkingMd.update(turn.thinking);
      if (stick) body.scrollTop = body.scrollHeight;
    }
    // Once the answer starts, the reasoning folds away, as in LOCAL.
    if (turn.content && !this.collapsed) {
      this.collapsed = true;
      this.reasoning.details.open = false;
      this.reasoning.label.textContent = 'Reasoning';
    }
    if (turn.lookups?.length) this.el.dataset.readFiles = '1'; // links then ask first (03 F15)
    this.#renderFlow(turn);
    const asks = (turn.lookups ?? []).filter((l) => l.status === 'asking');
    const changed = asks.map((l) => l.id).join() !== this.asks.map((l) => l.id).join();
    this.asks = asks;
    if (changed) this.onAsks?.();
    const notes = [turn.compactionNote, turn.pluginNote].filter(Boolean).join(' ');
    setHidden(this.compaction, !notes);
    setText(this.compaction, notes);
    const note = turn.compacting && !stopping ? 'Compacting older messages…' : liveStatusText(turn, { stopping, showReasoning });
    if (this.note.textContent !== note) this.note.textContent = note;
    const runningCommand = turn.lookups?.some((step) => step.tool === 'run_command' && step.status === 'running');
    setText(this.cancel, runningCommand ? (stopping ? 'Stopping…' : 'Stop reply') : 'Cancel');
    if (this.cancel.disabled !== stopping) this.cancel.disabled = stopping;
    // The dots stay while anything can still arrive, so a pause never looks like the end.
    setHidden(this.dots, stopping);
    this.el.classList.toggle('has-notice', Boolean(turn.notice));
    // S5: "Ollama is busy, retrying (2 of 3)…" comes with Cancel (Stop works as well).
    setHidden(this.cancel, !runningCommand && !(turn.notice && turn.retries?.length && !stopping));
  }
}

/**
 * A chat's messages. `handlers`: { copy(text, button), edit(view, msg), regenerate(view, msg?)
 * (S15: the reply to answer again; without it the last one), replay(view, msg),
 * retry(view), fileChip(meta) → element, overflow(view, actionId), summaryView(view, active),
 * summaryUndo(view, active), switchVersion(view, shownId, otherId), scroller() → the scrolling
 * element, windowChanged(view) }. `chat` is the stored Chat (LOCAL v1); this view keeps
 * chat.messages in step with what it shows. `versions` (S6a): chat_get's map of the messages
 * that have other versions (versionfmt.js).
 *
 * S6a: a chat longer than WINDOW_MIN messages is windowed (msgwindow.js): every message has a
 * row, but only the rows near the view are drawn in full; the others are placeholders of the
 * same height. A row is drawn in full before anything needs its buttons (editing, find).
 */
/**
 * S18a: a chat read again because it changed outside the page (a quick ask). `reply` is `chat_get`'s
 * and `old` the view it replaces, if any: a model picked there but not used yet stays picked.
 */
export function viewFrom(makeView, reply, old = null) {
  const { chat } = reply;
  chat.messages = Array.isArray(chat.messages) ? chat.messages : [];
  const view = makeView(chat, reply.versions ?? null);
  view.setReadOnly(reply.readOnly ?? null); // a chat from a newer version (S1a)
  view.setVersionsNotice(reply.versionsNotice ?? null); // saved versions set aside (S6a review)
  view.model = old?.model ?? null;
  return view;
}

export class ChatView {
  constructor(chat, handlers, { versions = null } = {}) {
    this.chat = chat;
    this.handlers = handlers;
    this.el = div('chat-column');
    this.rows = []; // { msg, el, full, edit?, regen?, retry?, fixes?, actions?, ver? } in chat.messages order
    this.extra = new Map(); // message id → measured stats the stored message lacks (this session)
    this.heights = new Map(); // message id → its height when last drawn in full (windowing)
    this.byEl = new WeakMap(); // row element → row
    this.versions = versions && typeof versions === 'object' ? versions : {};
    this.windowed = false;
    this.io = null;
    this.busy = false;
    this.editing = null;
    this.scrollTop = null; // restored when the chat is shown again
    this.model = null; // the model picked while this chat was shown
    this.readOnly = null; // why the chat can't be changed (S1a), see setReadOnly
    this.readOnlyEl = null;
    this.noticeEl = null; // S6a review: saved versions that could not be read (setVersionsNotice)
    this.retryRow = div('msg msg-assistant msg-retry');
    const retryActions = div('msg-actions');
    const retry = document.createElement('button');
    retry.type = 'button';
    retry.className = 'btn';
    retry.append(chatIcon('refresh'), document.createTextNode('Get a reply'));
    retry.addEventListener('click', () => this.handlers.retry(this));
    // S6a review: a regenerate that never produced a reply left the old one as a version after
    // the end; it is offered here (nothing is restored on its own).
    this.endBtn = document.createElement('button');
    this.endBtn.type = 'button';
    this.endBtn.className = 'btn';
    this.endBtn.append(chatIcon('chevronLeft'), document.createTextNode('Show the earlier reply'));
    this.endBtn.title = 'The reply before the last “Try again” was kept as a version';
    this.endBtn.hidden = true;
    this.endBtn.addEventListener('click', () => {
      const msgs = this.chat.messages;
      const ids = endVersions(this.versions, msgs[msgs.length - 1]?.id ?? null);
      if (ids) this.handlers.switchVersion?.(this, msgs[msgs.length - 1]?.id ?? null, ids[ids.length - 1], 0);
    });
    this.getReplyBtn = retry;
    retryActions.append(retry, this.endBtn);
    this.retryRow.append(retryActions);
    this.retryRow.hidden = true;
    this.el.append(this.retryRow);
    this.waitingRow = null; // "a reply is still being written" (one this page did not start)
    this.dividers = new Map(); // S5: summary key → the line above the messages it replaces
    this.#fill(chat.messages ?? []);
    this.refresh();
  }

  /** Builds the rows for `messages` (placeholders when the chat is long enough to window). */
  #fill(messages) {
    this.windowed = messages.length > WINDOW_MIN && typeof IntersectionObserver === 'function';
    for (const msg of messages) this.#push(msg, { stub: this.windowed });
  }

  /** S5: the summaries applied now ([{ summary, first, last }], see compactfmt.js). */
  get activeSummaries() {
    return activeSummaries(this.chat);
  }

  /** S5: replaces the chat's stored summaries (after a save or an undo) and redraws the marks. */
  setSummaries(list) {
    if (Array.isArray(list) && list.length) this.chat.summaries = list;
    else delete this.chat.summaries;
    this.refresh();
  }

  /** S6a: the versions map from chat_get, or a `start` / `saved` event. */
  setVersions(versions) {
    this.versions = versions && typeof versions === 'object' ? versions : {};
    this.refresh();
  }

  /**
   * S5: marks the messages a summary is sent in place of, with a line above them (View, Undo).
   * Dividers are kept per summary and only moved or removed; rows only toggle a class.
   */
  #syncSummaries() {
    const active = activeSummaries(this.chat);
    const want = new Map(active.map((a) => [activeKey([a]), a]));
    for (const [key, d] of this.dividers) {
      if (!want.has(key)) {
        d.el.remove();
        this.dividers.delete(key);
      }
    }
    for (const [key, a] of want) {
      let d = this.dividers.get(key);
      if (!d) {
        d = this.#divider(a);
        this.dividers.set(key, d);
      }
      setHidden(d.undo, Boolean(this.busy || this.readOnly));
      const at = this.rows[a.first]?.el;
      if (at && at.previousSibling !== d.el) this.el.insertBefore(d.el, at);
    }
    this.rows.forEach((row, i) => {
      row.el.classList.toggle('is-summarised', active.some((a) => a.first <= i && i <= a.last));
    });
  }

  #divider(a) {
    const el = div('msg-summary-line');
    el.setAttribute('role', 'note');
    const text = div('msg-summary-text', dividerText(a));
    const view = document.createElement('button');
    view.type = 'button';
    view.className = 'btn btn-small';
    view.textContent = 'View summary';
    view.addEventListener('click', () => this.handlers.summaryView?.(this, a));
    const undo = document.createElement('button');
    undo.type = 'button';
    undo.className = 'btn btn-small';
    undo.textContent = 'Undo';
    undo.title = 'Send the original messages again instead of the summary';
    undo.addEventListener('click', () => this.handlers.summaryUndo?.(this, a));
    el.append(chatIcon('file'), text, view, undo);
    return { el, undo };
  }

  get isEmpty() {
    return this.rows.length === 0 && !this.live;
  }

  /**
   * S1a: the chat file is from a newer version of Observatory, so it is shown but never saved
   * over (`chat_get`'s `readOnly`). Says so above the messages, hides edit, regenerate and
   * retry, and the composer is switched off for it (`composer.js`); the core refuses anyway.
   */
  /** S6a review: one line when this chat's saved versions could not be read (null removes it). */
  setVersionsNotice(text) {
    this.noticeEl?.remove();
    this.noticeEl = null;
    if (!text) return;
    const box = div('chat-versions-notice');
    box.append(chatIcon('alert'), div('chat-versions-notice-text', String(text)));
    this.noticeEl = box;
    this.el.prepend(box);
  }

  setReadOnly(reason) {
    this.readOnlyEl?.remove();
    this.readOnlyEl = null;
    this.readOnly = reason || null;
    this.el.classList.toggle('is-readonly', Boolean(this.readOnly));
    if (this.readOnly) {
      this.cancelEdit();
      const box = div('chat-readonly');
      box.setAttribute('role', 'status');
      const text = div('chat-readonly-text');
      text.append(div('chat-readonly-title', 'Read-only chat'), div('chat-readonly-reason', this.readOnly));
      box.append(chatIcon('alert', 'md'), text);
      this.readOnlyEl = box;
      this.el.prepend(box);
    }
    this.refresh();
  }

  /** Fills `row` (its msg set) with the full message: element and buttons. */
  #build(row) {
    if (row.msg.role === 'user') this.#userRow(row);
    else this.#assistantRow(row);
    row.full = true;
    this.byEl.set(row.el, row);
  }

  /** A new row for `msg`: in full, or as a placeholder (`stub`). */
  #rowFor(msg, { stub = false } = {}) {
    const row = { msg, el: null, full: false };
    if (stub) {
      row.el = this.#stub(row, this.heights.get(msg.id) ?? estimateHeight(msg), this.rows.length + 1);
      this.byEl.set(row.el, row);
    } else {
      this.#build(row);
    }
    return row;
  }

  #push(msg, { stub = false } = {}) {
    const row = this.#rowFor(msg, { stub });
    this.rows.push(row);
    this.el.insertBefore(row.el, this.liveEl ?? this.retryRow);
    if (this.windowed) this.#observer()?.observe(row.el);
    return row;
  }

  #userRow(row) {
    const { msg } = row;
    const el = document.createElement('article');
    el.className = 'msg msg-user';
    if (msg.id) el.dataset.id = msg.id;
    if (msg.attachments?.length) {
      el.dataset.readFiles = '1'; // links after this ask first (chat/replyactions.js, 03 F15)
      // LOCAL's attachment chips: a thumbnail for images, the name and size for files.
      const files = div('msg-attachments');
      for (const a of msg.attachments) {
        if (this.handlers.fileChip && a?.id) files.append(this.handlers.fileChip(a));
        else files.append(div('tag', a?.name ?? 'Attachment'));
      }
      el.append(files);
    }
    const bubble = div('bubble', msg.content ?? ''); // shown exactly as typed
    const actions = div('msg-actions');
    actions.append(iconButton('copy', 'Copy', (b) => this.handlers.copy(msg.content ?? '', b)));
    const edit = iconButton('pencil', 'Edit', () => this.startEdit(row));
    actions.append(edit);
    // S18a: from the quick ask box; requests on this PC start here (compactfmt.js quickStart).
    if (msg.quickAsk === true) el.append(div('set-help msg-context-note', 'Quick ask · starts fresh'));
    if (msg.content) el.append(bubble);
    el.append(actions);
    Object.assign(row, { el, edit, actions, ver: null, verKey: '' });
  }

  #assistantRow(row) {
    const { msg } = row;
    const el = document.createElement('article');
    el.className = 'msg msg-assistant';
    if (msg.id) el.dataset.id = msg.id;
    // S17: a workflow put this text here. It may hold what a file or a model said, so its links ask
    // first, and there is no question to answer again.
    if (msg.fromWorkflow) {
      el.dataset.readFiles = '1';
      el.append(div('set-help msg-context-note msg-from-workflow', workflowOrigin(msg)));
    }
    // Only a message read back from the core carries `createdAt`: one the page assembled from
    // the live stream (an interrupted reply) does not. The self-test looks for this.
    if (msg.createdAt) el.dataset.stored = 'true';
    if (msg.thinking) {
      const r = reasoningBlock(false);
      r.body.append(renderMarkdown(msg.thinking));
      el.append(r.details);
    }
    if (msg.lookups?.length) el.dataset.readFiles = '1'; // links from here on ask first (03 F15)
    // H5: one plain line when workspace context fell back (embedding search unavailable, or
    // the workspace too large to map in full). The core sends it at most once per chat.
    if (typeof msg.compactionNote === 'string' && msg.compactionNote) el.append(div('set-help msg-context-note', msg.compactionNote));
    if (typeof msg.contextNote === 'string' && msg.contextNote) el.append(div('set-help msg-context-note', msg.contextNote));
    // D20: a plug-in that did not start, or tools of it that changed.
    if (typeof msg.pluginNote === 'string' && msg.pluginNote) el.append(div('set-help msg-context-note', msg.pluginNote));
    const agent = msg.agent;
    this.#replyFlow(el, msg);
    if (agent?.planReady && this.handlers.approvePlan) {
      const actions = div('agent-plan-actions');
      const approve = document.createElement('button');
      approve.type = 'button';
      approve.className = 'btn btn-small btn-primary';
      approve.textContent = 'Approve plan';
      const select = document.createElement('select');
      select.setAttribute('aria-label', 'Permissions for the approved plan');
      select.append(new Option('Manual', 'manual'), new Option('Accept edits', 'accept-edits'));
      approve.addEventListener('click', () => this.handlers.approvePlan(this, msg, select.value));
      row.planControls = [approve, select];
      actions.append(select, approve);
      el.append(actions);
    }
    if (agent) {
      const elapsed = agent.totalMs < 1000 ? `${agent.totalMs} ms` : `${(agent.totalMs / 1000).toFixed(1)} s`;
      const count = (n, singular, plural = `${singular}s`) => n ? `${n} ${n === 1 ? singular : plural}` : '';
      const counts = [count(agent.lookups, 'lookup'), count(agent.changes, 'change'), count(agent.commands, 'command attempt')].filter(Boolean);
      const end = agentStopText(agent.stop)
        ?? (agent.planReady ? 'Plan ready' : 'Run complete');
      // H3: one final status from the same evidence: the warning and the label never disagree.
      const { warning, label } = finalStatus(msg, end);
      if (warning) el.append(div('agent-unverified', warning));
      el.append(div('agent-summary set-help', [label, ...counts, elapsed].join(' · ')));
    }

    // S16: the passages from my collections that went with this question.
    const used = knowledgeUsed(msg.request?.knowledge, this.chat.id && msg.id && this.handlers.knowledgeUsed
      ? () => this.handlers.knowledgeUsed(this.chat.id, msg.id) : null);
    if (used) el.append(used);
    // H7: the notes from memory that went with it.
    const remembered = memoryUsed(msg.request?.memory);
    if (remembered) el.append(remembered);

    const status = div('msg-status');
    if (msg.notSaved) {
      // S1a: the core said why it could not save this reply. It is shown, but not on disk.
      status.append(div('tag', 'Not saved: copy it before you leave this chat'));
      const err = div('msg-error');
      err.setAttribute('role', 'alert');
      const t = document.createElement('span');
      t.textContent = msg.notSaved;
      err.append(chatIcon('alert', 'md'), t);
      status.append(err);
    } else if (msg.interrupted) {
      status.append(div('tag', 'Interrupted: this reply may not have been saved'));
    } else if (msg.stopped) {
      status.append(div('tag', msg.content ? 'Stopped' : 'Stopped before it answered'));
    }
    // S5: far fewer tokens were evaluated than estimated, so part of the prompt may be missing.
    if (msg.stats?.possibleTruncation) {
      const tag = div('tag tag-warn', 'Possible truncation: see What was sent');
      tag.title = 'The model read far fewer tokens than Observatory estimated for this request. Part of it may have been left out.';
      status.append(tag);
    }
    let fixes = null;
    let retry = null;
    if (msg.error) {
      const err = div('msg-error');
      err.setAttribute('role', 'alert');
      const text = div('msg-error-text');
      const t = document.createElement('span');
      // S6b wording: the same cleaning as every other error; a long one is cut, with the whole
      // text behind "Show details".
      const said = plainError(msg.error);
      t.textContent = said;
      text.append(t);
      syncErrorDetails(t, said);
      if (msg.errorKind === 'context_overflow') {
        // S5: the server refused a chat too long for the model's memory; nothing was cut.
        err.classList.add('is-overflow');
        // The core's own wording already gives the numbers; the short line is for older wording.
        if (!/Nothing was cut/i.test(msg.error)) text.append(div('msg-error-detail', overflowLine(msg.errorDetail, msg.request?.api === 'openai')));
        fixes = div('msg-error-actions');
        for (const a of OVERFLOW_ACTIONS) {
          const b = document.createElement('button');
          b.type = 'button';
          b.className = 'btn btn-small';
          b.dataset.action = a.id;
          b.textContent = a.label;
          b.addEventListener('click', () => this.handlers.overflow?.(this, a.id));
          fixes.append(b);
        }
        text.append(fixes);
      }
      err.append(chatIcon('alert', 'md'), text);
      status.append(err);
    }
    if (msg.error || msg.interrupted) {
      // S5 (D16): sends the same question again; the failed reply is replaced, never repeated.
      retry = document.createElement('button');
      retry.type = 'button';
      retry.className = 'btn btn-small msg-retry-btn';
      retry.append(chatIcon('refresh'), document.createTextNode('Retry'));
      retry.title = 'Ask again: your message is sent once more, without adding a copy of it';
      retry.addEventListener('click', () => this.handlers.regenerate(this));
      status.append(retry);
    }
    if (status.childElementCount) el.append(status);

    const actions = div('msg-actions');
    if (msg.content) actions.append(iconButton('copy', 'Copy', (b) => this.handlers.copy(msg.content, b)));
    const regen = iconButton('refresh', 'Try again', () => this.handlers.regenerate(this, msg));
    actions.append(regen);
    // S15: an agent reply's steps as a timeline (chat/branchpanel.js); reads the saved record only.
    if (canReplay(msg) && msg.id) {
      const replay = iconButton('replay', 'Replay', () => this.handlers.replay?.(this, msg), 'msg-replay');
      replay.title = 'Replay: step through what this reply did';
      actions.append(replay);
    }
    // H7: a note from this reply, or from the part of it that is selected. Shown while memory is on.
    if (this.handlers.remember && msg.id && msg.content && !msg.notSaved) {
      let part = '';
      const selected = () => selectedIn(el);
      const b = iconButton('bookmark', 'Remember this', () => {
        this.handlers.remember(this, msg, part || selected() || msg.content);
        part = '';
      }, 'msg-remember');
      b.title = 'Remember this: write a note from this reply, or from the part you selected';
      b.addEventListener('pointerdown', () => { part = selected(); }); // a click may clear it
      actions.append(b);
    }
    // Principle 9: exactly what this reply sent to the model.
    if (msg.request) {
      actions.append(iconButton('eye', 'What was sent', () => openSentView(msg, {
        requestBody: this.chat.id && msg.id ? () => this.handlers.requestBody?.(this.chat.id, msg.id) : null,
      })));
    }
    const { text, title } = statsLine(msg, this.extra.get(msg.id));
    if (text) {
      const meta = document.createElement('span');
      meta.className = 'msg-meta num';
      meta.textContent = text;
      if (title) meta.title = title;
      actions.append(meta);
    }
    el.append(actions);
    Object.assign(row, { el, regen, retry, fixes, actions, ver: null, verKey: '' });
  }

  /**
   * The reply's text and steps in the order they happened. Steps with no text between them
   * share one group; the plan, changes and checks join the only group, or follow the reply
   * when there are several.
   */
  #replyFlow(el, msg) {
    const agent = msg.agent;
    const blocks = replyTimeline(answerWithSeparateCheckLine(msg), msg.skills ?? [], msg.lookups ?? []);
    const open = this.handlers.transcriptDetail?.() === 'verbose';
    const group = (label) => {
      const g = document.createElement('details');
      g.className = 'agent-steps';
      g.open = open;
      const heading = document.createElement('summary');
      heading.textContent = label;
      g.append(heading);
      return g;
    };
    const groups = [];
    for (const block of blocks) {
      if (block.type === 'text') {
        const body = div('msg-body');
        if (block.text) body.append(renderMarkdown(block.text));
        el.append(body);
        continue;
      }
      const count = block.lookups.length + block.skills.length;
      const g = group(`${count} tool step${count === 1 ? '' : 's'}`);
      const chips = chipsRow({ ...msg, skills: block.skills, lookups: block.lookups });
      if (chips) g.append(chips);
      for (const step of block.lookups) {
        if (step.command) continue;
        const raw = document.createElement('details');
        raw.className = 'agent-raw-step';
        raw.open = open;
        const label = document.createElement('summary');
        label.textContent = step.summary ?? step.tool;
        const output = document.createElement('pre');
        output.textContent = [
          step.tool + ' ' + JSON.stringify(step.args), step.output, step.permission?.reason,
          step.suggestedBy && 'Suggested by text in ' + step.suggestedBy,
        ].filter(Boolean).join('\n\n');
        raw.append(label, output);
        g.append(raw);
      }
      const commands = commandSteps(block.lookups);
      if (commands) {
        if (open) {
          commands.open = true;
          for (const command of commands.querySelectorAll('.command-step')) command.open = true;
        }
        g.append(commands);
      }
      groups.push(g);
      el.append(g);
    }

    const extras = [];
    if (agent?.plan && !agent.planReady) {
      const plan = document.createElement('details');
      const summary = document.createElement('summary');
      summary.textContent = 'Plan';
      plan.append(summary, renderMarkdown(agent.plan));
      extras.push(plan);
    }
    const changes = changesBar(msg);
    if (changes) extras.push(changes);
    for (const check of agent?.verification ?? []) {
      extras.push(div('set-help', check.summary ?? check.result?.head ?? (check.kind === 'codeCheck' ? 'Fast code check' : 'Project test')));
    }
    if (!extras.length) return;
    if (groups.length === 1) {
      groups[0].append(...extras);
      return;
    }
    const summary = group(groups.length ? 'Changes and checks' : 'Run steps');
    summary.append(...extras);
    if (groups.length) el.append(summary);
    else el.insertBefore(summary, el.querySelector(':scope > .msg-body'));
  }

  /**
   * S6a: "‹ 2 / 3 ›" in the message's actions when it has other versions (an edit or "Try
   * again" kept the old one). Redrawn only when its versions change.
   */
  #syncVersion(row, idle) {
    const v = versionOf(this.versions, row.msg.id);
    row.el.classList.toggle('has-versions', Boolean(v));
    if (!row.full) return;
    const key = v ? `${versionKey(v)}|${idle}` : '';
    if (key === row.verKey) return;
    row.verKey = key;
    row.ver?.remove();
    row.ver = null;
    if (!v) return;
    const box = div('msg-versions');
    box.setAttribute('role', 'group');
    box.setAttribute('aria-label', versionName(v));
    const step = (dir) => {
      const other = versionNeighbour(v, dir);
      const b = iconButton(dir < 0 ? 'chevronLeft' : 'chevron', dir < 0 ? 'Previous version' : 'Next version',
        () => this.handlers.switchVersion?.(this, row.msg.id, other, dir));
      b.dataset.dir = String(dir);
      b.disabled = !other || !idle;
      return b;
    };
    const label = document.createElement('span');
    label.className = 'msg-versions-label num';
    label.textContent = versionLabel(v);
    label.title = 'Editing and “Try again” keep the earlier versions. Switching shows the conversation that followed that version.';
    box.append(step(-1), label, step(1));
    row.actions.prepend(box);
    row.ver = box;
  }

  /** Shows Edit / Try again / Get a reply only where they apply. */
  refresh() {
    const msgs = this.rows.map((r) => r.msg);
    const lastIdx = msgs.length - 1;
    // A read-only chat (S1a) offers no edit, regenerate or retry: the core would refuse them.
    const idle = !this.busy && !this.readOnly;
    if (!this.windowed && this.rows.length > WINDOW_MIN && typeof IntersectionObserver === 'function') {
      // The chat grew long in this session: window it from now on.
      this.windowed = true;
      for (const row of this.rows) this.#observer()?.observe(row.el);
    }
    this.rows.forEach((row, i) => this.#apply(row, i, idle));
    this.#syncSummaries();
    const endIds = idle && this.chat.id ? endVersions(this.versions, msgs[lastIdx]?.id ?? null) : null;
    const unanswered = Boolean(idle && msgs[lastIdx]?.role === 'user' && !msgs[lastIdx].pending && this.chat.id);
    setHidden(this.endBtn, !endIds);
    setHidden(this.getReplyBtn, !unanswered);
    this.getReplyBtn.disabled = Boolean(this.handlers.modelBlocker());
    this.editing?.sync();
    setHidden(this.retryRow, !(unanswered || endIds));
  }

  /** The position-dependent parts of one row (S6a: any of your stored messages can be edited). */
  #apply(row, i, idle) {
    const last = i === this.rows.length - 1;
    row.el.classList.toggle('is-last', last);
    this.#syncVersion(row, idle);
    if (!row.full) return;
    const blocker = this.handlers.modelBlocker();
    for (const control of row.planControls ?? []) control.disabled = !idle || !last || Boolean(blocker);
    for (const button of [row.regen, row.retry].filter(Boolean)) button.disabled = Boolean(blocker);
    // Edit needs a stored id (not the optimistic copy).
    setHidden(row.edit, !(idle && !row.msg.pending && this.chat.id));
    // S15: any reply to a question can be answered again; what follows an earlier one is kept.
    const answers = i > 0 && this.rows[i - 1].msg.role === 'user';
    setHidden(row.regen, !(idle && answers && this.chat.id && !row.msg.fromWorkflow));
    if (row.regen) {
      row.regen.title = last ? 'Try again (this reply is kept as a version)'
        : 'Try again from here (this reply and what follows are kept as a version)';
    }
    setHidden(row.retry, !(idle && last && this.chat.id));
    setHidden(row.fixes, !(idle && last && this.chat.id));
  }

  // ---- windowing (S6a) -------------------------------------------------------------------

  /** The view is dropped (pages/chat.js's cache): the observer lets go of its rows. */
  dispose() {
    this.disposed = true;
    this.io?.disconnect();
    this.io = null;
  }

  #observer() {
    if (this.disposed) return null;
    if (this.io || typeof IntersectionObserver !== 'function') return this.io;
    this.io = new IntersectionObserver((entries) => this.#onIntersect(entries), {
      root: this.handlers.scroller?.() ?? null,
      rootMargin: `${MARGIN_PX}px 0px`,
    });
    return this.io;
  }

  #onIntersect(entries) {
    // Not on screen (another chat is shown): nothing is near the view, and nothing changes.
    if (!this.el.isConnected) return;
    let changed = false;
    for (const e of entries) {
      const row = this.byEl.get(e.target);
      if (!row || row.el !== e.target) continue;
      if (e.isIntersecting && !row.full) {
        this.#hydrate(row);
        changed = true;
      } else if (!e.isIntersecting && row.full && this.#canDrop(row)) {
        this.#dehydrate(row);
        changed = true;
      }
    }
    if (changed) this.handlers.windowChanged?.(this);
  }

  /**
   * Keeps the message `id` drawn while it holds something the page points at (find's current
   * match); null lets it go again.
   */
  hold(id) {
    this.held = id ?? null;
  }

  /**
   * A row stays drawn while it is being edited, holds the focus or find's current match, or
   * has open reasoning.
   */
  #canDrop(row) {
    if (!this.windowed || this.editing?.row === row) return false;
    if (this.held && row.msg.id === this.held) return false;
    if (row.el.contains(document.activeElement)) return false;
    if (row.el.querySelector('details[open]')) return false;
    return row !== this.rows[this.rows.length - 1];
  }

  #swap(row, old) {
    old.replaceWith(row.el);
    if (this.io) {
      this.io.unobserve(old);
      this.io.observe(row.el);
    }
    // The summary marks follow the element.
    if (old.classList.contains('is-summarised')) row.el.classList.add('is-summarised');
  }

  /**
   * A placeholder for `row` (at `position`, 1-based). Focus (a screen reader or a script moving
   * there) draws it in full and moves the focus onto the drawn message.
   */
  #stub(row, height, position) {
    const el = makeStub(row.msg, height, position);
    el.addEventListener('focus', () => {
      if (row.el !== el) return;
      const full = this.#hydrate(row);
      full.tabIndex = -1;
      full.addEventListener('blur', () => full.removeAttribute('tabindex'), { once: true });
      full.focus({ preventScroll: true });
      this.handlers.windowChanged?.(this);
    });
    return el;
  }

  #hydrate(row) {
    if (row.full) return row.el;
    const old = row.el;
    this.#build(row);
    this.#swap(row, old);
    const i = this.rows.indexOf(row);
    this.#apply(row, i, !this.busy && !this.readOnly);
    return row.el;
  }

  #dehydrate(row) {
    const h = row.el.offsetHeight;
    if (h) this.heights.set(row.msg.id, h);
    const old = row.el;
    Object.assign(row, { el: this.#stub(row, h || estimateHeight(row.msg), this.rows.indexOf(row) + 1), full: false,
      edit: null, regen: null, retry: null, fixes: null, actions: null, ver: null, verKey: '' });
    this.byEl.set(row.el, row);
    this.#swap(row, old);
    row.el.classList.toggle('is-last', row === this.rows[this.rows.length - 1]);
    row.el.classList.toggle('has-versions', Boolean(versionOf(this.versions, row.msg.id)));
  }

  /** Draws the message with `id` in full (if it is a placeholder) and returns its element. */
  ensure(id) {
    const row = this.rows.find((r) => r.msg.id === id);
    return row ? this.#hydrate(row) : null;
  }

  /** The message behind a placeholder element, or null (a full row, or not a row). */
  stubMessage(el) {
    const row = this.byEl.get(el);
    return row && !row.full && row.el === el ? row.msg : null;
  }

  /**
   * Before the chat is shown at its end: draws the last `px` worth of messages in full, so the
   * end is right at once (the rest follow as they come near the view).
   */
  prepareTail(px) {
    if (!this.windowed) return;
    const heights = this.rows.map((r) => (r.full ? r.el.offsetHeight || estimateHeight(r.msg)
      : this.heights.get(r.msg.id) ?? estimateHeight(r.msg)));
    for (let i = tailStart(heights, px); i < this.rows.length; i++) this.#hydrate(this.rows[i]);
  }

  setBusy(busy) {
    this.busy = busy;
    if (busy) this.cancelEdit();
    this.refresh();
  }

  /**
   * Shows that a reply is being written in this chat by a turn this page does not follow
   * (started before the page was reloaded). `chat_get`'s `busy` flag drives it.
   */
  setWaiting(on, { stopping = false } = {}) {
    if (on && !this.waitingRow) {
      this.waitingRow = div('msg msg-assistant is-live msg-waiting');
      const status = div('msg-status');
      this.waitingNote = document.createElement('span');
      this.waitingNote.className = 'msg-meta live-note';
      status.append(typingDots(), this.waitingNote);
      this.waitingRow.append(status);
      this.el.insertBefore(this.waitingRow, this.retryRow);
    }
    if (this.waitingRow) {
      this.waitingRow.hidden = !on;
      const text = stopping ? 'Stopping…' : 'A reply is still being written in this chat. It appears here when it is finished.';
      if (this.waitingNote.textContent !== text) this.waitingNote.textContent = text;
    }
    if (!on) this.setAsking(null);
    this.setBusy(on);
  }

  /** Adds a message at the end (before the live reply, if any). */
  append(msg) {
    this.chat.messages.push(msg);
    this.#push(msg);
    this.refresh();
  }

  /** Replaces the message with `id` (e.g. the optimistic question with the stored one). */
  replace(id, msg) {
    const i = this.rows.findIndex((r) => r.msg.id === id);
    if (i < 0) return;
    const old = this.rows[i].el;
    const row = this.#rowFor(msg);
    this.#swap(row, old);
    this.rows[i] = row;
    this.chat.messages[i] = msg;
    this.refresh();
  }

  /** Removes messages from index `i` to the end. */
  truncate(i) {
    for (const row of this.rows.splice(i)) {
      this.io?.unobserve(row.el);
      row.el.remove();
    }
    this.chat.messages.splice(i);
    this.refresh();
  }

  /** Rebuilds from a list of messages (only after a refused edit or regenerate). */
  restore(messages) {
    this.truncate(0);
    for (const msg of messages) this.append(msg);
  }

  /** S6a: shows another conversation (after switching versions): `messages` and `versions`. */
  load(messages, versions) {
    this.cancelEdit();
    this.truncate(0);
    this.versions = versions && typeof versions === 'object' ? versions : {};
    this.#fill(messages);
    this.chat.messages.push(...messages);
    this.refresh();
  }

  startLive(options) {
    this.live = new LiveReply({ ...options, onAsks: () => this.handlers.asksChanged?.(this) });
    this.liveEl = this.live.el;
    this.el.insertBefore(this.liveEl, this.retryRow);
    return this.live;
  }

  /** Drops the live reply without a message (the turn was refused before it started). */
  dropLive() {
    this.liveEl?.remove();
    this.live = null;
    this.liveEl = null;
    this.handlers.asksChanged?.(this);
  }

  /** Swaps the live reply for the stored message. `extra`: measured stats to show with it. */
  finishLive(msg, extra) {
    if (extra && msg.id) this.extra.set(msg.id, extra);
    const row = this.#rowFor(msg);
    if (this.liveEl) this.liveEl.replaceWith(row.el);
    else this.el.insertBefore(row.el, this.retryRow);
    if (this.windowed) this.#observer()?.observe(row.el);
    this.live = null;
    this.liveEl = null;
    this.rows.push(row);
    this.chat.messages.push(msg);
    this.refresh();
    this.handlers.asksChanged?.(this);
  }

  /**
   * "Ask before each lookup" for a reply this page does not follow (after a reload): shows
   * the Allow / Deny card under the waiting note, or removes it (`null`).
   */
  setAsking(lookup) {
    const id = lookup?.id ?? null;
    if ((this.askingId ?? null) === id) return;
    this.askingId = id;
    this.askingEl?.remove();
    this.askingEl = null;
    this.asking = null;
    if (lookup && this.waitingRow) {
      this.asking = lookup;
      this.askingEl = lookupChip(lookup);
      this.waitingRow.append(this.askingEl);
    }
    this.handlers.asksChanged?.(this);
  }

  /** The steps of this chat's reply that are waiting for Allow or Deny, oldest first. */
  pendingAsks() {
    return this.live?.asks ?? (this.asking ? [this.asking] : []);
  }

  // ---- editing one of your messages (S6a: any of them; the old one is kept as a version) ----

  /** Up arrow in an empty message box: edit the last question when Edit is offered. */
  editLast() {
    const row = [...this.rows].reverse().find((r) => r.msg.role === 'user');
    if (!row) return false;
    this.#hydrate(row);
    if (!row.edit || row.edit.hidden) return false;
    this.startEdit(row);
    return true;
  }

  startEdit(row) {
    if (this.busy || this.editing) return;
    this.#hydrate(row);
    const msg = row.msg;
    const box = div('edit-box');
    const ta = document.createElement('textarea');
    ta.value = msg.content ?? '';
    ta.rows = Math.min(12, Math.max(2, ta.value.split('\n').length));
    ta.setAttribute('aria-label', 'Edit your message');
    const actions = div('edit-actions');
    const hint = document.createElement('span');
    hint.className = 'edit-hint';
    const later = this.rows.indexOf(row) < this.rows.length - 2;
    hint.textContent = `${sendKeyNow() === 'ctrl-enter' ? 'Ctrl+Enter' : 'Enter'} to send · Esc to cancel`
      + (later ? ' · the conversation after it is kept as a version' : '');
    const cancel = document.createElement('button');
    cancel.type = 'button';
    cancel.className = 'btn';
    cancel.textContent = 'Cancel';
    const save = document.createElement('button');
    save.type = 'button';
    save.className = 'btn btn-primary';
    save.textContent = 'Send edited message';
    actions.append(hint, cancel, save);
    box.append(ta, actions);
    const parts = [...row.el.children];
    row.el.replaceChildren(box);
    row.el.classList.add('is-editing');
    ta.focus();
    ta.setSelectionRange(ta.value.length, ta.value.length);
    // As in LOCAL, a message with files may be sent with no text.
    const hasFiles = Boolean(msg.attachments?.length);
    const sync = () => {
      const blocker = this.handlers.modelBlocker();
      save.disabled = Boolean(blocker) || (!hasFiles && !ta.value.trim());
      save.title = blocker ?? '';
    };
    this.editing = { row, parts, sync };
    ta.addEventListener('input', sync);
    sync();

    const submit = () => {
      const text = ta.value.trim() ? ta.value : '';
      if (save.disabled || (!text && !hasFiles)) return;
      this.cancelEdit();
      this.handlers.edit(this, msg, text);
    };
    cancel.addEventListener('click', () => this.cancelEdit());
    save.addEventListener('click', submit);
    ta.addEventListener('keydown', (e) => {
      if (isSendKey(e, sendKeyNow())) {
        e.preventDefault();
        submit();
      } else if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        this.cancelEdit();
      }
    });
  }

  cancelEdit() {
    if (!this.editing) return;
    const { row, parts } = this.editing;
    this.editing = null;
    row.el.classList.remove('is-editing');
    row.el.replaceChildren(...parts);
  }
}
