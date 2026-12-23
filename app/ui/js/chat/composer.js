// The Chat page's message box (pages/chat.js is the coordinator): Send or Stop, the send key
// (Settings › Interface), Up to edit the last message, and attaching files with the button,
// paste or drag and drop (LOCAL's wiring; the tray itself is chat/attachments.js).

import { selectedModelBlocker } from './chatfmt.js';
import { chatIcon } from './view.js';
import { isSendKey } from '../settings/interfacefmt.js';
import { sendKeyNow } from '../settings/interface.js';

/** S1a: the open chat was saved by a newer version of Observatory, so it takes no messages. */
export const READ_ONLY_SEND = 'This chat is read-only: it was saved by a newer version of Observatory, so nothing can be added to it here';
export const READ_ONLY_PLACEHOLDER = 'Read-only: this chat was saved by a newer version of Observatory';

export function startComposer(ctx) {
  const { formEl, inputEl, sendEl, mainEl, attachBtn, fileInput, dropEl } = ctx.dom;
  const { state, turns, waiting, tray } = ctx;
  const ATTACH_TITLE = attachBtn.title; // index.html's, restored when a chat is not read-only

  function autosize() {
    inputEl.style.height = 'auto';
    inputEl.style.height = `${Math.min(inputEl.scrollHeight, 240)}px`;
  }

  /** Why the open chat takes no messages at all (S1a: saved by a newer version), or null. */
  const readOnlyNow = () => (state.current?.readOnly ? READ_ONLY_SEND : null);

  function sendBlocker() {
    const readOnly = readOnlyNow();
    if (readOnly) return readOnly;
    if (ctx.compactingNow?.()) return 'Compacting older messages…';
    if (ctx.approvingPlan()) return 'Approving the plan…';
    if (state.current && waiting.has(state.current)) return 'A reply is still being written in this chat';
    const modelBlocker = selectedModelBlocker(state.models, state.selectedModel);
    if (modelBlocker) return modelBlocker;
    const knowledge = ctx.knowledge?.blocker(); // S16: never to another computer
    if (knowledge) return knowledge;
    if (tray.reading) return 'Wait until the attached files have been read';
    if (!inputEl.value.trim() && !tray.ready().length) return 'Type a message first';
    // S5: over 100% of the model's memory (estimate) until "Send anyway" (chat/meter.js).
    return ctx.estimateBlocker?.() ?? null;
  }

  function renderComposer() {
    ctx.knowledge?.sync(); // S16: the chip follows the chat and the model
    ctx.scheduleEstimate?.(); // S5: the meter follows the draft and its files (debounced)
    ctx.historyNote?.sync(); // the saved history choice follows the chat, model and replies
    const ctl = state.current && turns.get(state.current);
    const wait = state.current && waiting.get(state.current);
    const stopMode = Boolean(ctl || wait);
    sendEl.classList.toggle('is-stop', stopMode);
    const icon = stopMode ? 'stop' : 'send';
    if (sendEl.dataset.icon !== icon) {
      sendEl.dataset.icon = icon;
      sendEl.replaceChildren(chatIcon(icon, 'md'));
    }
    if (stopMode) {
      const stopping = (ctl || wait).stopping;
      sendEl.disabled = stopping;
      sendEl.setAttribute('aria-label', 'Stop');
      sendEl.title = stopping ? 'Stopping…' : 'Stop (Esc)';
    } else {
      const blocker = sendBlocker();
      sendEl.disabled = Boolean(blocker);
      sendEl.setAttribute('aria-label', 'Send');
      sendEl.title = blocker ?? 'Send (Enter)';
    }
    // A read-only chat switches the box off rather than letting a send fail; the banner above
    // the messages says why, and the placeholder and button titles repeat it.
    const readOnly = Boolean(readOnlyNow());
    const approving = ctx.approvingPlan();
    inputEl.disabled = readOnly || approving;
    attachBtn.disabled = readOnly || approving;
    attachBtn.title = readOnly ? READ_ONLY_SEND : approving ? 'Approving the plan…' : ATTACH_TITLE;
    formEl.classList.toggle('is-readonly', readOnly);
    if (readOnly) {
      inputEl.placeholder = READ_ONLY_PLACEHOLDER;
      return;
    }
    inputEl.placeholder = state.models.reachable === false ? 'Start Ollama to chat'
      : state.selectedModel?.startsWith('@remote:') ? 'Message the selected model' : 'Message your local AI';
  }

  formEl.addEventListener('submit', (e) => {
    e.preventDefault();
    if (ctx.replyRunning()) ctx.stop();
    else ctx.send();
  });
  inputEl.addEventListener('input', () => {
    autosize();
    renderComposer();
  });
  inputEl.addEventListener('keydown', (e) => {
    if (isSendKey(e, sendKeyNow())) {
      e.preventDefault();
      if (!ctx.replyRunning()) ctx.send();
    } else if (e.key === 'Enter' && e.ctrlKey && !e.isComposing) {
      // Ctrl+Enter while Enter sends: a new line, as Shift+Enter (a textarea ignores Ctrl+Enter).
      e.preventDefault();
      inputEl.setRangeText('\n', inputEl.selectionStart, inputEl.selectionEnd, 'end');
      inputEl.dispatchEvent(new Event('input', { bubbles: true }));
    } else if (e.key === 'ArrowUp' && !e.shiftKey && !e.ctrlKey && !e.altKey && !e.metaKey && !inputEl.value && state.current?.editLast()) {
      e.preventDefault(); // Up in an empty box: edit your last message
    }
  });

  // ---- attaching files: the button, paste and drag and drop ------------------------------

  attachBtn.append(chatIcon('clip', 'md'));
  attachBtn.addEventListener('click', () => fileInput.click());
  fileInput.addEventListener('change', () => {
    tray.addFiles(Array.from(fileInput.files || []));
    fileInput.value = '';
    inputEl.focus();
  });
  // Paste: files (screenshots, copied files) are attached; plain text pastes as normal.
  inputEl.addEventListener('paste', (e) => {
    const files = Array.from(e.clipboardData?.files || []);
    if (!files.length) return;
    e.preventDefault();
    tray.addFiles(files);
  });
  const dragHasFiles = (e) => Array.from(e.dataTransfer?.types || []).includes('Files');
  let dragDepth = 0;
  const showDrop = (on) => {
    if (dropEl.hidden !== !on) dropEl.hidden = !on;
  };
  mainEl.addEventListener('dragenter', (e) => {
    if (!dragHasFiles(e)) return;
    e.preventDefault();
    if (readOnlyNow() || ctx.approvingPlan()) return;
    dragDepth += 1;
    showDrop(true);
  });
  mainEl.addEventListener('dragover', (e) => {
    if (!dragHasFiles(e)) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = readOnlyNow() || ctx.approvingPlan() ? 'none' : 'copy';
  });
  mainEl.addEventListener('dragleave', (e) => {
    if (!dragHasFiles(e)) return;
    dragDepth = Math.max(0, dragDepth - 1);
    if (dragDepth === 0) showDrop(false);
  });
  mainEl.addEventListener('drop', (e) => {
    if (!dragHasFiles(e)) return;
    e.preventDefault();
    dragDepth = 0;
    showDrop(false);
    if (ctx.approvingPlan()) return;
    if (readOnlyNow()) return;
    tray.addFiles(Array.from(e.dataTransfer.files || []));
    inputEl.focus();
  });
  // A file dropped anywhere else must never open in the window (it would replace the app).
  window.addEventListener('dragover', (e) => { if (dragHasFiles(e)) e.preventDefault(); });
  window.addEventListener('drop', (e) => { if (dragHasFiles(e)) e.preventDefault(); });

  return { autosize, sendBlocker, renderComposer };
}
