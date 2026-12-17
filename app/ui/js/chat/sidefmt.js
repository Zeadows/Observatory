// Pure helpers for the side chat panel (chat/side.js), ported from LOCAL (public/js/side.js).
// No DOM; tested by tests/side.test.js.

/** LOCAL's note on what a side reply saw of the main chat, or null. */
export function sawMainText(saw) {
  if (!saw || !saw.total) return null;
  const left = Number(saw.leftOut) || 0;
  const seen = saw.included === saw.total ? `saw main chat (${saw.total} messages)`
    : saw.included ? `saw main chat (last ${saw.included} of ${saw.total} messages)`
      : left ? null : 'main chat too long to include';
  if (!left) return seen;
  const plural = left === 1 ? 'message' : 'messages';
  const why = saw.choose ? 'for another computer' : 'from before you started fresh';
  return [seen, `left out ${left} earlier ${plural} ${why}`].filter(Boolean).join(' · ');
}

/**
 * Review step 1: Side Chat left main-chat messages out because the main chat has no choice
 * for this computer yet. What the choice dialog needs (`{ chatId, model, ask }`), or null.
 */
export function sideHistoryAsk(reply) {
  const through = reply?.sawMainChat?.choose;
  if (typeof through !== 'string' || !reply.mainChatId || !reply.sideModel) return null;
  const origin = reply.destination ?? '';
  let host = 'the other computer';
  try { if (origin) host = new URL(origin).host; } catch { /* keep the plain name */ }
  const address = typeof reply.sawMainChat.chooseAddress === 'string' ? reply.sawMainChat.chooseAddress : null;
  return { chatId: reply.mainChatId, model: reply.sideModel, ask: { through, origin, host, address } };
}

/** The small line under a finished side reply. */
export function sideMeta(reply) {
  return [reply.destination ? 'Sent to ' + reply.destination : null, sawMainText(reply.sawMainChat), reply.stopped ? 'stopped' : null].filter(Boolean).join(' · ');
}

/**
 * What the core is sent: the side conversation so far, without the reply being written and
 * without empty replies (stopped before a word, or failed). LOCAL's `send` does the same.
 */
export function sideHistory(messages, live = null) {
  return messages
    .filter((m) => m !== live && !(m.role === 'assistant' && !m.content))
    .map((m) => ({ role: m.role, content: m.content }));
}

/**
 * Applies one stream event to the reply being written. Returns true when the panel should be
 * drawn again. Events: `start`, the main chat's turn events (`text_delta`, ...), then `done`.
 */
export function applySideEvent(reply, ev) {
  switch (ev?.type) {
    case 'start':
      reply.model = ev.model;
      reply.destination = ev.destination ?? null;
      reply.sawMainChat = ev.sawMainChat ?? null;
      return false;
    case 'text_delta':
      reply.content += ev.text ?? '';
      return true;
    case 'reasoning_delta':
      reply.thinking = true;
      return !reply.content;
    case 'done':
      Object.assign(reply, ev.message ?? {});
      reply.live = false;
      return true;
    default:
      return false;
  }
}

/**
 * H7: the machine a Side Chat destination is, for remembered sharing and for which side
 * messages go: this PC, or another computer's address and connection. A connection turned
 * off and on again is a different machine.
 */
export function sideMachineKey(target) {
  if (!target) return null;
  if (!target.remote) return 'local';
  return `remote:${target.origin}#${target.connection ?? ''}`;
}
