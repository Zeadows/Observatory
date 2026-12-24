// Stage 7: the words and checks of Settings › Model › Your own server (settings/servercard.js).
// The Rust side (remote_ollama.rs) decides what is accepted. Pure: runs under `node --test`.

import { formatInt } from './prefs.js';

/** The context length's range, as Rust checks it (remote_ollama.rs CONTEXT_RANGE). */
export const CONTEXT_MIN = 512;
export const CONTEXT_MAX = 1_048_576;
/** Used until the settings say what the default is (`defaultContextLength`). */
export const CONTEXT_DEFAULT = 4096;

/**
 * The context length typed in the box: { value, problem }. Empty means the default, sent as
 * null so a later default applies to it too.
 */
export function contextInput(text, fallback = CONTEXT_DEFAULT) {
  const raw = String(text ?? '').trim();
  if (!raw) return { value: null, problem: null };
  const n = Number(raw);
  if (!Number.isInteger(n) || n < CONTEXT_MIN || n > CONTEXT_MAX) {
    return { value: null, problem: `Context length must be a whole number between ${formatInt(CONTEXT_MIN)} and ${formatInt(CONTEXT_MAX)}.` };
  }
  return { value: n === fallback ? null : n, problem: null };
}

/**
 * What the saved server says now: { text, level } ('info' | 'error'), or null while there is
 * nothing to say. `catalog` is the page's last model list ({ reachable, models, serverError }).
 */
export function serverStatus(config, catalog) {
  if (!config) return null;
  if (config.approved === false) return { text: 'This address needs confirming before it can be used.', level: 'error' };
  if (!catalog || catalog.reachable === null) return { text: 'Asking your server for its models…', level: 'info' };
  if (catalog.serverError) return { text: catalog.serverError, level: 'error' };
  const n = (catalog.models ?? []).filter((m) => m.server).length;
  if (!n) return { text: 'Your server answered but lists no models.', level: 'error' };
  return { text: `Connected. ${n} ${n === 1 ? 'model' : 'models'} to choose from.`, level: 'info' };
}

/** What Generation says in place of the context control for a model on your own server. */
export function serverContextText(details, config) {
  if (details?.configuredContext) {
    return `${formatInt(details.configuredContext)} tokens, as your server reports it. To change it, start the server with a different context.`;
  }
  const context = config?.contextLength ?? CONTEXT_DEFAULT;
  if (context === (config?.defaultContextLength ?? CONTEXT_DEFAULT)) {
    return `${formatInt(context)} tokens, assumed: your server doesn’t report its own. If you know it, set it in Settings › Model › Your own server.`;
  }
  return `${formatInt(context)} tokens, from Settings › Model › Your own server, because the server doesn’t report its own.`;
}

/** What a generation setting's help adds for a model on your own server, or ''. */
export function serverFieldNote(key) {
  return key === 'repeat_penalty'
    ? ' On your own server this is sent as repeat_penalty, llama-server’s name for it. TabbyAPI uses another name (repetition_penalty), so there it does nothing.'
    : '';
}

/** The facts line under it: only what the server said, and why there is no memory estimate. */
export function serverFactsText(details) {
  const facts = [
    details?.parameterSize && `${details.parameterSize} parameters`,
    details?.quantization,
    details?.maxContext && `trained for up to ${formatInt(details.maxContext)} tokens`,
  ].filter(Boolean).join(' · ');
  return `${facts ? `${facts}. ` : ''}There is no memory estimate: your server decides how the model loads.`;
}
