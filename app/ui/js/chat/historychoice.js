// Review step 1: the one flow that asks what a chat sends to another computer and saves the
// answer. Used by a reply that the core refused (turns.js), by Side Chat when it left main-chat
// messages out (side.js), and by "Summarise older messages…" (compact.js).

import { historyDialog } from './dialog.js';
import { errorText } from './chatfmt.js';

// The saved-choice line above the message box (historynote.js) redraws when a choice changes.
const listeners = new Set();
/** Calls `fn` whenever a choice is saved, put back or forgotten here. Returns the unsubscribe. */
export function onHistoryChange(fn) {
  listeners.add(fn);
  return () => listeners.delete(fn);
}
export function historyChanged() {
  for (const fn of listeners) fn();
}

/**
 * Asks about `ask` (from historyChoiceAsk, or `{ through, origin, host, address }`) for the chat
 * `chatId` and the computer behind `model`, and saves the answer. Resolves 'saved', null when
 * cancelled, or the text to show when saving failed. It shows nothing itself, so the caller
 * shows exactly one message.
 */
export async function chooseHistory(api, { chatId, model }, ask) {
  const choice = await historyDialog(ask);
  if (!choice) return null;
  try {
    await api.historyChoice(chatId, model, choice, ask.through, ask.address ?? null);
    historyChanged();
    return 'saved';
  } catch (err) {
    return `Your choice was not saved, so nothing was sent. ${errorText(err)}`;
  }
}

/**
 * F10: puts back the choice that `chooseHistory` replaced for `ask`, when the request it was
 * for then ended before anything was sent (for example Cancel on the files question). Resolves
 * the words to add to "Nothing was sent": what is kept now.
 */
export async function undoHistory(api, { chatId, model }, ask) {
  try {
    const r = await api.historyChoice(chatId, model, 'undo', ask.through, ask.address ?? null);
    historyChanged();
    // Rust says whether it put the earlier choice back (not for another connection, or twice).
    return r?.undone === false ? 'Your history choice is still saved.' : 'Your history choice was not kept.';
  } catch (err) {
    return `Your history choice is still saved: ${errorText(err)}`;
  }
}
