// The Chat page's replies (pages/chat.js is the coordinator): running a turn (send, edit one of
// your messages, try again), its stream events, stop, switching between versions of a message
// (S6a) or to any branch (S15), and watching a reply this page did not start (one that was running before a reload).
//
// Live-view rule: stream events only update the turn's state; the reply is drawn at most once
// per animation frame, and not at all while the page or the window is hidden or another chat
// is shown. It catches up when it becomes visible.

import { errorText, historyChoiceAsk, resendFilesAsk, selectedModelBlocker } from './chatfmt.js';
import { newTurn, applyEvent, isLive, measuredFirstToken, liveMessage, unsavedMessage } from './stream.js';
import { attachmentIds } from './attachfmt.js';
import { toast, filesDialog } from './dialog.js';
import { chooseHistory, undoHistory } from './historychoice.js';
import { announce } from '../announce.js';
import { createTurnAnnouncements } from '../announcefmt.js';
import { versionOf, versionName } from './versionfmt.js';
import { noteGenerationEvent, endGeneration } from '../genspeed.js';

const BUSY_POLL_MS = 1500; // re-check a chat whose reply this page did not start
const SAVE_WAIT_MS = 15000; // after turn_finished; then the reply shows as interrupted

const now = () => performance.now();
const APPROVE_TEXT = 'I approve the plan in the preceding reply. Carry it out and report what you verified.';

export function startTurns(ctx) {
  const { inputEl } = ctx.dom;
  const { api, state, views, turns, waiting, tray } = ctx;

  const approvals = new Set();
  const approvingPlan = (view = state.current) => approvals.has(view);
  const turnClaimed = (view) => turns.has(view) || waiting.has(view) || approvingPlan(view);
  let pendingIds = 0;
  const turnAnnouncement = createTurnAnnouncements();

  function busyIds() {
    const ids = new Set();
    for (const ctl of turns.values()) if (ctl.view.chat.id) ids.add(ctl.view.chat.id);
    for (const view of waiting.keys()) ids.add(view.chat.id);
    return ids;
  }

  // ---- a reply this page did not start (it was running before a reload) -----------------

  /** Shows the chat as busy and re-reads it until the reply has been saved. */
  function watchBusy(view) {
    if (waiting.has(view)) return;
    waiting.set(view, { timer: 0, stopping: false });
    view.setWaiting(true);
    pollBusy(view, BUSY_POLL_MS);
    ctx.markList();
  }

  function stopWatching(view) {
    const w = waiting.get(view);
    if (!w) return;
    clearTimeout(w.timer);
    waiting.delete(view);
  }

  function pollBusy(view, delay) {
    const w = waiting.get(view);
    if (!w) return;
    clearTimeout(w.timer);
    w.timer = setTimeout(async () => {
      if (!waiting.has(view)) return;
      let reply = null;
      try {
        reply = await api.get(view.chat.id);
      } catch {
        pollBusy(view, BUSY_POLL_MS * 2); // try again a little later
        return;
      }
      if (!waiting.has(view)) return;
      if (reply?.busy) {
        view.setAsking(reply.asking ?? null);
        pollBusy(view, BUSY_POLL_MS);
        return;
      }
      // Finished (or deleted): swap in the chat as stored.
      stopWatching(view);
      const id = view.chat.id;
      if (!reply?.chat) {
        views.delete(id);
        if (view === state.current) ctx.newChat();
      } else {
        reply.chat.messages = Array.isArray(reply.chat.messages) ? reply.chat.messages : [];
        const fresh = ctx.makeView(reply.chat, reply.versions);
        views.set(id, fresh);
        if (view === state.current) ctx.show(fresh, { focus: false });
      }
      ctx.markList();
      ctx.renderComposer();
      ctx.refreshList();
    }, delay);
  }

  // ---- turns ----------------------------------------------------------------------------

  /** Draws the live reply for `ctl` now, if its chat is on screen. */
  function drawTurn(ctl) {
    ctl.frame = 0;
    if (!ctl.live || !ctx.shown(ctl.view)) {
      ctl.dirty = true;
      return;
    }
    ctl.dirty = false;
    const stick = ctx.nearBottom();
    ctl.live.render(ctl.turn, { stopping: ctl.stopping, showReasoning: ctx.showReasoning() });
    if (stick) ctx.scrollToBottom();
    ctx.updateJump();
  }

  function schedule(ctl) {
    if (ctl.frame || !ctx.shown(ctl.view)) {
      ctl.dirty = true;
      return;
    }
    ctl.frame = requestAnimationFrame(() => drawTurn(ctl));
  }

  /** S15: a new or another branch ended an approval or a mode: say so and show what applies now. */
  function permissionsChanged(note) {
    if (typeof note !== 'string' || !note) return;
    toast(note, { timeout: 9000 });
    ctx.devBar?.refresh();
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
    if (turn.versions) view.setVersions(turn.versions); // S6a: an edit's question now has versions
    ctl.live.setId(turn.assistantId);
    if (view === state.current) ctx.renderHead();
    if (ctl.stopRequested) stop(view);
    ctx.refreshList();
  }

  /** Ends a turn: swaps in the stored (or interrupted) message and frees the chat. */
  function endTurn(ctl, { message = null, deleted = false } = {}) {
    if (ctl.ended) return;
    ctl.ended = true;
    clearTimeout(ctl.saveTimer);
    if (ctl.frame) cancelAnimationFrame(ctl.frame);
    const { view, turn } = ctl;
    turns.delete(view);
    endGeneration(ctl);
    if (deleted) return;
    const extra = { firstTokenMs: turn.stats?.time_to_first_token_ms ?? measuredFirstToken(turn) };
    const stick = view === state.current && ctx.nearBottom();
    view.finishLive(message ?? liveMessage(turn, { model: ctl.model, interrupted: true }), extra);
    if (turn.versions) view.setVersions(turn.versions); // S6a: a regenerated reply has versions
    if (turn.summary?.title) view.chat.title = turn.summary.title;
    view.chat.model = ctl.model;
    view.setBusy(false);
    if (view === state.current) {
      ctx.renderHead();
      ctx.renderComposer();
      ctx.renderMeter();
      if (stick) ctx.scrollToBottom();
      ctx.updateJump();
    } else if (message?.error) {
      toast(`A reply in "${view.chat.title}" failed: ${message.error}`, { kind: 'error', timeout: 7000 });
    }
    ctx.markList();
    ctx.refreshList();
  }

  function onEvent(ctl, ev) {
    if (ctl.ended) return;
    const changed = applyEvent(ctl.turn, ev, now());
    noteGenerationEvent(ctl, ev, ctl.model); // S10: the Monitor strip's speed (no DOM work here)
    // S6b: milestones (started, retrying, failed, finished) for screen readers, never the words.
    const said = turnAnnouncement(ctl.turn, changed, { title: ctl.view.chat.title, shown: ctl.view === state.current && state.active });
    if (said) announce(said.text, said);
    if (changed.has('start')) {
      onStart(ctl);
      permissionsChanged(ev.permissionsNote);
    }
    if (changed.has('compaction') && Array.isArray(ev.summaries)) ctl.view.setSummaries(ev.summaries);
    if (changed.has('saved')) {
      endTurn(ctl, { message: ctl.turn.saved ?? liveMessage(ctl.turn, { model: ctl.model }) });
      return;
    }
    if (changed.has('saveFailed')) {
      // Keep the reply on the page with the reason it was not saved (S1a).
      const message = unsavedMessage(ctl.turn, { model: ctl.model });
      endTurn(ctl, { message });
      if (ctl.view !== state.current) {
        toast(`A reply in "${ctl.view.chat.title}" was not saved: ${message.notSaved}`, { kind: 'error', timeout: 9000 });
      }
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
   * `history: { chatId, model }` lets a refusal over earlier messages for another computer
   * ask what to send there (review step 1), save the answer and try once more (only once).
   * `history.files` ('edit' or 'regenerate') lets a refusal over a question's files ask
   * whether to send them again (H6); `call` then gets `{ resendFiles, keepFiles, resendAddress, resendNames }`.
   * `reload`: the call starts a branch, so after a refusal the file decides what is shown (S15).
   */
  async function runTurn(view, { call, undo, pendingId = null, history = null, reload = false }) {
    const ctl = {
      view, turn: newTurn(now()), model: state.selectedModel, pendingId,
      live: null, frame: 0, dirty: false, stopping: false, stopRequested: false, ended: false, saveTimer: 0,
    };
    turns.set(view, ctl);
    // S5: Cancel next to "Ollama is busy, retrying…" stops the turn like Stop does.
    ctl.live = view.startLive({ onCancel: () => stop(view) });
    view.setBusy(true);
    ctx.renderStage();
    if (view === state.current) {
      ctx.renderComposer();
      ctx.scrollToBottom();
    }
    ctx.markList();
    schedule(ctl);
    let asked = false;
    let askedFiles = false;
    let resend = {};
    // F10: a history choice saved for this request, put back if it then sends nothing.
    let chosen = null;
    for (;;) {
      try {
        await call((ev) => onEvent(ctl, ev), resend);
        return;
      } catch (err) {
        const ask = historyChoiceAsk(err);
        const files = resendFilesAsk(err);
        let shown = err;
        const open = !ctl.ended && !ctl.turn.chatId;
        if (ask && !asked && open && history?.chatId) {
          asked = true;
          const result = await chooseHistory(api, history, ask);
          if (result === 'saved') {
            chosen = ask;
            continue;
          }
          // Saving failed: that one message replaces "Nothing was sent".
          if (result) shown = result;
        } else if (files && !askedFiles && open && history?.files) {
          askedFiles = true;
          const choice = await filesDialog({ ...files, canLeaveOut: history.files === 'edit' });
          if (choice) {
            resend = { resendFiles: files.messageId, keepFiles: choice === 'keep', resendAddress: files.address, resendNames: files.files };
            continue;
          }
        }
        const kept = chosen && !ctl.turn.chatId ? await undoHistory(api, history, chosen) : '';
        const started = Boolean(ctl.turn.chatId);
        refused(view, ctl, shown, undo, kept);
        if (reload && !started) await reloadFromFile(view);
        return;
      }
    }
  }

  function refused(view, ctl, err, undo, kept = '') {
    if (ctl.ended) return;
    // Cancel on the history or files question: nothing was saved or sent, and the words come back.
    const ask = historyChoiceAsk(err) ?? resendFilesAsk(err);
    const text = [ask ? `Nothing was sent to ${ask.host}.` : errorText(err), kept].filter(Boolean).join(' ');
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
    if (view === state.current) {
      ctx.renderStage();
      ctx.renderComposer();
    }
    ctx.markList();
    toast(text, ask ? { timeout: 7000 } : { kind: 'error', timeout: 7000 });
    if (!ask && /model|ollama/i.test(text)) ctx.loadModels();
  }

  /**
   * S15: Edit and Try again save the new branch before the reply starts, so a late refusal can
   * leave the file on the new branch. The page then shows what the file has; the old
   * conversation is one step away in the switcher. The same messages: nothing to do.
   */
  async function reloadFromFile(view) {
    if (turnClaimed(view) || view.busy) return;
    const idsOf = (messages) => messages.map((m) => m.id).join(' ');
    view.setBusy(true); // nothing starts from a conversation that may be out of date
    if (view === state.current) ctx.renderComposer();
    let stored = null;
    try {
      stored = await api.get(view.chat.id);
    } catch (err) {
      toast(`Could not read this chat again: ${errorText(err)} Open it again before you go on.`, { kind: 'error', timeout: 9000 });
    }
    view.setBusy(false);
    const messages = stored?.chat?.messages;
    if (Array.isArray(messages) && !stored.busy && idsOf(messages) !== idsOf(view.chat.messages)) {
      loadStored(view, stored);
      branchChanged(view, stored);
      if (view === state.current) ctx.devBar?.refresh(); // the branch may have ended an approval
      ctx.refreshList();
    } else if (view === state.current) {
      ctx.renderComposer();
    }
  }

  function send() {
    const view = state.current;
    if (!view || turnClaimed(view) || view.busy || ctx.sendBlocker()) return;
    // With files attached the text may be empty.
    const text = inputEl.value.trim() ? inputEl.value : '';
    const files = tray.takeReady();
    inputEl.value = '';
    ctx.autosize();
    sendMessage(view, text, files, state.selectedModel, { restoreDraft: true });
  }

  async function approvePlan(view, msg, mode) {
    const chatId = view.chat.id;
    const model = state.selectedModel;
    if (view !== state.current || !chatId || view.readOnly || view.busy || turnClaimed(view)
      || !msg.agent?.planReady || view.rows.at(-1)?.msg.id !== msg.id
      || !['manual', 'accept-edits'].includes(mode)) return;
    if (selectedModelBlocker(state.models, model)) {
      toast('Connect a model before approving this plan.', { kind: 'error' });
      return;
    }
    approvals.add(view);
    view.setBusy(true);
    ctx.renderComposer();
    // M7: the mode changes only once the recipient will see the plan, and goes back if the
    // approval is not sent.
    // The undo puts back both the profile and the mode as they were.
    const before = ctx.devBar.snapshot();
    // F10: a history choice saved by the check goes back with the mode.
    let chosen = null;
    const restore = () => {
      if (chosen) undoHistory(api, { chatId, model }, chosen);
      return ctx.devBar.restore(before, chatId).catch((err) => {
        toast(`The permission mode could not be put back: ${errorText(err)}`, { kind: 'error' });
      });
    };
    let changed = false;
    try {
      const reach = await planReaches(chatId, model, msg.id);
      if (!reach) return;
      chosen = reach.chosen;
      try {
        await ctx.devBar.setMode(mode, chatId);
      } catch (err) {
        // The profile changed but the mode didn't: that is put back too.
        changed = Boolean(err?.partial);
        throw err;
      }
      changed = true;
      const blocker = selectedModelBlocker(state.models, model);
      if (blocker) throw new Error(blocker);
      sendMessage(view, APPROVE_TEXT, [], model, { approvesPlan: msg.id, onRefused: restore });
      changed = false; // a refusal from here on puts the mode back (onRefused)
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
      if (!changed && chosen) undoHistory(api, { chatId, model }, chosen);
    } finally {
      if (changed) restore();
      approvals.delete(view);
      if (!turns.has(view)) view.setBusy(false);
      if (view === state.current) ctx.renderComposer();
    }
  }

  /**
   * M7: whether the approval would reach a recipient that can see the plan. Rust runs every
   * check of a real send and sends nothing. Asks the history question once if needed; any
   * other refusal is shown and nothing changes.
   */
  async function planReaches(chatId, model, planId) {
    let asked = false;
    let chosen = null;
    for (;;) {
      try {
        await api.send({ chatId, content: APPROVE_TEXT, model, approvesPlan: planId, checkOnly: true }, () => {});
        return { chosen };
      } catch (err) {
        const ask = historyChoiceAsk(err);
        if (ask && !asked) {
          asked = true;
          const result = await chooseHistory(api, { chatId, model }, ask);
          if (result === 'saved') {
            chosen = ask;
            continue;
          }
          toast(result ?? `Nothing was sent to ${ask.host}. The permission mode was not changed.`, { timeout: 7000 });
          return false;
        }
        const kept = chosen ? await undoHistory(api, { chatId, model }, chosen) : '';
        toast([errorText(err), kept].filter(Boolean).join(' '), { kind: 'error', timeout: 9000 });
        return false;
      }
    }
  }

  function sendMessage(view, text, files, model, { restoreDraft = false, approvesPlan = null, onRefused = null } = {}) {
    const pendingId = `pending-${++pendingIds}`;
    const optimistic = { id: pendingId, role: 'user', content: text, createdAt: new Date().toISOString(), pending: true };
    if (files.length) optimistic.attachments = files;
    view.append(optimistic);
    const chatId = view.chat.id;
    // A new chat started from a summary says which chat it continues, for its title.
    const continued = !chatId && view.chat.continuedFrom ? { continuedFrom: view.chat.continuedFrom } : {};
    // S16: a new chat's collections go with its first message; afterwards the chat has them.
    const ids = chatId ? [] : ctx.knowledge?.ids() ?? [];
    const knowledge = ids.length ? { knowledge: ids } : {};
    runTurn(view, {
      pendingId,
      history: { chatId, model },
      call: (onEv) => api.send({ chatId, content: text, model, attachments: attachmentIds(files), approvesPlan, ...continued, ...knowledge }, onEv),
      undo: () => {
        onRefused?.();
        const i = view.rows.findIndex((r) => r.msg.id === pendingId);
        if (i >= 0) view.truncate(i);
        if (restoreDraft) tray.restore(files); // not used: they can be sent again
        // Give the words back, as LOCAL does, unless something new was typed meanwhile.
        if (restoreDraft && view === state.current && !inputEl.value) {
          inputEl.value = text;
          ctx.autosize();
        }
      },
    });
  }

  /**
   * Sends an edited version of one of your messages (S6a: any of them, not only the last).
   * The page drops the old message and what followed it; the core keeps them as a version.
   */
  function editMessage(view, msg, text) {
    if (view.readOnly) return; // S1a: the buttons are hidden; the core would refuse anyway
    if (turnClaimed(view) || view.busy || !view.chat.id) return;
    const blocker = selectedModelBlocker(state.models, state.selectedModel);
    if (blocker) {
      toast(blocker, { kind: 'error' });
      return;
    }
    const i = view.chat.messages.indexOf(msg);
    if (i < 0 || msg.role !== 'user') return;
    const before = view.chat.messages.slice();
    view.truncate(i);
    const pendingId = `pending-${++pendingIds}`;
    view.append({ ...msg, id: pendingId, content: text, pending: true });
    const chatId = view.chat.id;
    const model = state.selectedModel;
    runTurn(view, {
      pendingId,
      history: { chatId, model, files: 'edit' },
      reload: true,
      call: (onEv, resend) => api.edit({ chatId, messageId: msg.id, content: text, model, ...resend }, onEv),
      undo: () => view.restore(before),
    });
  }

  /**
   * Answers a question again. `msg` (S15): the reply to replace, anywhere in the conversation;
   * without it, the last question. The core keeps the old reply and what follows as a version.
   */
  function regenerate(view, msg = null) {
    if (view.readOnly) return;
    if (turnClaimed(view) || view.busy || !view.chat.id) return;
    const blocker = selectedModelBlocker(state.models, state.selectedModel);
    if (blocker) {
      toast(blocker, { kind: 'error' });
      return;
    }
    const before = view.chat.messages.slice();
    const at = msg ? before.indexOf(msg) : before.length - 1;
    if (at < 0) return;
    const reply = before[at]?.role === 'assistant' ? before[at] : null;
    if (reply) view.truncate(at);
    const messageId = msg && at < before.length - 1 ? reply?.id ?? null : null;
    const chatId = view.chat.id;
    const model = state.selectedModel;
    runTurn(view, {
      history: { chatId, model, files: 'regenerate' },
      reload: true,
      call: (onEv, resend) => api.regenerate({ chatId, model, messageId, ...resend }, onEv),
      undo: () => view.restore(before),
    });
  }

  function stop(view = state.current) {
    const wait = view && waiting.get(view);
    if (wait) {
      if (wait.stopping) return;
      wait.stopping = true;
      view.setWaiting(true, { stopping: true });
      api.stop(view.chat.id)
        .then(() => pollBusy(view, 200))
        .catch((err) => {
          wait.stopping = false;
          view.setWaiting(true);
          toast(errorText(err), { kind: 'error' });
        })
        .finally(() => { if (view === state.current) ctx.renderComposer(); });
      if (view === state.current) ctx.renderComposer();
      return;
    }
    const ctl = view && turns.get(view);
    if (!ctl || ctl.stopping || !isLive(ctl.turn)) return;
    if (!ctl.turn.chatId) {
      ctl.stopRequested = true; // sent as soon as the core says which chat it is
    } else {
      api.stop(ctl.turn.chatId).catch((err) => toast(errorText(err), { kind: 'error' }));
    }
    ctl.stopping = true;
    schedule(ctl);
    if (view === state.current) ctx.renderComposer();
  }
  const replyRunning = () => Boolean(state.current && (turns.has(state.current) || waiting.has(state.current)));

  /**
   * S6a: shows another version of a message (`otherId`) in place of `shownId`. The core keeps
   * the conversation shown now as a version; nothing is deleted. The message stays where it
   * was on screen, and the focus stays on the same arrow for keyboard users.
   */
  let switching = false;
  const cannotSwitch = (view) => view.readOnly || switching || !view.chat.id || turnClaimed(view) || view.busy;

  /** Runs `call` (a command that shows another branch) and loads what it answers. Null: refused. */
  async function changeBranch(view, call) {
    switching = true;
    view.setBusy(true);
    let reply = null;
    try {
      reply = await call(view.chat.id);
    } catch (err) {
      view.setBusy(false);
      toast(errorText(err), { kind: 'error' });
      return null;
    } finally {
      switching = false;
    }
    if (!reply?.chat) {
      view.setBusy(false);
      toast('That chat no longer exists.', { kind: 'error' });
      ctx.refreshList();
      return null;
    }
    view.busy = false;
    reply.chat.messages = Array.isArray(reply.chat.messages) ? reply.chat.messages : [];
    loadStored(view, reply);
    return reply;
  }

  /** Shows the conversation of a `chat_get`-shaped answer in `view`. */
  function loadStored(view, reply) {
    view.load(reply.chat.messages, reply.versions);
    if (reply.chat.summaries) view.chat.summaries = reply.chat.summaries;
    else delete view.chat.summaries;
    view.refresh();
    if (view === state.current) ctx.renderStage();
  }

  /** The rest of the page follows the branch shown now. */
  function branchChanged(view, reply) {
    if (view === state.current) {
      ctx.renderComposer();
      ctx.renderMeter();
      ctx.refreshEstimate?.();
      ctx.updateJump();
      ctx.find?.refresh({ quiet: true });
      ctx.branches?.sync();
    }
    permissionsChanged(reply.permissionsNote);
  }

  /** S15: shows the branch the message `id` is in (the branch tree), and goes to that message. */
  async function showBranch(view, id) {
    if (view.readOnly) {
      toast(view.readOnly);
      return;
    }
    if (cannotSwitch(view)) {
      toast('Wait for the reply to finish, then choose a branch.');
      return;
    }
    const reply = await changeBranch(view, (chatId) => api.showBranch(chatId, id));
    if (!reply) return;
    if (view === state.current) ctx.scrollToMessage(view, id);
    branchChanged(view, reply);
    announce('Showing another branch.', { key: 'chat-version' });
    ctx.refreshList();
  }

  async function switchVersion(view, shownId, otherId, dir = 0) {
    if (!otherId || cannotSwitch(view)) return;
    const i = view.chat.messages.findIndex((m) => m.id === shownId);
    if (i < 0) return;
    const hadFocus = view.el.contains(document.activeElement);
    const at = ctx.rowOffset(view, shownId);
    const reply = await changeBranch(view, (chatId) => api.switchVersion(chatId, otherId));
    if (!reply) return;
    const shown = reply.chat.messages[i]?.id ?? null;
    if (view === state.current) ctx.keepRowAt(view, shown, at);
    branchChanged(view, reply);
    if (view === state.current) {
      // S6a + S6b: say which version is shown now (polite; a quick run of switches keeps only
      // the newest, through the shared key).
      const v = shown ? versionOf(reply.versions, shown) : null;
      if (v) announce(`Showing ${versionName(v).toLowerCase()}.`, { key: 'chat-version' });
      else if (dir === 0) announce('The earlier reply is shown again.', { key: 'chat-version' });
      if (dir === 0) {
        // "Show the earlier reply" (a version after the end): focus goes to the reply shown.
        const back = reply.chat.messages?.[i + 1]?.id;
        if (hadFocus && back) view.ensure(back)?.querySelector('.msg-actions button:not([hidden])')?.focus({ preventScroll: true });
      } else if (hadFocus && shown) {
        const el = view.ensure(shown);
        const arrow = el?.querySelector(`.msg-versions [data-dir="${dir}"]:not(:disabled)`)
          ?? el?.querySelector('.msg-versions button:not(:disabled)');
        arrow?.focus({ preventScroll: true });
      }
    }
    ctx.refreshList(); // the message count may have changed (the place in the list does not)
  }

  return {
    busyIds, drawTurn, schedule, endTurn, send, editMessage, regenerate, stop, replyRunning,
    watchBusy, stopWatching, switchVersion, showBranch, approvePlan, approvingPlan,
  };
}
