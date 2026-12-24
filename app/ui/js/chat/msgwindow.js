// S6a: windowed message rendering for long chats (chat/view.js uses it). In a chat longer than
// WINDOW_MIN messages, only the messages near the visible part are fully drawn (Markdown,
// buttons, chips); the others are light placeholders ("stubs") of the same height, drawn in
// full when they come near the view and dropped again when they go far away. The browser's
// scroll anchoring keeps the view still when a placeholder's height turns out different.
//
// The functions here are pure (they run under `node --test`), except makeStub.

/** Chats with more messages than this are windowed; shorter ones are drawn in full, as before. */
export const WINDOW_MIN = 60;
/** Messages within this distance (px) of the visible part are drawn in full. */
export const MARGIN_PX = 1600;

const CHARS_PER_LINE = 90;
const LINE_PX = 24;

/** How many lines `text` takes, roughly (long lines wrap). */
function lines(text) {
  if (!text) return 0;
  let n = 0;
  for (const line of String(text).split('\n')) n += Math.max(1, Math.ceil(line.length / CHARS_PER_LINE));
  return n;
}

/** A first guess at a message's height (px) before it has been drawn. */
export function estimateHeight(msg) {
  if (!msg || typeof msg !== 'object') return 60;
  const actions = 30;
  if (msg.role === 'user') {
    const files = msg.attachments?.length ? 64 : 0;
    return Math.round(18 + lines(msg.content) * 22 + files + actions);
  }
  const reasoning = msg.thinking ? 32 : 0;
  const status = msg.error || msg.stopped || msg.interrupted ? 36 : 0;
  return Math.round(8 + reasoning + Math.max(1, lines(msg.content)) * LINE_PX + status + actions);
}

/**
 * Whether links after this message ask first (review 03 F15): a question with files attached,
 * or a reply that read files. Placeholders carry the same mark as the full message.
 */
export function readsFiles(msg) {
  return msg?.role === 'user' ? Boolean(msg.attachments?.length) : Boolean(msg?.lookups?.length || msg?.fromWorkflow);
}

/** S17: where a text that a workflow put into the chat came from, or '' for any other message. */
export function workflowOrigin(msg) {
  if (!msg?.fromWorkflow) return '';
  const name = String(msg.fromWorkflow.name ?? '').replace(/\s+/g, ' ').trim();
  return name ? `From the workflow “${name}”` : 'From a workflow';
}

/**
 * Where the drawn-in-full tail starts: the last rows whose heights add up to `px`.
 * `heights` lists every row's (measured or estimated) height.
 */
export function tailStart(heights, px) {
  let total = 0;
  let i = heights.length;
  while (i > 0 && total < px) total += heights[--i];
  return i;
}

/**
 * What a screen reader hears on a placeholder (it holds no text): which message it is and how to
 * load it. `position` is 1-based; null leaves it out.
 */
export function stubLabel(msg, position) {
  const who = msg?.fromWorkflow ? 'from a workflow' : msg?.role === 'user' ? 'from you' : 'from the assistant';
  const at = Number.isInteger(position) && position > 0 ? ` ${position}` : '';
  return `Message${at}, ${who}, not loaded yet. Move here to load it.`;
}

/**
 * The placeholder for `msg`: the same kind of row, its id, its height and its read-files mark.
 * It stays reachable by a screen reader (never hidden from it): it has a label and can take
 * focus (tabindex -1, so it adds no Tab stop); the view draws it in full when focused.
 */
export function makeStub(msg, height, position = null) {
  const el = document.createElement('article');
  el.className = `msg ${msg.role === 'user' ? 'msg-user' : 'msg-assistant'} is-stub`;
  if (msg.id) el.dataset.id = msg.id;
  if (readsFiles(msg)) el.dataset.readFiles = '1';
  el.setAttribute('aria-label', stubLabel(msg, position));
  el.tabIndex = -1;
  el.style.height = `${Math.max(1, Math.round(height))}px`;
  return el;
}
