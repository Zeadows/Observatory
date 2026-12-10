// S12a: what the one status chip in the top bar says. It replaced three items that said the
// same thing ("Ollama not running" in the top bar, the "Local AI: off" button, and the model
// picker's "Ollama is not running"). One state from the Local AI control (localai.js), plus what
// Ollama has loaded (pages/loadedsource.js) while it runs. Pure: runs under `node --test`.

import { localAiView } from './setup/setupfmt.js';

/**
 * The chip for a Local AI status and the loaded-models state ({ known, models, error }).
 * Returns null while the status is unknown (the chip stays hidden), else
 * { state, label, dot, hint, name, title }:
 * - state: 'running' | 'starting' | 'stopping' | 'off' | 'failed' | 'not-installed'
 * - label: the one word or two shown ("Running", "Starting", "Off", "Not installed", …)
 * - dot: 'on' | 'busy' | 'off' | 'error' (css/shell.css colours it)
 * - hint: the model-loaded hint ("qwen3:8b", "2 models loaded") or ''
 * - name: the accessible name ("Local AI: Running, qwen3:8b loaded. Open the Local AI panel.")
 * - title: the tooltip, which says why (the reason when it failed)
 */
export function statusChipView(status, loaded = null) {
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
    title: state === 'failed' ? `Local AI could not start. ${status.reason ?? ''}`.trim() : v.title,
  };
}

/** "qwen3:8b" for one loaded model, "2 models loaded" for more, '' for none or unknown. */
export function loadedHint(loaded) {
  const models = loaded?.known && !loaded.error && Array.isArray(loaded.models) ? loaded.models : [];
  if (!models.length) return '';
  if (models.length === 1) return String(models[0]?.name ?? models[0]?.model ?? '1 model loaded');
  return `${models.length} models loaded`;
}

/**
 * The lines of the Local AI panel the chip opens: { heading, detail, loadedText, modelsText }.
 * `chat` is the Chat page's Ollama status (shell.statusOf('chat'): { state, text, title }).
 */
export function statusPanelLines(status, loaded = null, chat = null) {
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
      : models.length
        ? `Loaded now: ${models.map((m) => m?.name ?? m?.model).filter(Boolean).join(', ')}.`
        : 'No model is loaded. Ollama loads one when it is sent a message.';
  // The installed count comes from the Chat page's check ("Ollama · 3 models").
  const modelsText = chip?.state === 'running' && chat?.state === 'ok' ? `${chat.text.replace(/^Ollama · /, '')} installed.`
    : chip?.state === 'running' && chat?.state === 'warn' ? 'No models are installed yet.' : '';
  return { heading: chip ? `Local AI: ${chip.label}` : 'Local AI', detail: detail ?? '', loadedText, modelsText };
}
