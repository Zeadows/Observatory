// Pure helpers for the side chat panel (chat/side.js), ported from LOCAL (public/js/side.js).
// No DOM; tested by tests/side.test.js.

/** LOCAL's note on what a side reply saw of the main chat, or null. */
export function sawMainText(saw) {
  if (!saw || !saw.total) return null;
  if (saw.included === saw.total) return `saw main chat (${saw.total} messages)`;
  if (saw.included) return `saw main chat (last ${saw.included} of ${saw.total} messages)`;
  return 'main chat too long to include';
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
