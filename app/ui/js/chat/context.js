// The context meter's rules, ported from LOCAL's public/js/context.js: how much of the model's
// memory a chat uses, from Ollama's real counts (prompt tokens + output tokens of the last
// reply) against the context limit that reply ran in. Amber from 60 %, red from 85 %, and from
// 75 % a banner suggests a new chat. Pure functions only, so they run under `node --test`.

export const AMBER_PCT = 60;
export const RED_PCT = 85;
export const BANNER_PCT = 75;

const finite = (v) => typeof v === 'number' && Number.isFinite(v);

/** Assistant replies with counted tokens, oldest first. */
export function countedReplies(messages) {
  return (messages ?? []).filter((m) => m?.role === 'assistant' && m.stats && finite(m.stats.promptTokens));
}

/**
 * { used, limit, pct, last }. `limit` is the window the last reply ran in, else
 * `fallbackLimit` (the model's own setting); `pct` is null when the limit is unknown.
 */
export function contextUsage(messages, fallbackLimit = null) {
  const last = countedReplies(messages).at(-1) ?? null;
  const limit = (finite(last?.stats.contextLimit) && last.stats.contextLimit > 0 ? last.stats.contextLimit : null)
    ?? (finite(fallbackLimit) && fallbackLimit > 0 ? fallbackLimit : null);
  if (!last) return { used: 0, limit, pct: 0, last: null };
  const used = (last.stats.promptTokens || 0) + (last.stats.outputTokens || 0);
  return { used, limit, pct: limit ? Math.min(100, Math.round((used / limit) * 100)) : null, last };
}

/** 'ok' | 'amber' | 'red' | 'unknown'. */
export function contextLevel(pct) {
  if (pct === null || pct === undefined) return 'unknown';
  if (pct >= RED_PCT) return 'red';
  if (pct >= AMBER_PCT) return 'amber';
  return 'ok';
}

/** 950 → "950", 1234 → "1.2k", 8192 → "8.2k", 40960 → "41k". */
export function shortTokens(n) {
  if (!finite(n)) return '—';
  if (n >= 10000) return `${(n / 1000).toFixed(0)}k`;
  if (n >= 1000) return `${(n / 1000).toFixed(1)}k`;
  return String(n);
}

const full = (n) => (finite(n) ? n.toLocaleString('en-GB') : '—');

/** The last complete count for this model and the summaries currently in use. */
export function measuredContext(messages, model, summaries, fallbackLimit = null, fallbackSource = null) {
  const last = messages.findLast((m) => m?.role === 'assistant');
  if (!last || last.model !== model || !finite(last.stats?.promptTokens)
    || last.stats.promptTokens <= 0 || !finite(last.stats?.outputTokens)) return null;
  const recorded = last.request?.summaries;
  const sent = Array.isArray(recorded) ? recorded.map((s) => s?.id) : [];
  if (sent.length !== summaries.length || summaries.some((s, i) => s.summary.id !== sent[i])) return null;
  const source = last.request?.estimate?.source
    ?? (last.request?.options?.num_ctx > 0 ? 'option' : null)
    ?? (last.stats.contextLimit ? null : fallbackSource);
  return { ...contextUsage([last], last.request?.estimate?.effective ?? fallbackLimit), source };
}

/** `server`: the reply came from your own server, not Ollama. */
export function lastReplyLabel(u, server = false) {
  return `Last reply counts from ${server ? 'your server' : 'Ollama'}${u.source === 'default' ? ', with an estimated context limit' : ''}`;
}

/** The meter's short text: "6.7k / 8.2k", or "6.7k tokens" when the limit is unknown. */
export function meterText(u) {
  return u.limit ? `${shortTokens(u.used)} / ${u.source === 'default' ? '~' : ''}${shortTokens(u.limit)}` : `${shortTokens(u.used)} tokens`;
}

/** The meter's accessible name. */
export function meterLabel(u) {
  const pct = u.pct === null ? '' : ` (${u.pct}%)`;
  return `Context used: ${full(u.used)} of ${full(u.limit)} tokens${pct}. Click for details.`;
}

/**
 * S8a: whether the chat header shows the meter. Only when there is something to measure: an
 * estimate for the draft or chat (`estimate`), or real counts from a reply (`real.last`). A
 * known limit alone (a new, empty chat) shows nothing rather than "0 / 8.2k".
 */
export function meterShown(hasChat, estimate, real) {
  return Boolean(hasChat) && (Boolean(estimate) || Boolean(real?.last));
}

/** The 75 % banner, or null below it. `server`: the chat's model is on your own server. */
export function bannerText(u, server = false) {
  if (u.pct === null || u.pct < BANNER_PCT) return null;
  if (u.source === 'default') return `This chat uses about ${u.pct}% of the assumed context limit. Check the model’s context setting before sending more.`;
  if (server) return `This chat is using ${u.pct}% of the model's context. When it no longer fits, your server decides what happens; some cut the start of the chat. Starting a new chat keeps answers sharp.`;
  return `This chat is using ${u.pct}% of the model's context. Soon it will start forgetting the beginning. Starting a new chat keeps answers sharp.`;
}

/** The details dialog's figures (LOCAL's wording). */
export function contextDetails(u) {
  const limitSources = {
    option: 'request setting', model: 'model setting', loaded: 'loaded model', default: 'assumed default',
    server: 'reported by your server', setting: 'set in Settings › Model',
  };
  return {
    headline: u.limit
      ? `${full(u.used)} of ${full(u.limit)} tokens used (${u.pct}%)`
      : `${full(u.used)} tokens used (limit unknown)`,
    rows: [
      ['Context limit', u.limit
        ? `${full(u.limit)} tokens (${limitSources[u.source] ?? 'source unavailable'})`
        : 'unknown'],
      ['Last request', u.last
        ? `${full(u.last.stats.promptTokens)} tokens: your instructions, the whole chat so far and any attached files`
        : 'no replies yet'],
      ['Last reply', u.last ? `${full(u.last.stats.outputTokens)} tokens (including any reasoning)` : '-'],
      ['Colours', 'Amber from 60%, red from 85%. From 75% you’re offered a new chat.'],
    ],
  };
}

/** The last (up to) 8 replies as table rows: ["#n", sent, written, total]. */
export function growthRows(messages) {
  const all = countedReplies(messages);
  return all.slice(-8).map((m) => {
    const sent = m.stats.promptTokens || 0;
    const written = m.stats.outputTokens || 0;
    return [`#${all.indexOf(m) + 1}`, full(sent), full(written), full(sent + written)];
  });
}
