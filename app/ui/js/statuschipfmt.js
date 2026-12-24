// S12a: what the one status chip in the top bar says. It replaced three items that said the
// same thing ("Ollama not running" in the top bar, the "Local AI: off" button, and the model
// picker's "Ollama is not running"). One state from the Local AI control (localai.js), plus what
// Ollama has loaded (pages/loadedsource.js) while it runs. Pure: runs under `node --test`.

import { localAiView } from './setup/setupfmt.js';
import { untilUnloadText } from './pages/loadedfmt.js';

/**
 * The chip for a Local AI status and the loaded-models state ({ known, models, error }).
 * Returns null while the status is unknown (the chip stays hidden), else
 * { state, label, dot, hint, name, title }:
 * - state: 'running' | 'starting' | 'stopping' | 'off' | 'failed' | 'not-installed'
 * - label: the one word or two shown ("Running", "Starting", "Off", "Not installed", …)
 * - dot: 'on' | 'busy' | 'off' | 'error' (css/shell.css colours it)
 * - hint: the model-loaded hint ("qwen3:8b", "2 models loaded") or ''
 * - name: the accessible name ("Local AI: Running, qwen3:8b loaded. Open the Local AI panel.")
 * - title: the tooltip, which says why (the reason when it failed), and when each loaded model
 *   unloads
 */
export function statusChipView(status, loaded = null, now = Date.now()) {
  if (!status || typeof status !== 'object') return null;
  const v = localAiView(status);
  let state;
  let label;
  switch (status.state) {
    case 'on': state = 'running'; label = 'Running'; break;
    case 'starting': state = 'starting'; label = 'Starting'; break;
    case 'stopping': state = 'stopping'; label = 'Stopping'; break;
    case 'not-installed': state = 'not-installed'; label = 'Not installed'; break;
    case 'failed': state = 'failed'; label = 'Off'; break;
    default: state = 'off'; label = 'Off';
  }
  const hint = state === 'running' ? loadedHint(loaded) : state === 'failed' ? 'couldn’t start' : '';
  const said = hint ? `${label}, ${state === 'running' ? `${hint}${hint.endsWith('loaded') ? '' : ' loaded'}` : hint}` : label;
  return {
    state,
    label,
    dot: v.dot,
    hint,
    name: `Local AI: ${said}. Open the Local AI panel.`,
    title: state === 'failed' ? `Local AI could not start. ${status.reason ?? ''}`.trim()
      : [v.title, ...(state === 'running' ? loadedRows(loaded, now) : [])
        .filter((row) => row.expires)
        .map((row) => `${row.name}: ${row.until}`)].join('\n'),
  };
}

/** The loaded models as the panel lists them: [{ name, until, expires }], [] when unknown. */
export function loadedRows(loaded, now = Date.now()) {
  const models = loaded?.known && !loaded.error && Array.isArray(loaded.models) ? loaded.models : [];
  return models
    .map((m) => ({ name: String(m?.name ?? m?.model ?? ''), until: untilUnloadText(m?.expiresAt, now), expires: Boolean(m?.expiresAt) }))
    .filter((row) => row.name);
}

/** "qwen3:8b" for one loaded model, "2 models loaded" for more, '' for none or unknown. */
export function loadedHint(loaded) {
  const models = loaded?.known && !loaded.error && Array.isArray(loaded.models) ? loaded.models : [];
  if (!models.length) return '';
  if (models.length === 1) return String(models[0]?.name ?? models[0]?.model ?? '1 model loaded');
  return `${models.length} models loaded`;
}

/** The toast after Unload: `still` are the names Ollama lists as loaded afterwards. */
export function unloadedText(names, still) {
  const list = (items) => items.join(', ');
  return still.length
    ? `Ollama is unloading ${list(still)}. A model that is answering unloads after its current step; if the reply has more steps, the next one loads it again.`
    : `${list(names)} unloaded.`;
}

/**
 * The lines of the Local AI panel the chip opens: { heading, detail, loadedText, rows,
 * modelsText }. `rows` are the loaded models (loadedRows); `chat` is the Chat page's Ollama
 * status (shell.statusOf('chat'): { state, text, title }).
 */
export function statusPanelLines(status, loaded = null, chat = null, now = Date.now()) {
  const v = localAiView(status);
  const chip = statusChipView(status, loaded);
  const detail = status?.state === 'failed'
    ? (status.reason || v.title)
    : (status?.note && status.state === 'on' ? status.note : v.title);
  const models = loaded?.known && !loaded.error && Array.isArray(loaded.models) ? loaded.models : [];
  const loadedText = chip?.state !== 'running'
    ? ''
    : !loaded?.known
      ? 'Checking what is loaded…'
      // A failed check says nothing about what is loaded, so don't claim nothing is.
      : loaded.error
        ? 'Couldn’t ask Ollama what is loaded. Trying again shortly.'
        : models.length
        ? `Loaded now: ${models.map((m) => m?.name ?? m?.model).filter(Boolean).join(', ')}.`
        : 'No model is loaded. Ollama loads one when it is sent a message.';
  // The installed count comes from the Chat page's check ("Ollama · 3 models").
  const installed = chat?.ollama ?? chat?.text?.replace(/^Ollama · /, '');
  const modelsText = chip?.state === 'running' && chat?.state === 'ok' ? (installed ? `${installed} installed.` : '')
    : chip?.state === 'running' && chat?.state === 'warn' ? 'No models are installed yet.' : '';
  const rows = chip?.state === 'running' ? loadedRows(loaded, now) : [];
  return { heading: chip ? `Local AI: ${chip.label}` : 'Local AI', detail: detail ?? '', loadedText, rows, modelsText };
}
