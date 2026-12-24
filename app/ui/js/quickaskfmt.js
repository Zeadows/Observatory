// S18a: what the quick ask box decides and says, without the DOM (js/quickask.js draws it).
// Pure: runs under `node --test`.

import { liveStatusText } from './chat/stream.js';
import { isSendKey } from './settings/interfacefmt.js';

/** A finished answer stays for follow-ups this long after the box was left. */
export const KEEP_MS = 2 * 60_000;

/** This PC's date as the core takes it: "2026-12-24". */
export function localDay(now = new Date()) {
  const two = (n) => String(n).padStart(2, '0');
  return `${now.getFullYear()}-${two(now.getMonth() + 1)}-${two(now.getDate())}`;
}

/** The model to show: the one chosen in the box while it is offered, else the core's choice. */
export function pickModel(offer, chosen) {
  const models = Array.isArray(offer?.models) ? offer.models : [];
  return models.some((m) => m.name === chosen) ? chosen : offer?.model ?? '';
}

const PAUSED = ['active', 'unloaded', 'unload_failed'];

/** Before asking: Game mode is on, so an answer has to wait. '' when it doesn't. */
export function gameNote(gameMode) {
  if (!PAUSED.includes(gameMode?.status)) return '';
  const why = gameMode.status === 'unloaded' ? ', and Ollama’s models are unloaded' : '';
  return `Game mode is active${why}. Your question is saved and answered after the game.`;
}

/** The line under a question whose answer has no text yet. */
export function waitText(turn, { stopping = false } = {}) {
  if (!stopping && turn?.gamePaused) {
    return 'Waiting for the game to end before using a model. Your question is saved.';
  }
  if (!stopping && turn?.phase === 'reasoning' && !turn.notice) return 'Thinking';
  return liveStatusText(turn, { stopping });
}

/** The key hint at the bottom: [[keys, words], ...]. */
export function keyHints({ running = false, thread = false, sendKey = 'enter' } = {}) {
  const send = sendKey === 'ctrl-enter' ? 'Ctrl+Enter' : 'Enter';
  if (running) return [['Esc', 'hides this, the answer goes on']];
  if (thread) return [[send, 'follows up'], ['Ctrl+N', 'new question'], ['Esc', 'closes']];
  return [[send, 'asks'], ['Esc', 'closes']];
}

/** What a key press does: 'hide', 'new', 'send' or null (nothing of ours). */
export function keyAction(e, { sendKey = 'enter', inInput = true } = {}) {
  if (e.isComposing) return null; // an input method is still composing text
  if (e.key === 'Escape') return 'hide';
  if (e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey && String(e.key).toLowerCase() === 'n') return 'new';
  return inInput && isSendKey(e, sendKey) ? 'send' : null;
}

/**
 * Whether the box starts empty when it is shown again: only after an answer that was on the
 * screen before the box was left, some time ago. A running or unseen answer is always there.
 */
export function startsAfresh({ running, finishedAt, leftAt, now }) {
  if (running || !finishedAt || !leftAt || finishedAt > leftAt) return false;
  return now - leftAt > KEEP_MS;
}

/** What happened to a finished answer, or '' when it is complete. */
export function endText(turn) {
  if (turn.saveError) return `Not saved: ${turn.saveError}`;
  const message = turn.saved ?? {};
  const error = message.error ?? turn.error;
  if (error) return error;
  if (message.stopped || turn.reason === 'cancelled') {
    return (message.content ?? turn.content) ? 'Stopped.' : 'Stopped before it wrote anything.';
  }
  if (!(message.content ?? turn.content)) return 'The model gave no answer. Ask again, or choose another model.';
  return '';
}
