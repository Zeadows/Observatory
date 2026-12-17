// The Chat page's empty state (pages/chat.js is the coordinator), built once. Chat mode and
// Developer mode each have their own icon, words and starter questions (Developer's are named
// after the allowed folders); the parts are rewritten only when the mode or the folders change.
// S12a: a new chat is a centred start screen: the heading above the message box and the starter
// suggestions (local text; a click only fills the message box) under it, in #chat-starters.

import { devState, devSuggestions } from './toolfmt.js';
import { toolIcon } from './toolchips.js';
import { chatIcon } from './view.js';

const NEEDS_MODEL = 'Install a model first (see the message above)';
const NEEDS_OLLAMA = 'Ollama is not running, so nothing can be sent yet';
const SUGGESTIONS = [
  'Explain how a rainbow forms, simply',
  'Help me write a short, friendly email',
  'Give me three ideas for a weekend project',
];

export function startEmptyState(ctx) {
  const { inputEl, startersEl } = ctx.dom;
  const { state, settings } = ctx;

  let emptyEl = null;
  const emptyParts = { mark: null, h: null, p: null, chips: null, key: null };

  function suggestionChip(text) {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'suggestion';
    b.textContent = text;
    b.addEventListener('click', () => {
      if (b.getAttribute('aria-disabled') === 'true') return;
      inputEl.value = text;
      ctx.autosize();
      ctx.renderComposer();
      inputEl.focus();
    });
    return b;
  }

  /** Why starter questions can't be used now (nothing could be sent), or null. */
  function chipBlocker() {
    if (state.models.reachable === false) return NEEDS_OLLAMA;
    if (state.models.reachable && !state.models.models.length) return NEEDS_MODEL;
    return null;
  }

  function emptyState() {
    if (!emptyEl) {
      emptyEl = document.createElement('div');
      emptyEl.className = 'chat-empty';
      emptyParts.mark = document.createElement('div');
      emptyParts.mark.className = 'chat-empty-mark';
      emptyParts.h = document.createElement('h2');
      emptyParts.p = document.createElement('p');
      emptyParts.chips = startersEl;
      emptyParts.chips.classList.add('suggestions');
      emptyEl.append(emptyParts.mark, emptyParts.h, emptyParts.p);
    }
    syncEmpty();
    return emptyEl;
  }

  function syncEmpty() {
    if (!emptyEl) return;
    // The core's answer only (devState, review 07 G10): Developer wording when a reply would
    // look things up, or when no folder has been added yet. Every folder refused, or a model
    // that can't use tools, reads as Chat; the bar above the message box says why.
    const model = state.selectedModel ? ctx.details?.get(state.selectedModel) ?? null : null;
    const st = devState(ctx.devBar?.chatSettings() ?? settings.current, model); // the chat's profile (S2b)
    const dev = st.developer && !st.noTools && (st.folders.length > 0 || st.refused === 0);
    const folders = dev ? st.folders : [];
    const key = dev ? `dev\n${folders.join('\n')}` : 'chat';
    if (emptyParts.key !== key) {
      emptyParts.key = key;
      emptyEl.classList.toggle('is-dev', dev);
      emptyParts.mark.replaceChildren(dev ? toolIcon('code', 'lg') : chatIcon('chat', 'lg'));
      emptyParts.h.textContent = dev ? 'What should I look up?' : 'What can I help with?';
      const n = folders.length;
      emptyParts.p.textContent = !dev
        ? 'No workspace tools: the model sees this chat, your attachments, custom instructions and skills you turn on.'
        : n
          ? `Developer mode: the model can read the ${n === 1 ? 'folder' : `${n} folders`} above the message box. Coding profiles can also change files and ask first by default.`
          : 'Developer mode: add a folder above the message box so the model can read it. Coding profiles can also change files and ask first by default.';
      emptyParts.chips.replaceChildren(...(dev ? devSuggestions(folders) : SUGGESTIONS).map(suggestionChip));
    }
    const blocker = chipBlocker();
    for (const b of emptyParts.chips.children) {
      // aria-disabled rather than disabled, so the tooltip with the reason still shows.
      const off = String(Boolean(blocker));
      if (b.getAttribute('aria-disabled') !== off) b.setAttribute('aria-disabled', off);
      const title = blocker ?? 'Put this question in the message box';
      if (b.title !== title) b.title = title;
    }
  }

  return { emptyState, syncEmpty };
}
