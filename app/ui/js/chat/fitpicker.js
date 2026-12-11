// Fit labels for the Chat page's model picker ("· Fits", "· Tight", "· Won't fit"), with the
// arithmetic in the option's tooltip (chat/fit.js does the maths). It reads three things, none
// of which loads or runs a model: the graphics card's memory (telemetry_snapshot), what Ollama
// has loaded now (models_loaded, Ollama's /api/ps) and each model's shape (models_details,
// Ollama's /api/show). They are refreshed at most every 15 seconds, when the picker is drawn.

import { fitCheck, contextFor, gpuMemory } from './fit.js';
import { optionsFor } from '../settings/prefs.js';

const REFRESH_MS = 15000;

/**
 * `invoke` is tauri.core.invoke; `api` is settingsApi (loaded, details); `details` is the
 * Chat page's cache of model details (shared, so a model's shape is asked for once);
 * `onChange()` is called when new numbers arrive (the page redraws the picker).
 */
export function startFitCheck({ invoke, api, details, onChange }) {
  let gpu = null;
  let loaded = [];
  let lastAt = -Infinity;
  let pending = false;

  async function refresh(models) {
    if (pending || performance.now() - lastAt < REFRESH_MS) return;
    pending = true;
    lastAt = performance.now();
    let changed = false;
    try {
      const snap = await invoke('telemetry_snapshot');
      gpu = snap?.gpu?.state === 'running' ? snap.gpu : null;
      changed = true;
    } catch { gpu = null; }
    if (gpu) {
      try {
        const got = await api.loaded();
        loaded = Array.isArray(got) ? got : [];
      } catch { loaded = []; }
      // The shape of each installed model, one at a time (only the ones not known yet).
      for (const m of models ?? []) {
        if (details.has(m.name) || m.name.startsWith('@remote:')) continue;
        details.set(m.name, null);
        try {
          details.set(m.name, await api.details(m.name));
          changed = true;
        } catch {
          details.delete(m.name);
        }
      }
    }
    pending = false;
    if (changed) onChange();
  }

  /** The fit check for one installed model (ModelInfo), or null when it cannot be worked out. */
  function fitFor(info, settings) {
    if (!gpu || !info?.name || info.name.startsWith('@remote:')) return null;
    const d = details.get(info.name) ?? null;
    const holding = loaded.find((l) => l.name === info.name)?.sizeVram ?? 0;
    return fitCheck({
      size: info.size_bytes,
      shape: d?.shape ?? null,
      context: contextFor(optionsFor(settings, info.name), d),
      memory: gpuMemory(gpu, holding),
    });
  }

  return { refresh, fitFor };
}
