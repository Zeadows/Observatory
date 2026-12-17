// The saved history choice for another computer, shown above the message box under the
// destination note: what this chat lets that computer see of its earlier messages, and "Ask
// next time", which deletes the choice for this chat and this connection only, so the next
// message there asks again. Shown only when the picked model is on another computer and Rust
// says a choice is saved for the connection in use now (the page can't tell connections apart).

import { errorText } from './chatfmt.js';
import { toast } from './dialog.js';
import { onHistoryChange, historyChanged } from './historychoice.js';

/** The host part of an origin, for short sentences ("192.168.1.20:11434"). */
export function hostOf(origin) {
  try { return new URL(origin).host || origin; } catch { return origin || 'the other computer'; }
}

/** "14:02", or "3 Dec, 14:02" when not today, in the page's en-GB style. Empty when unknown. */
export function shortTime(iso, now = new Date()) {
  const at = iso ? new Date(iso) : null;
  if (!at || Number.isNaN(at.getTime())) return '';
  const time = at.toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit' });
  if (at.toDateString() === now.toDateString()) return time;
  return `${at.toLocaleDateString('en-GB', { day: 'numeric', month: 'short' })}, ${time}`;
}

/** The line for a saved choice (`saved` from `chat_history_choice` 'saved'), or '' for none. */
export function savedHistoryText(saved, now = new Date()) {
  if (!saved || typeof saved !== 'object') return '';
  const host = hostOf(saved.origin);
  const upTo = shortTime(saved.throughAt, now);
  if (saved.choice === 'include') {
    return `Earlier messages go to ${host}: you chose to include them${upTo ? ` (up to ${upTo})` : ''}.`;
  }
  if (saved.choice === 'fresh') {
    return `Earlier messages stay off ${host}: you chose to start fresh${upTo ? ` after ${upTo}` : ''}.`;
  }
  return '';
}

/** The words after "Ask next time" succeeds. */
export const askAgainText = (origin) =>
  `This chat will ask again before sending earlier messages to ${hostOf(origin)}.`;

/**
 * ctx: { api, el (the line), textEl, button, chat() → the open chat's id or null, model() → the
 * picked model id, version() → anything that changes when the chat's messages or running reply
 * change, afterForget() → where focus goes once the line is gone, notify (the toast) }. Returns
 * { sync(), stop() }: sync is cheap, so the composer can call it on every redraw; it asks Rust
 * only when the chat, model or version changed, or a choice changed (chooseHistory / undo).
 */
export function startHistoryNote({ api, el, textEl, button, chat, model, version, afterForget = () => {}, notify = toast }) {
  let key = null;
  let token = 0;
  let shown = null; // { chatId, model, saved } on screen
  let generation = 0;

  function hide() {
    shown = null;
    el.hidden = true;
  }

  async function load(chatId, modelId) {
    const mine = ++token;
    let saved = null;
    try {
      saved = (await api.historyChoice(chatId, modelId, 'saved', null, null))?.saved ?? null;
    } catch {
      saved = null; // the connection is off or changed: nothing to show for it
    }
    if (mine !== token) return;
    const text = savedHistoryText(saved);
    if (!text) return hide();
    shown = { chatId, model: modelId, saved };
    textEl.textContent = text;
    button.disabled = false;
    el.hidden = false;
  }

  function sync() {
    const chatId = chat();
    const modelId = model();
    const next = `${chatId}|${modelId}|${version()}|${generation}`;
    if (next === key) return;
    key = next;
    if (!chatId || !String(modelId ?? '').startsWith('@remote:')) {
      token++;
      return hide();
    }
    // Another chat or model: the old line goes at once, so it can't be pressed for the wrong one.
    if (shown && (shown.chatId !== chatId || shown.model !== modelId)) hide();
    load(chatId, modelId);
  }

  async function forget() {
    if (!shown || button.disabled) return;
    const { chatId, model: modelId, saved } = shown;
    button.disabled = true;
    try {
      const r = await api.historyChoice(chatId, modelId, 'forget', null, saved.address ?? null);
      notify(r?.forgotten === false ? `Nothing was saved for ${hostOf(saved.origin)}, so this chat already asks first.`
        : askAgainText(saved.origin));
      afterForget(); // the button goes away with the line, so focus doesn't fall to the page
    } catch (err) {
      notify(`The choice was not removed. ${errorText(err)}`, { kind: 'error' });
    }
    historyChanged(); // redraws from what Rust has now
  }

  button.addEventListener('click', forget);
  const stop = onHistoryChange(() => { generation++; sync(); });
  return { sync, stop };
}
