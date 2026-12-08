// Display rules for the Chat page: chat-list grouping, reply stats, model labels.
// Pure functions only, so they run under `node --test` with no browser or Tauri.

const DAY_MS = 86400000;
const finite = (v) => typeof v === 'number' && Number.isFinite(v);

/** A summary's timestamp. The contract says snake_case; camelCase is accepted too. */
export function summaryTime(summary, key = 'updated') {
  return summary?.[`${key}_at`] ?? summary?.[`${key}At`] ?? null;
}

/**
 * LOCAL's chat-list group for a timestamp, in local time: Today, Yesterday, Previous 7 days,
 * Previous 30 days, then the month ("November 2026"). Future or bad dates count as Today.
 */
export function groupLabel(iso, now = new Date()) {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return 'Today';
  const startOfToday = new Date(now.getFullYear(), now.getMonth(), now.getDate());
  const startOfDay = new Date(d.getFullYear(), d.getMonth(), d.getDate());
  const diffDays = Math.round((startOfToday - startOfDay) / DAY_MS);
  if (diffDays <= 0) return 'Today';
  if (diffDays === 1) return 'Yesterday';
  if (diffDays < 7) return 'Previous 7 days';
  if (diffDays < 30) return 'Previous 30 days';
  return d.toLocaleDateString('en-GB', { month: 'long', year: 'numeric' });
}

/** Summaries (newest first) → [{ label, chats }] in the same order. */
export function groupChats(summaries, now = new Date()) {
  const groups = [];
  for (const chat of summaries ?? []) {
    const label = groupLabel(summaryTime(chat), now);
    const last = groups[groups.length - 1];
    if (last && last.label === label) last.chats.push(chat);
    else groups.push({ label, chats: [chat] });
  }
  return groups;
}

/** "3 results" / "1 result". */
export function resultsLabel(n) {
  return `${n} result${n === 1 ? '' : 's'}`;
}

/**
 * One shape for reply stats, whether stored by LOCAL / the Rust side (camelCase: promptTokens,
 * outputTokens, totalMs, evalMs, doneReason, contextLimit) or live from a `turn_finished`
 * event (observatory_ollama::TurnStats, snake_case). Missing values stay null, never 0.
 */
export function normalizeStats(s) {
  if (!s || typeof s !== 'object') return null;
  const pick = (...keys) => {
    for (const k of keys) if (finite(s[k])) return s[k];
    return null;
  };
  const out = {
    promptTokens: pick('promptTokens', 'prompt_tokens'),
    outputTokens: pick('outputTokens', 'output_tokens'),
    totalMs: pick('totalMs', 'total_ms'),
    evalMs: pick('evalMs', 'eval_ms'),
    loadMs: pick('loadMs', 'load_ms'),
    promptEvalMs: pick('promptEvalMs', 'prompt_eval_ms'),
    firstTokenMs: pick('timeToFirstTokenMs', 'time_to_first_token_ms', 'firstTokenMs'),
    tokensPerSec: pick('decodeTokensPerSec', 'decode_tokens_per_sec', 'tokensPerSec'),
    contextLimit: pick('contextLimit', 'context_limit'),
    doneReason: s.doneReason ?? s.done_reason ?? null,
  };
  if (out.tokensPerSec === null && out.outputTokens && out.evalMs) {
    out.tokensPerSec = out.outputTokens / (out.evalMs / 1000);
  }
  return out;
}

/** 420 → "0.4 s", 12_300 → "12 s", 75_000 → "1 min 15 s". */
export function seconds(ms) {
  if (!finite(ms) || ms < 0) return null;
  const s = ms / 1000;
  if (s < 10) return `${s.toFixed(1)} s`;
  if (s < 60) return `${Math.round(s)} s`;
  const m = Math.floor(s / 60);
  const rest = Math.round(s - m * 60);
  return rest ? `${m} min ${rest} s` : `${m} min`;
}

/** 8.26 → "8.3 tok/s", 41.7 → "42 tok/s". */
export function rate(tokensPerSec) {
  if (!finite(tokensPerSec) || tokensPerSec <= 0) return null;
  return `${tokensPerSec < 10 ? tokensPerSec.toFixed(1) : Math.round(tokensPerSec)} tok/s`;
}

const count = (n) => n.toLocaleString('en-GB');

/**
 * The line under a finished reply, and a longer tooltip.
 * `msg` is a stored AssistantMsg; `extra` adds measured values the stored stats lack
 * (time to first token from the live turn). Returns { text, title }.
 */
export function statsLine(msg, extra = null) {
  const st = normalizeStats(msg?.stats);
  const ex = normalizeStats(extra);
  const parts = [];
  const details = [];
  if (msg?.model) parts.push(msg.model);
  if (st) {
    const firstToken = st.firstTokenMs ?? ex?.firstTokenMs ?? null;
    // LOCAL's order (model · tokens · time · speed), plus time to first token when known.
    if (st.outputTokens) parts.push(`${count(st.outputTokens)} tokens`);
    if (finite(st.totalMs)) parts.push(seconds(st.totalMs));
    const r = rate(st.tokensPerSec);
    if (r) parts.push(r);
    if (finite(firstToken)) parts.push(`first token ${seconds(firstToken)}`);
    if (st.doneReason === 'length') parts.push('hit the length limit');

    if (finite(st.promptTokens)) details.push(`Prompt: ${count(st.promptTokens)} tokens${st.contextLimit ? ` of ${count(st.contextLimit)} context` : ''}`);
    if (finite(st.outputTokens)) details.push(`Reply: ${count(st.outputTokens)} tokens${r ? ` at ${r}` : ''}`);
    if (finite(firstToken)) details.push(`Time to first token: ${seconds(firstToken)}`);
    if (finite(st.loadMs)) details.push(`Model load: ${seconds(st.loadMs)}`);
    if (finite(st.promptEvalMs)) details.push(`Reading the prompt: ${seconds(st.promptEvalMs)}`);
    if (finite(st.totalMs)) details.push(`Total: ${seconds(st.totalMs)}`);
  }
  return { text: parts.join(' · '), title: details.join('\n') };
}

/** Bytes → "4.9 GB" (decimal, as Ollama reports model sizes). */
export function sizeLabel(bytes) {
  if (!finite(bytes) || bytes <= 0) return null;
  const gb = bytes / 1e9;
  return gb >= 1 ? `${gb.toFixed(1)} GB` : `${Math.round(bytes / 1e6)} MB`;
}

/** Text for a model option: "qwen3:8b  ·  8.2B · Q4_K_M". */
export function modelLabel(info) {
  const extras = [info?.parameter_size, info?.quantization].filter(Boolean);
  return extras.length ? `${info.name}  ·  ${extras.join(' · ')}` : String(info?.name ?? '');
}

/** Tooltip for a model: family, size on disk. */
export function modelTitle(info) {
  return [info?.name, info?.family && `Family: ${info.family}`, sizeLabel(info?.size_bytes) && `Size: ${sizeLabel(info.size_bytes)}`]
    .filter(Boolean).join('\n');
}

/**
 * Which model the picker shows: the open chat's model when installed, else the saved choice,
 * else the first installed model. Null when nothing is installed.
 */
export function chooseModel(models, { chatModel = null, saved = null } = {}) {
  const names = (models ?? []).map((m) => m.name);
  if (chatModel && names.includes(chatModel)) return chatModel;
  if (saved && names.includes(saved)) return saved;
  return names[0] ?? null;
}

/** Index of the last message with `role`, or -1. */
export function lastIndexOfRole(messages, role) {
  for (let i = (messages?.length ?? 0) - 1; i >= 0; i--) if (messages[i]?.role === role) return i;
  return -1;
}

/**
 * A link as sent to `open_external`: the core refuses quotes, and `URL.href` keeps an
 * apostrophe as typed, so it is sent percent-encoded (browsers treat both the same).
 */
export function linkForBrowser(href) {
  return String(href ?? '').replaceAll("'", '%27');
}

/**
 * The question asked before opening a link whose words read as a different address
 * (security review 2026-12-09). Names the real address in full.
 */
export function deceptiveLinkDialog(shown, href) {
  let host = '';
  try {
    host = new URL(href).hostname;
  } catch { /* the address was checked already; keep the message plain */ }
  return {
    title: host ? `Open ${host}?` : 'Open this link?',
    message: `The link says “${String(shown ?? '').trim()}” but it really opens ${href}`,
    confirmLabel: 'Open in browser',
  };
}

/** A plain-English message from a rejected invoke (Tauri rejects with a string). */
export function errorText(err) {
  if (typeof err === 'string') return err;
  if (err && typeof err.message === 'string') return err.message;
  return String(err ?? 'Something went wrong');
}
