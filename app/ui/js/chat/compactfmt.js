// S5 (D15): manual compaction ("Summarise older messages…") as the page shows it. A summary is
// derived context stored under the chat's additive `summaries` key: { id, firstId, lastId, ids,
// text, model, createdAt, chars }. The original messages are never changed; requests send the
// summary in place of the messages it covers, and Undo removes it. These rules mirror
// app/src-tauri/src/chat/context.rs (`active`, `covered_range`). Pure: runs under `node --test`.

import { isRemoteId } from './chatfmt.js';

/** A stored summary entry, or null when it is not well formed (kept on disk, never applied). */
function wellFormed(s) {
  if (!s || typeof s !== 'object' || typeof s.id !== 'string' || typeof s.text !== 'string') return null;
  if (!Array.isArray(s.ids) || !s.ids.length || !s.ids.every((x) => typeof x === 'string')) return null;
  return s;
}

/**
 * The summaries applied now, sorted: [{ summary, first, last }] (message indexes). A summary
 * applies only while its messages are still there, in order and next to each other, and it
 * overlaps no earlier one; otherwise the originals are sent (as the core does).
 */
export function activeSummaries(chat) {
  const messages = Array.isArray(chat?.messages) ? chat.messages : [];
  const out = [];
  for (const raw of Array.isArray(chat?.summaries) ? chat.summaries : []) {
    const summary = wellFormed(raw);
    if (!summary) continue;
    const first = messages.findIndex((m) => m?.id === summary.ids[0]);
    if (first < 0) continue;
    const last = first + summary.ids.length - 1;
    const inOrder = last < messages.length && summary.ids.every((id, k) => messages[first + k]?.id === id);
    const overlaps = out.some((a) => first <= a.last && a.first <= last);
    if (inOrder && !overlaps) out.push({ summary, first, last });
  }
  return out.sort((a, b) => a.first - b.first);
}

const covered = (active, i) => active.some((a) => a.first <= i && i <= a.last);

/** "3. You: how do I…" for a select option. */
export function messageLabel(m, i) {
  const who = m?.fromWorkflow ? 'Workflow' : m?.role === 'user' ? 'You' : 'Model';
  const raw = String(m?.content ?? '').replace(/\s+/g, ' ').trim();
  const files = m?.attachments?.length ? ` [${m.attachments.length} file${m.attachments.length === 1 ? '' : 's'}]` : '';
  const text = raw ? (raw.length > 48 ? `${raw.slice(0, 47)}…` : raw) : '(no text)';
  return `${i + 1}. ${who}: ${text}${files}`;
}

/**
 * S18a: where the conversation sent now starts: the last question from the quick ask box, which
 * leaves out what came before it, else 0 (the core's `switch::quick_start`).
 */
export function quickStart(messages) {
  const at = (messages ?? []).map((m) => m?.role === 'user' && m.quickAsk === true).lastIndexOf(true);
  return Math.max(0, at);
}

/**
 * The messages a range may start and end at: { starts, ends }, each [{ index, id, label }].
 * Whole turns only: start at one of your messages, end at a reply; nothing summarised already,
 * nothing still pending, nothing from before the last quick ask.
 */
export function rangeChoices(messages, active) {
  const starts = [];
  const ends = [];
  const from = quickStart(messages);
  (messages ?? []).forEach((m, i) => {
    if (i < from || !m?.id || m.pending || covered(active, i)) return;
    const choice = { index: i, id: m.id, label: messageLabel(m, i) };
    if (m.role === 'user') starts.push(choice);
    else if (m.role === 'assistant') ends.push(choice);
  });
  return { starts, ends };
}

/**
 * The range offered first: from the oldest unsummarised question to the reply before the last
 * turn (the newest exchange stays as it is), or null when there is nothing to summarise.
 */
export function defaultRange(messages, active) {
  const { starts, ends } = rangeChoices(messages, active);
  if (!starts.length) return null;
  const first = starts[0].index;
  const lastUser = (messages ?? []).map((m) => m?.role).lastIndexOf('user');
  const fits = ends.filter((e) => e.index > first && !hasCoveredBetween(active, first, e.index));
  if (!fits.length) return null;
  const keepLast = fits.filter((e) => e.index < lastUser);
  return { first, last: (keepLast.length ? keepLast.at(-1) : fits[0]).index };
}

function hasCoveredBetween(active, first, last) {
  return active.some((a) => first <= a.last && a.first <= last);
}

/** Why `first..last` cannot be summarised (the core's wording), or null when it can. */
export function rangeProblem(messages, active, first, last) {
  const list = messages ?? [];
  if (!Number.isInteger(first) || !Number.isInteger(last) || !list[first] || !list[last]) return 'Pick the first and last message';
  if (first > last) return 'The first message must come before the last one';
  if (list[first].role !== 'user' || list[last].role !== 'assistant') {
    return 'A summary covers whole turns: start at one of your messages and end at a reply';
  }
  if (first < quickStart(list)) return 'Those messages are from before a quick ask, so they are not sent any more and need no summary. Pick later messages.';
  if (hasCoveredBetween(active, first, last)) return 'Some of these messages are already summarised. Undo that summary first.';
  return null;
}

/** "Messages 1–6 (6 messages)". */
export function rangeText(first, last) {
  const n = last - first + 1;
  return `Messages ${first + 1}–${last + 1} (${n} message${n === 1 ? '' : 's'})`;
}

/** The line above summarised messages in the chat. */
export function dividerText(a) {
  const n = a.last - a.first + 1;
  return `Summary of messages ${a.first + 1}–${a.last + 1} is sent instead of these ${n} messages. The originals are kept.`;
}

/** A stable key for the applied summaries, so the view only redraws its marks when they change. */
export function activeKey(active) {
  return active.map((a) => `${a.summary.id}:${a.first}:${a.last}`).join('|');
}

/** The first message of a new chat started from a summary (put in the box, never sent unseen). */
export function newChatDraft(text) {
  return `Here is a summary of an earlier chat, for context:\n\n${String(text ?? '').trim()}\n\n`;
}

/** The longest summary the core saves (context.rs MAX_SUMMARY_CHARS). */
export const MAX_SUMMARY_CHARS = 20000;

/**
 * H8: where a summary with `model` goes, from the model list as it is now. Only an exact
 * match counts. A model the list doesn't have (another computer that can't be reached now)
 * gets no destination, never this PC's. `destination` is what Rust checks before sending.
 */
export function summaryDestination(catalog, model) {
  const source = catalog?.reachable && model ? catalog.models?.find((m) => m.name === model) : null;
  if (!source) return null;
  if (source.remote) return { label: source.machine, destination: source.machine };
  if (isRemoteId(model)) return null;
  return { label: `${source.server ? 'your server' : 'Ollama'} on this computer`, destination: 'local' };
}
