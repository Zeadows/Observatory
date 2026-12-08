// The Chat page's message box (pages/chat.js is the coordinator): Send or Stop, the send key
// (Settings › Interface), Up to edit the last message, and attaching files with the button,
// paste or drag and drop (LOCAL's wiring; the tray itself is chat/attachments.js).

import { chatIcon } from './view.js';
import { isSendKey } from '../settings/interfacefmt.js';
import { sendKeyNow } from '../settings/interface.js';

export function startComposer(ctx) {
  const { formEl, inputEl, sendEl, mainEl, attachBtn, fileInput, dropEl } = ctx.dom;
  const { state, turns, waiting, tray } = ctx;

  function autosize() {
    inputEl.style.height = 'auto';
    inputEl.style.height = `${Math.min(inputEl.scrollHeight, 240)}px`;
  }

  function sendBlocker() {
    if (state.current && waiting.has(state.current)) return 'A reply is still being written in this chat';
    if (!state.models.reachable) return state.models.reachable === null ? 'Checking Ollama…' : 'Ollama is not running';
    if (!state.selectedModel) return 'Install a model first';
    if (tray.reading) return 'Wait until the attached files have been read';
    if (!inputEl.value.trim() && !tray.ready().length) return 'Type a message first';
    return null;
  }

  function renderComposer() {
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
    inputEl.placeholder = state.models.reachable === false ? 'Start Ollama to chat' : 'Message your local AI';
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
    dragDepth += 1;
    showDrop(true);
  });
  mainEl.addEventListener('dragover', (e) => {
    if (!dragHasFiles(e)) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = 'copy';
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
    tray.addFiles(Array.from(e.dataTransfer.files || []));
    inputEl.focus();
  });
  // A file dropped anywhere else must never open in the window (it would replace the app).
  window.addEventListener('dragover', (e) => { if (dragHasFiles(e)) e.preventDefault(); });
  window.addEventListener('drop', (e) => { if (dragHasFiles(e)) e.preventDefault(); });

  return { autosize, sendBlocker, renderComposer };
}
