// Display rules for the Chat page: chat-list grouping, reply stats, model labels.
// Pure functions only, so they run under `node --test` with no browser or Tauri.

import { bytesText } from '../format.js';
import { plainError } from '../errorfmt.js';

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

/** Pinned chats apart from the rest, each keeping its order. */
export function splitPinned(summaries) {
  const pinned = [];
  const rest = [];
  for (const s of summaries ?? []) (s?.pinned === true ? pinned : rest).push(s);
  return { pinned, rest };
}

/** Summaries (newest first) → [{ label, chats }] in the same order, pinned chats first. */
export function groupChats(summaries, now = new Date()) {
  const { pinned, rest } = splitPinned(summaries);
  const groups = pinned.length ? [{ label: 'Pinned', chats: pinned }] : [];
  for (const chat of rest) {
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
  const own = msg?.request?.api === 'openai'; // stage 7: from your own server
  if (msg?.model) parts.push(own ? serverName(msg.model) : modelDisplayName(msg.model));
  if (st) {
    const firstToken = st.firstTokenMs ?? ex?.firstTokenMs ?? null;
    // LOCAL's order (model · tokens · time · speed), plus time to first token when known.
    if (st.outputTokens) parts.push(`${count(st.outputTokens)} tokens`);
    else if (own && st.outputTokens == null) parts.push('token counts unavailable');
    if (finite(st.totalMs)) parts.push(seconds(st.totalMs));
    const r = rate(st.tokensPerSec);
    if (r) parts.push(r);
    else if (own && st.outputTokens) parts.push('speed unavailable');
    if (finite(firstToken)) parts.push(`first token ${seconds(firstToken)}`);
    if (st.doneReason === 'length') parts.push('hit the length limit');

    if (own && st.outputTokens == null) details.push('Your server did not report token counts or timings for this reply.');
    if (finite(st.promptTokens)) details.push(`Prompt: ${count(st.promptTokens)} tokens${st.contextLimit ? ` of ${count(st.contextLimit)} context` : ''}`);
    if (finite(st.outputTokens)) details.push(`Reply: ${count(st.outputTokens)} tokens${r ? ` at ${r}` : ''}`);
    if (finite(firstToken)) details.push(`Time to first token: ${seconds(firstToken)}`);
    if (finite(st.loadMs)) details.push(`Model load: ${seconds(st.loadMs)}`);
    if (finite(st.promptEvalMs)) details.push(`Reading the prompt: ${seconds(st.promptEvalMs)}`);
    if (finite(st.totalMs)) details.push(`Total: ${seconds(st.totalMs)}`);
  }
  return { text: parts.join(' · '), title: details.join('\n') };
}

/** Bytes → "4.8 GiB" (the app's one size formatter), null when unknown. */
export function sizeLabel(bytes) {
  if (!finite(bytes) || bytes <= 0) return null;
  return bytesText(bytes);
}

/**
 * The topbar status on the Chat page: whether Ollama answers and how many models it has, from
 * the page's last `chat_models` reply. `{ reachable: null }` while the first check runs.
 * Returns { state: 'none' | 'ok' | 'warn' | 'down', text, title }.
 */
export function ollamaStatus(models, { checkedAt = null } = {}) {
  const at = checkedAt ? ` Checked at ${new Date(checkedAt).toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit' })}.` : '';
  if (models?.reachable == null) return { state: 'none', text: 'Checking Ollama…', title: 'Asking Ollama which models are installed' };
  if (!models.reachable && models.serverError && !models.remoteError && !models.error) {
    return { state: 'down', text: 'Your server unavailable', title: models.serverError };
  }
  if (!models.reachable && models.remoteError) return { state: 'down', text: 'Ollama unavailable', title: models.remoteError };
  if (!models.reachable) {
    return { state: 'down', text: 'Ollama not running', title: `Ollama did not answer at 127.0.0.1:11434.${models.error ? ` ${String(models.error).replace(/\.$/, '')}.` : ''}${at}` };
  }
  const n = Array.isArray(models.models) ? models.models.length : 0;
  const version = models.version ? ` ${models.version}` : '';
  // Stage 7: models of your own server are not Ollama's, so they are never called that.
  const own = n ? models.models.filter((m) => m.server).length : 0;
  if (own) {
    const words = (k) => `${k} ${k === 1 ? 'model' : 'models'}`;
    const ollama = n - own;
    return {
      state: 'ok',
      text: ollama ? `${words(n)} available` : `Your server · ${words(own)}`,
      title: `Your server offers ${words(own)}.${ollama ? ` Ollama${version} has ${words(ollama)}.` : ''}${at}`,
      ollama: ollama ? words(ollama) : '',
    };
  }
  if (!n) return { state: 'warn', text: 'Ollama · no models', title: `Ollama${version} is running with no models installed.${at}` };
  return {
    state: 'ok',
    text: `Ollama · ${n} ${n === 1 ? 'model' : 'models'}`,
    title: `Ollama${version} is running with ${n} ${n === 1 ? 'model' : 'models'} installed.${at}`,
  };
}

/**
 * Where a model id points (remote_ollama.rs). An id without one of these prefixes is this PC's
 * Ollama. `@remote:` is Ollama on another computer, `@server:` your own server on this PC and
 * `@remote-server:` your own server on another computer.
 */
export const isServerId = (id) => /^@(?:remote-)?server:/.test(String(id ?? ''));
/** On another computer: Ollama or your own server. */
export const isRemoteId = (id) => /^@remote(?:-server)?:/.test(String(id ?? ''));

/** The name a compatible server's model is shown with: a file path without folders and `.gguf`. */
function serverName(name) {
  if (!/\.gguf$/i.test(name)) return name;
  return name.split(/[\\/]/).pop().slice(0, -'.gguf'.length) || name;
}

/**
 * Text for a model option: "qwen3:8b  ·  8.2B · Q4_K_M", or just the name when `compact`
 * (a narrow chat header; the tooltip still has the rest).
 */
export function modelDisplayName(id) {
  const name = String(id ?? '').replace(/^@(?:remote|server|remote-server):[a-f0-9]{32}:/, '');
  return isServerId(id) ? serverName(name) : name;
}

export function modelLabel(info, { compact = false } = {}) {
  const extras = compact ? [] : [info?.parameter_size, info?.quantization].filter(Boolean);
  const name = info?.display_name ?? modelDisplayName(info?.name);
  const machine = info?.server ? `your server (${info.machine})` : info?.machine;
  const label = [name, machine].filter(Boolean).join(' · ');
  return extras.length ? label + '  ·  ' + extras.join(' · ') : label;
}

/** Tooltip for a model: family, size and quantization, size on disk. */
export function modelTitle(info) {
  const shape = [info?.parameter_size, info?.quantization].filter(Boolean).join(' · ');
  return [modelLabel(info, { compact: true }), info?.family && `Family: ${info.family}`, shape && `Parameters: ${shape}`,
    sizeLabel(info?.size_bytes) && `Size: ${sizeLabel(info.size_bytes)}`,
    remoteCodingNotice(info?.name)]
    .filter(Boolean).join('\n');
}

/** Keep the chosen destination even when its catalog is unavailable. */
export function chooseModel(models, { chatModel = null, saved = null } = {}) {
  return chatModel || saved || (models?.find((model) => !isRemoteId(model.name) && !isServerId(model.name))
    ?? models?.find((model) => !isRemoteId(model.name)))?.name || null;
}

export function selectedModelBlocker(catalog, model) {
  if (catalog.reachable && catalog.models?.some((item) => item.name === model)) return null;
  if (catalog.reachable === null) return 'Checking Ollama…';
  if (model) return 'Choose an available model before sending.';
  if (!catalog.reachable) return 'Ollama is not running';
  return catalog.models?.length ? 'Choose a model before sending.' : 'Install a model first';
}

export function remoteCodingNotice(model) {
  return isRemoteId(model)
    ? 'Coding chats send this machine the full paths of the workspace folders you allowed it to use.' : '';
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

/**
 * The question asked before opening a link, or null when none is needed (review 03 F15).
 * `deceptive`: the link's words read as another address. `readFiles`: this conversation read
 * files from the computer (Developer-mode lookups or attachments), so a prompt-injected reply
 * could have put their contents into the link's address, which the click would send to its host.
 */
export function outboundLinkDialog(shown, href, { deceptive = false, readFiles = false } = {}) {
  if (!deceptive && !readFiles) return null;
  const base = deceptive ? deceptiveLinkDialog(shown, href) : null;
  let host = '';
  try {
    host = new URL(href).hostname;
  } catch { /* the address was checked already; keep the message plain */ }
  if (!readFiles) return base;
  const where = host || 'that website';
  const warning = `This conversation read files from your computer. Anything in the link's address could be sent to ${where}: ${href}`;
  return {
    title: host ? `Open ${host}?` : 'Open this link?',
    message: base ? `${base.message}. ${warning}` : warning,
    confirmLabel: 'Open in browser',
  };
}

/**
 * The page's model list from `chat_models`' answer (Rust's ModelsReply). Each model keeps
 * every field Rust sent: `machine`, `remote` for a model on another computer and `server` for
 * one of your own server's.
 */
export function modelsFromReply(result) {
  return {
    reachable: Boolean(result?.reachable),
    version: result?.version ?? null,
    models: Array.isArray(result?.models) ? result.models : [],
    error: result?.error ?? null,
    remoteError: result?.remote_error ?? null,
    serverError: result?.server_error ?? null,
  };
}

/**
 * A plain-English message from a rejected invoke (Tauri rejects with a string). Since S6b it is
 * cleaned by errorfmt.js: no Rust debug text, stack lines or raw profile paths reach the page.
 */
export function errorText(err) {
  return plainError(err);
}

/**
 * Review step 1: the core refused because this chat's earlier messages were for another
 * machine and no choice is saved for the new computer. `{ through, origin, host, address }`,
 * or null. `address` is the connection the question is about: the answer names it, so Rust
 * refuses an answer given after the connection changed.
 */
export function historyChoiceAsk(err) {
  const raw = typeof err === 'string' ? err : String(err?.message ?? '');
  const mark = /\(historyChoice ([0-9a-f]{16})(?: ([0-9a-f]{16}))?\)\s*$/.exec(raw);
  if (!mark) return null;
  const origin = /send them to (\S+) before/.exec(raw)?.[1] ?? '';
  let host = 'the other computer';
  try { if (origin) host = new URL(origin).host; } catch { /* keep the plain name */ }
  // Summary provenance: the choice is about a summary saved on this PC.
  const summary = /has a summary saved on this PC/.test(raw);
  return { through: mark[1], origin, host, address: mark[2] ?? null, summary };
}

/**
 * H6: Rust refused to send a question's files again to another computer until you choose.
 * Returns { messageId, files, origin, host, address } from the refusal's words and mark, else
 * null (`address`: the connection, as for historyChoiceAsk). The mark carries the names as a
 * JSON list, so a name with a comma stays one name; the answer sends that list back, and Rust
 * accepts it only for exactly those files. The words before the mark hold no file names, so
 * the first mark is Rust's own, even when a name looks like one.
 */
export function resendFilesAsk(err) {
  const raw = typeof err === 'string' ? err : String(err?.message ?? '');
  const mark = /\(resendFiles ([0-9a-f]{16})(?: ([0-9a-f]{16}))? (\[.*\])\)\s*$/s.exec(raw);
  if (!mark) return null;
  let files;
  try { files = JSON.parse(mark[3]); } catch { return null; }
  if (!Array.isArray(files) || !files.length || !files.every((f) => typeof f === 'string')) return null;
  const origin = /Choose whether to send them to (\S+) too\. \(resendFiles /.exec(raw)?.[1] ?? '';
  let host = 'the other computer';
  try { if (origin) host = new URL(origin).host; } catch { /* keep the plain name */ }
  return { messageId: mark[1], files, origin, host, address: mark[2] ?? null };
}
