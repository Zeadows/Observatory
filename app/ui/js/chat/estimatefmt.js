// S5 (D15): the pre-send estimate (`chat_estimate`) as the context meter, its banner, the send
// check and the context dialog show it. The estimate covers the whole next request (system
// prompt, skills, tool definitions, earlier messages with their summaries applied, attached
// files, the message being typed) plus a reply allowance, against the effective context (never
// the model's trained length). Pure: no DOM, so it runs under `node --test`.

import { shortTokens } from './context.js';

const finite = (v) => typeof v === 'number' && Number.isFinite(v);
const fmt = (n) => (finite(n) ? Math.round(n).toLocaleString('en-GB') : '?');

/** Where the effective context came from (provider.rs `ContextSource`). */
export const SOURCE_TEXT = {
  option: 'set for this model in Settings › Generation',
  model: 'the model’s own setting',
  loaded: 'what Ollama loaded the model with',
  default: 'assumed default',
  server: 'what your server reports',
  setting: 'the context length set in Settings › Model',
};

/** The parts of the request, in the order the dialog lists them (characters each). */
export const PART_LABELS = [
  ['system', 'System prompt, instructions and skills'],
  ['tools', 'Tool definitions'],
  ['history', 'Earlier messages'],
  ['summaries', 'Summaries sent instead of older messages'],
  ['attachments', 'Text of attached files'],
  ['draft', 'The message you are typing'],
  ['knowledge', 'Passages from your knowledge collections (at most)'],
];

/** The three ways out when a chat no longer fits (brief S5; also the overflow error box). */
export const OVERFLOW_ACTIONS = [
  { id: 'summarise', label: 'Summarise older messages…' },
  { id: 'newChat', label: 'Start a new chat with a summary' },
  { id: 'context', label: 'Increase context in Settings' },
];

/**
 * The meter's figures from a `chat_estimate` reply, or null when there is none:
 * { used, reserve, limit, trained, pct, level, source, method, perToken, summaries, excluded }.
 * `pct` counts the reply allowance too (what must fit); `level` is the core's 'ok' | 'warn' | 'over'.
 */
export function estimateUsage(reply) {
  const e = reply?.estimate;
  if (!e || !finite(e.tokens) || !finite(e.effective) || e.effective <= 0) return null;
  const reserve = finite(e.reserve) ? e.reserve : 0;
  return {
    used: e.tokens,
    canCompact: reply.canCompact === true,
    canAutoCompact: reply.canAutoCompact === true,
    reserve,
    limit: e.effective,
    trained: finite(e.trained) ? e.trained : null,
    pct: Math.round(((e.tokens + reserve) / e.effective) * 100),
    level: e.level === 'over' || e.level === 'warn' ? e.level : 'ok',
    source: e.source ?? null,
    method: e.method ?? null,
    perToken: finite(e.charsPerToken) && e.charsPerToken > 0 ? e.charsPerToken : 4,
    parts: e.parts && typeof e.parts === 'object' ? e.parts : {},
    summaries: Array.isArray(reply.summaries) ? reply.summaries : [],
    excluded: finite(reply.excluded) ? reply.excluded : 0,
    warnPct: finite(reply.warnPct) ? reply.warnPct : 85,
  };
}

/** The meter's colour: the core's level as the meter's 'ok' | 'amber' | 'red'. */
export function estimateMeterLevel(u) {
  return u.level === 'over' ? 'red' : u.level === 'warn' ? 'amber' : 'ok';
}

/** The meter's short text: "~1.2k / 4.1k" (an estimate, so marked with "~"). */
export function estimateMeterText(u) {
  return `~${shortTokens(u.used)} / ${shortTokens(u.limit)}`;
}

/** "(model supports up to 131,072)" when the trained length is known and larger. */
function supportsText(u) {
  return u.trained && u.trained > u.limit ? ` (model supports up to ${fmt(u.trained)})` : '';
}

/** The headline: "Context: 1,234 / 4,096 tokens (model supports up to 131,072)". */
export function estimateHeadline(u) {
  return `Context: ${fmt(u.used)} / ${fmt(u.limit)} tokens${supportsText(u)}`;
}

/** The meter's accessible name and tooltip. */
export function estimateLabel(u) {
  return `${estimateHeadline(u)}, estimate, plus ${fmt(u.reserve)} kept for the reply. Click for details.`;
}

/** How the estimate was made, in a few words. */
export function methodText(u) {
  return u.method === 'calibrated'
    ? `estimate, calibrated from the last reply (about ${u.perToken} characters per token)`
    : 'estimate (about 4 characters per token until a reply has been counted)';
}

/** The dialog's rows: [label, value]. */
export function estimateRows(u) {
  const rows = [
    ['Effective context', `${fmt(u.limit)} tokens: ${SOURCE_TEXT[u.source] ?? 'unknown source'}`],
  ];
  if (u.trained) rows.push(['Model supports up to', `${fmt(u.trained)} tokens (only used if you set the context that high)`]);
  rows.push(['Next request', `about ${fmt(u.used)} tokens, ${methodText(u)}`]);
  rows.push(['Kept for the reply', `${fmt(u.reserve)} tokens`]);
  for (const [key, label] of PART_LABELS) {
    const chars = u.parts[key];
    if (!finite(chars) || chars <= 0) continue;
    rows.push([label, `about ${fmt(Math.ceil(chars / u.perToken))} tokens (${fmt(chars)} characters)`]);
  }
  if (finite(u.parts.images) && u.parts.images > 0) {
    rows.push(['Pictures', `${fmt(u.parts.images)} (counted as about 768 tokens each)`]);
  }
  rows.push(['Summaries in use', u.summaries.length
    ? `${u.summaries.length}: ${u.excluded} older message${u.excluded === 1 ? ' is' : 's are'} not sent`
    : 'none']);
  rows.push(['Colours', `Amber from ${u.warnPct}%, red when it would not fit. Sending is held back above 100%.`]);
  return rows;
}

/**
 * The banner under the message box: { level: 'warn' | 'over', text } or null. Over 100% the
 * page holds the message back and offers the ways out and "Send anyway".
 */
export function estimateBanner(u) {
  if (!u) return null;
  if (u.level === 'over') {
    return {
      level: 'over',
      text: `This will not fit the model’s context: about ${fmt(u.used)} tokens plus ${fmt(u.reserve)} for the reply, `
        + `and the model has room for ${fmt(u.limit)} (estimate). Ollama would refuse it; nothing is ever cut without telling you.`,
    };
  }
  if (u.level === 'warn') {
    return {
      level: 'warn',
      text: `This chat uses about ${u.pct}% of the model’s context with the reply allowance (estimate). `
        + 'Summarise older messages or start a new chat before it fills up.',
    };
  }
  return null;
}

/** Why Send is held back (over 100% and not overridden), or null. */
export function overBlocker(u, overridden = false) {
  if (!u || u.level !== 'over' || u.canAutoCompact || overridden) return null;
  return 'Too long for the model’s context (estimate): summarise older messages, start a new chat, or use Send anyway';
}

/** The error box's text for a refused chat (`errorDetail` / the stream's `overflow`). */
export function overflowLine(detail) {
  if (!detail || typeof detail !== 'object') return 'Ollama refused the request: the chat no longer fits the model’s context.';
  const parts = [];
  if (finite(detail.needed)) parts.push(`needs about ${fmt(detail.needed)} tokens`);
  if (finite(detail.available)) parts.push(`the model has room for ${fmt(detail.available)}`);
  return parts.length
    ? `Too long for the model’s context: it ${parts.join(' and ')}. Nothing was cut.`
    : 'Too long for the model’s context. Nothing was cut.';
}

/**
 * What decides whether a new estimate is needed: the chat, the model, the draft, the files,
 * the stored messages and the summaries. Equal keys → the last reply still holds.
 */
export function estimateKey({ chatId, model, draft, attachments, messages, summaries, knowledge }) {
  const last = messages?.at?.(-1);
  return JSON.stringify([
    chatId ?? null, model ?? null, draft ?? '', attachments ?? [],
    messages?.length ?? 0, last?.id ?? null, last?.stats?.promptTokens ?? null,
    (summaries ?? []).map((s) => s?.id ?? null), knowledge ?? [],
  ]);
}
