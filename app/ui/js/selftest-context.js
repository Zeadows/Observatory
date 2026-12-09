// The chat self-test's S5 steps (context and inference reliability), page side; the core checks
// the report and the stored chats in app/src-tauri/src/diag/selftest_context.rs. Against the fake
// Ollama only, through the real UI:
//   1. retry: a question the fake first answers "503 busy" shows "Ollama is busy, retrying
//      (2 of 3)…" with Cancel, then the saved reply;
//   2. compaction round trip in that chat: "Summarise older messages…" from the context dialog,
//      write, edit, save (the summarised messages are marked), send a follow-up, then Undo;
//   3. overflow: a message far too long for the model is held back (over 100%), sent with
//      "Send anyway", refused by the fake as Ollama does, and shown with its three actions.

import { $ } from './dom.js';

const buttonByText = (root, text) => [...(root?.querySelectorAll('button') ?? [])]
  .find((b) => !b.hidden && !b.disabled && b.textContent.trim().startsWith(text));

/** Runs the steps; returns the `context` part of the report. `waitFor` and `open` are selftest.js's. */
export async function runContextSelftest({ mode, waitFor, open }) {
  const c = mode.context ?? {};
  const out = { retry: {}, compaction: {}, overflow: {} };
  let t0 = performance.now();
  const took = (part) => {
    const now = performance.now();
    part.ms = Math.round(now - t0);
    t0 = now;
  };
  try {
    await open('chat');
    const input = $('#chat-input');
    const send = $('#chat-send');
    const type = (text) => {
      input.focus();
      input.value = text;
      input.dispatchEvent(new Event('input', { bubbles: true }));
    };
    const stored = () => document.querySelectorAll('#chat-scroll .msg-assistant[data-stored="true"]:not(.is-live)').length;
    const idle = () => waitFor('the composer to be free', () => !send.classList.contains('is-stop'), 20000);
    const newChat = async () => {
      $('#chat-new').click();
      await waitFor('a new chat', () => $('#chat-title').textContent === 'New chat' && !document.querySelector('#chat-scroll .msg'));
    };

    // 1. Retry, visible, then the reply.
    await newChat();
    type(c.retryPrompt);
    await waitFor('the Send button to be ready', () => !send.disabled);
    send.click();
    const note = await waitFor('the retry notice', () => {
      const live = document.querySelector('#chat-scroll .is-live');
      const text = live?.querySelector('.live-note')?.textContent ?? '';
      return text.includes('retrying') && { text, cancel: live.querySelector('.live-cancel')?.hidden === false };
    });
    out.retry.notice = note.text;
    out.retry.cancelShown = note.cancel;
    await waitFor('the reply after the retry', () => stored() === 1, 20000);
    await idle();
    out.retry.saved = true;
    took(out.retry);

    // 2. Compaction round trip: summarise, review, edit, save, use it, undo.
    await waitFor('the context meter', () => !$('#chat-meter').hidden);
    $('#chat-meter').click();
    const ctxDialog = await waitFor('the context dialog', () => document.querySelector('dialog.context-dialog[open]'));
    const summarise = await waitFor('“Summarise older messages…”', () => buttonByText(ctxDialog, 'Summarise older messages'));
    summarise.click();
    const dlg = await waitFor('the summary dialog', () => document.querySelector('dialog.compact-dialog[open]'));
    (await waitFor('“Write summary”', () => buttonByText(dlg, 'Write summary'))).click();
    const ta = await waitFor('the written summary', () => {
      const t = dlg.querySelector('.compact-textarea');
      return t && !t.closest('label').hidden && t.value && t;
    }, 15000);
    out.compaction.written = ta.value;
    ta.value += c.summaryEdit;
    ta.dispatchEvent(new Event('input', { bubbles: true }));
    (await waitFor('“Save summary”', () => buttonByText(dlg, 'Save summary'))).click();
    const line = await waitFor('the summarised messages marked', () => document.querySelector('#chat-scroll .msg-summary-line'));
    out.compaction.divider = line.querySelector('.msg-summary-text')?.textContent ?? '';
    type(c.followupPrompt);
    await waitFor('the Send button to be ready', () => !send.disabled);
    send.click();
    await waitFor('the follow-up reply', () => stored() === 2, 20000);
    await idle();
    out.compaction.followupSaved = true;
    (await waitFor('Undo', () => buttonByText(document.querySelector('#chat-scroll .msg-summary-line'), 'Undo'))).click();
    const confirm = await waitFor('the Undo confirmation', () => buttonByText(document.querySelector('dialog[open]'), 'Remove summary'));
    confirm.click();
    await waitFor('the summary to be removed', () => !document.querySelector('#chat-scroll .msg-summary-line'));
    out.compaction.undone = true;
    took(out.compaction);

    // 3. Overflow: held back, sent anyway, refused, shown with its actions.
    await newChat();
    type(c.overflowText);
    const banner = $('#chat-context-banner');
    await waitFor('the over-100% banner', () => !banner.hidden && banner.dataset.level === 'over', 10000);
    out.overflow.banner = banner.textContent;
    out.overflow.blocked = send.disabled;
    (await waitFor('“Send anyway”', () => buttonByText(banner, 'Send anyway'))).click();
    const box = await waitFor('the overflow state', () => document.querySelector('#chat-scroll .msg-error.is-overflow'), 15000);
    out.overflow.error = box.querySelector('.msg-error-text > span')?.textContent ?? '';
    out.overflow.actions = [...box.querySelectorAll('.msg-error-actions button')].map((b) => b.textContent);
    await idle();
    took(out.overflow);
  } catch (err) {
    out.error = String(err?.message ?? err);
  }
  return out;
}
