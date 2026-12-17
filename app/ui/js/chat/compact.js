// The Chat page's manual compaction (S5, D15; pages/chat.js is the coordinator):
// "Summarise older messages…" (pick a range of whole turns, the same model writes a summary,
// you read and edit it, then save it) and "Start a new chat with a summary" (the edited summary
// goes into a new chat's message box, to send yourself). A saved summary is derived context:
// the original messages stay in the chat, untouched; requests send the summary in their place;
// Undo removes it so the originals are sent again. Also the overflow error's actions.

import { previewShell } from './toolchips.js';
import { toast, confirmDialog } from './dialog.js';
import { modelDisplayName, errorText, historyChoiceAsk } from './chatfmt.js';
import { chooseHistory } from './historychoice.js';
import {
  rangeChoices, defaultRange, rangeProblem, rangeText, newChatDraft, MAX_SUMMARY_CHARS, summaryDestination,
} from './compactfmt.js';
import { el, setText, setHidden } from '../dom.js';

export function startCompaction(ctx) {
  const { inputEl } = ctx.dom;
  const { api, state, turns, waiting } = ctx;

  /** The range offered first for `view`, or null when nothing can be summarised. */
  const compactRange = (view) => (view?.chat?.id
    ? defaultRange(view.chat.messages.filter((m) => !m.pending), view.activeSummaries)
    : null);

  const runningNow = new Set();
  const compactingNow = (view = state.current) => runningNow.has(view);

  async function compactNow(view) {
    if (!view?.chat.id || view.readOnly || turns.has(view) || waiting.has(view) || ctx.approvingPlan(view)) return;
    if (compactingNow(view)) {
      try {
        const stopped = await api.stop(view.chat.id);
        if (!stopped && compactingNow(view)) {
          toast('Stop missed the compaction. Try again if it is still running.');
        }
      } catch (err) {
        toast(errorText(err), { kind: 'error' });
      }
      return;
    }
    runningNow.add(view);
    ctx.renderMeter();
    ctx.renderComposer();
    try {
      const result = await api.compactNow(view.chat.id, state.selectedModel);
      view.setSummaries(result.summaries ?? []);
      toast('Older messages compacted. Use Undo on the summary to restore them.');
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    } finally {
      runningNow.delete(view);
      ctx.refreshEstimate();
      ctx.renderMeter();
      ctx.renderComposer();
    }
  }

  function select(label, choices, value) {
    const wrap = el('label', 'compact-field');
    wrap.append(el('span', 'compact-label', label));
    const s = el('select', 'set-select');
    for (const c of choices) {
      const o = el('option', null, c.label);
      o.value = String(c.index);
      s.append(o);
    }
    s.value = String(value);
    wrap.append(s);
    return { wrap, select: s };
  }

  /**
   * Opens the dialog. `mode`: 'summarise' (save it as derived context) or 'newChat' (put it
   * in a new chat's message box).
   */
  function openCompact(view, mode = 'summarise') {
    if (!view?.chat?.id) {
      toast('Send a message first: there is nothing to summarise yet.');
      return;
    }
    if (view.readOnly) {
      toast(view.readOnly, { kind: 'error' });
      return;
    }
    if (turns.has(view) || waiting.has(view) || compactingNow(view)) {
      toast('Wait until the reply is finished, then summarise.', { kind: 'error' });
      return;
    }
    // H8: the dialog names the computer the model list has for this model right now. A model
    // on another computer that can't be reached is never shown as this PC.
    const target = summaryDestination(state.models, state.selectedModel);
    if (!target) {
      toast(ctx.sendBlocker() ?? 'Choose an available model before summarising.', { kind: 'error' });
      return;
    }
    const messages = view.chat.messages.filter((m) => !m.pending);
    const active = view.activeSummaries;
    const def = defaultRange(messages, active);
    if (!def) {
      toast('There is nothing to summarise yet: a summary covers whole turns, from one of your messages to a reply, that are not summarised already.');
      return;
    }
    const chatId = view.chat.id;
    const model = state.selectedModel;
    const { starts, ends } = rangeChoices(messages, active);
    const newChat = mode === 'newChat';
    const { dlg, body, close } = previewShell(
      newChat ? 'Start a new chat with a summary' : 'Summarise older messages',
      newChat
        ? 'The model summarises the messages you pick. You can edit it; it then goes into a new chat’s message box for you to send.'
        : 'The model summarises the messages you pick. You can edit it before saving. The originals stay in this chat; the summary is sent in their place, and Undo brings them back.',
      { className: 'compact-dialog' },
    );
    const fields = el('div', 'compact-fields');
    // A new chat usually starts from everything so far; summarising keeps the newest turn.
    const whole = ends.filter((e) => !rangeProblem(messages, active, def.first, e.index)).at(-1);
    const from = select('From', starts, def.first);
    const to = select('To', ends, newChat && whole ? whole.index : def.last);
    fields.append(from.wrap, to.wrap);
    const range = el('p', 'sent-sub num');
    range.setAttribute('role', 'status');
    const who = el('p', 'sent-sub', 'The selected messages will be sent to ' + target.label + '.');
    const status = el('p', 'sent-sub compact-status');
    status.setAttribute('role', 'status');
    status.hidden = true;
    const problem = el('p', 'set-note set-note-warn compact-error');
    problem.setAttribute('role', 'alert');
    problem.hidden = true;
    const textWrap = el('label', 'compact-field compact-text');
    textWrap.append(el('span', 'compact-label', 'Summary (you can edit it)'));
    const ta = el('textarea', 'set-textarea compact-textarea');
    ta.rows = 10;
    ta.maxLength = MAX_SUMMARY_CHARS;
    ta.setAttribute('aria-label', 'Summary');
    const count = el('span', 'compact-count num');
    textWrap.append(ta, count);
    textWrap.hidden = true;
    const asked = el('details', 'sent-details');
    asked.hidden = true;
    asked.append(el('summary', null, 'What the model was asked'));
    const askedText = el('pre', 'preview-text sent-pre');
    askedText.tabIndex = 0;
    asked.append(askedText);

    const actions = el('div', 'dialog-actions');
    const cancel = el('button', 'btn', 'Cancel');
    cancel.type = 'button';
    const write = el('button', 'btn btn-primary', 'Write summary');
    write.type = 'button';
    const save = el('button', 'btn btn-primary', newChat ? 'Put it in a new chat' : 'Save summary');
    save.type = 'button';
    save.hidden = true;
    actions.append(cancel, write, save);
    body.append(fields, range, who, status, problem, textWrap, asked, actions);

    let running = false;
    let written = null; // the core's summarise answer for the range shown

    const picked = () => ({ first: Number(from.select.value), last: Number(to.select.value) });
    function sync() {
      const { first, last } = picked();
      const why = rangeProblem(messages, active, first, last);
      setText(range, why ?? rangeText(first, last));
      range.classList.toggle('is-warn', Boolean(why));
      write.disabled = running || Boolean(why);
      from.select.disabled = running;
      to.select.disabled = running;
      const stale = written && (written.firstIndex !== first || written.lastIndex !== last);
      setText(write, running ? 'Writing…' : written ? 'Write again' : 'Write summary');
      // Once there is a summary to review, saving it is the main action.
      write.classList.toggle('btn-primary', !written || Boolean(stale));
      setHidden(who, Boolean(written));
      setHidden(save, !written || Boolean(stale));
      save.disabled = running || !ta.value.trim() || Boolean(why);
      setText(count, `${ta.value.length.toLocaleString('en-GB')} / ${MAX_SUMMARY_CHARS.toLocaleString('en-GB')} characters`);
      setText(cancel, running ? 'Stop' : 'Cancel');
    }
    const showProblem = (text) => {
      setHidden(problem, !text);
      setText(problem, text ?? '');
    };

    async function runWrite({ asked = false } = {}) {
      const { first, last } = picked();
      if (rangeProblem(messages, active, first, last)) return;
      running = true;
      showProblem(null);
      setHidden(status, false);
      setText(status, 'The model is writing the summary… This can take a while for long chats.');
      sync();
      try {
        // Rust refuses if the model now resolves to a different computer than the one named.
        written = await api.summarise({ chatId, firstId: messages[first].id, lastId: messages[last].id, model, destination: target.destination });
        if (!dlg.open) return;
        ta.value = written.text ?? '';
        setHidden(textWrap, false);
        setText(askedText, written.instructions ?? '');
        setHidden(asked, !written.instructions);
        const counts = [];
        if (typeof written.promptTokens === 'number') counts.push(`read ${written.promptTokens.toLocaleString('en-GB')} tokens`);
        if (typeof written.outputTokens === 'number') counts.push(`wrote ${written.outputTokens.toLocaleString('en-GB')}`);
        setText(status, `Written by ${modelDisplayName(written.model ?? model)}${counts.length ? ` (${counts.join(', ')})` : ''}. Read it, edit it if needed, then ${newChat ? 'put it in a new chat' : 'save it'}.`);
        if (written.destination) setText(who, 'Sent to ' + written.destination + '.');
        if (written.truncatedReply) showProblem('The model stopped at its length limit, so the summary may end early. Edit it, or write it again.');
        ta.focus();
      } catch (err) {
        if (!dlg.open) return;
        setHidden(status, true);
        // Review step 1: earlier messages were for another computer. Ask once, as a reply
        // would, and write again with the answer.
        const ask = historyChoiceAsk(err);
        if (ask && !asked) {
          running = false;
          sync();
          const result = await chooseHistory(api, { chatId, model }, ask);
          if (!dlg.open) return;
          if (result === 'saved') {
            await runWrite({ asked: true });
            return;
          }
          showProblem(result ?? `Nothing was sent to ${ask.host}.`);
          return;
        }
        showProblem(ask ? `Nothing was sent to ${ask.host}.` : errorText(err));
      } finally {
        running = false;
        if (dlg.open) sync();
      }
    }

    async function runSave() {
      const text = ta.value.trim();
      if (!text || !written) return;
      if (newChat) {
        dlg.close();
        ctx.newChat();
        // The core titles the new chat after this one, never after the summary.
        state.current.chat.continuedFrom = chatId;
        inputEl.value = newChatDraft(text);
        ctx.autosize();
        ctx.renderComposer();
        inputEl.focus();
        inputEl.setSelectionRange(inputEl.value.length, inputEl.value.length);
        toast('The summary is in the message box of a new chat. Add your question and send it.');
        return;
      }
      save.disabled = true;
      try {
        const reply = await api.summarySave({ chatId, firstId: written.firstId, lastId: written.lastId, text, model: written.model ?? model });
        view.setSummaries(reply?.summaries ?? []);
        ctx.refreshEstimate();
        ctx.renderMeter();
        dlg.close();
        toast(`Summary saved: ${rangeText(written.firstIndex, written.lastIndex).toLowerCase()} are no longer sent. The originals are kept; Undo brings them back.`, { timeout: 7000 });
      } catch (err) {
        showProblem(errorText(err));
        sync();
      }
    }

    from.select.addEventListener('change', sync);
    to.select.addEventListener('change', sync);
    ta.addEventListener('input', sync);
    write.addEventListener('click', () => runWrite());
    save.addEventListener('click', runSave);
    cancel.addEventListener('click', () => {
      if (running) api.stop(chatId).catch(() => {});
      else dlg.close();
    });
    // Closing the dialog while it writes stops the summary (the chat is busy until then).
    dlg.addEventListener('close', () => { if (running) api.stop(chatId).catch(() => {}); });
    sync();
    dlg.showModal();
    write.focus();
    close.title = 'Close (stops a summary being written)';
  }

  /** Shows a saved summary's text. `text` overrides the one in `a.summary` (the meter's list). */
  function summaryView(view, a, text) {
    const { dlg, body, close } = previewShell(
      `Summary of messages ${a.first + 1}–${a.last + 1}`,
      `Sent in place of these messages${a.summary.model ? `; written by ${modelDisplayName(a.summary.model)}` : ''}. The originals are kept in the chat.`,
      { className: 'compact-dialog' },
    );
    const pre = el('pre', 'preview-text sent-pre', text ?? a.summary.text ?? '');
    pre.tabIndex = 0;
    const actions = el('div', 'dialog-actions');
    const undo = el('button', 'btn', 'Undo: send the originals again');
    undo.type = 'button';
    undo.disabled = Boolean(view.readOnly || turns.has(view));
    undo.addEventListener('click', () => {
      dlg.close();
      summaryUndo(view, a);
    });
    actions.append(undo);
    body.append(pre, actions);
    dlg.showModal();
    close.focus();
  }

  /** Undo: removes the summary (after asking), so the original messages are sent again. */
  async function summaryUndo(view, a) {
    if (!view?.chat?.id || view.readOnly || turns.has(view) || waiting.has(view) || compactingNow(view)) return;
    const ok = await confirmDialog({
      title: 'Send the original messages again?',
      message: `The summary of messages ${a.first + 1}–${a.last + 1} is removed and its text is deleted. `
        + 'The original messages were never changed and are sent again from the next message on, '
        + 'except any this chat leaves out for another computer.',
      confirmLabel: 'Remove summary',
    });
    if (!ok) return;
    try {
      const reply = await api.summaryRemove(view.chat.id, a.summary.id);
      view.setSummaries(reply?.summaries ?? []);
      ctx.refreshEstimate();
      ctx.renderMeter();
      toast('Summary removed: the original messages are sent again.');
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
  }

  /** Settings › Generation › Context window for the chat's model (shows the memory fit check). */
  function openContextSetting() {
    window.dispatchEvent(new CustomEvent('observatory:open-setting', {
      detail: { key: 'num_ctx', model: state.selectedModel ?? null },
    }));
  }

  /** The overflow error's buttons (view.js OVERFLOW_ACTIONS). */
  function overflowAction(view, id) {
    if (id === 'summarise') openCompact(view, 'summarise');
    else if (id === 'newChat') openCompact(view, 'newChat');
    else if (id === 'context') openContextSetting();
  }

  return { compactNow, compactingNow, openCompact, compactRange, summaryView, summaryUndo, openContextSetting, overflowAction };
}
