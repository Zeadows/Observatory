// Review step 1: the one flow that asks what a chat sends to another computer and saves the
// answer. Used by a reply that the core refused (turns.js), by Side Chat when it left main-chat
// messages out (side.js), and by "Summarise older messages…" (compact.js).

import { historyDialog } from './dialog.js';
import { errorText } from './chatfmt.js';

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
    return 'saved';
  } catch (err) {
    return `Your choice was not saved, so nothing was sent. ${errorText(err)}`;
  }
}
