// Fit readings for the Chat page's model picker (the dot beside each model), with the sums in
// its tooltip (chat/fit.js does the maths). It reads three things, none of which loads or runs a
// model: this PC's graphics and system memory (telemetry_snapshot), what Ollama has loaded now
// (models_loaded, Ollama's /api/ps) and each model's details (models_details, Ollama's
// /api/show: its shape, and its capabilities, so the picker can hide embedding-only models).
// Memory is re-read at most every 15 seconds, when the picker is drawn; a model's details are
// asked for once.

import { modelVerdict, contextFor, gpuMemory, cpuMemory } from './fit.js';
import { optionsFor } from '../settings/prefs.js';
import { isRemoteId, isServerId } from './chatfmt.js';

const REFRESH_MS = 15000;
const connected = (name) => isRemoteId(name) || isServerId(name);

/**
 * `invoke` is tauri.core.invoke; `api` is settingsApi (loaded, details); `details` is the
 * Chat page's cache of model details (shared, so a model is asked about once);
 * `onChange()` is called when new numbers arrive (the page redraws the picker).
 */
export function startFitCheck({ invoke, api, details, onChange }) {
  let gpu = null;
  let ram = null;
  let ramAvailable = null;
  let loaded = [];
  let cacheType = null;
  let lastAt = -Infinity;
  let reading = false;
  let asking = false;

  async function readMemory() {
    if (reading || performance.now() - lastAt < REFRESH_MS) return;
    reading = true;
    lastAt = performance.now();
    try {
      const [snap, status] = await Promise.all([
        invoke('telemetry_snapshot'),
        api.localAiStatus().catch(() => null),
      ]);
      gpu = snap?.gpu ?? null;
      ram = snap?.memory_total_bytes ?? null;
      ramAvailable = ram !== null && Number.isFinite(snap?.memory_used_bytes)
        ? Math.max(0, ram - snap.memory_used_bytes) : null;
      cacheType = status?.cacheType ?? null;
      if (gpu?.state === 'running') {
        try {
          const got = await api.loaded();
          loaded = Array.isArray(got) ? got : [];
        } catch { loaded = []; }
      }
      onChange();
    } catch {
      gpu = null;
      ram = null;
      ramAvailable = null;
    } finally {
      reading = false;
    }
  }

  /** The details of each installed model not known yet, one at a time, this computer first. */
  async function readDetails(models) {
    if (asking) return;
    asking = true;
    await null; // let the page ask for the picked model's details first
    let changed = false;
    const wanted = [...models].sort((a, b) => connected(a.name) - connected(b.name));
    for (const m of wanted) {
      if (details.has(m.name)) continue;
      details.set(m.name, null);
      try {
        details.set(m.name, await api.details(m.name));
        changed = true;
      } catch {
        details.delete(m.name);
      }
    }
    asking = false;
    if (changed) onChange();
  }

  function refresh(models) {
    readMemory();
    readDetails(models ?? []);
  }

  /** The fit verdict for one installed model (ModelInfo), or null when it cannot be worked out. */
  function fitFor(info, settings) {
    // The other computer's memory is not known, and a server says nothing of its own use, so neither gets a verdict.
    if (!info?.name || connected(info.name)) return null;
    const d = details.get(info.name) ?? null;
    const holding = loaded.find((l) => l.name === info.name)?.sizeVram ?? 0;
    // As in Discover: with no graphics card reading, system memory alone.
    const memory = gpu?.state === 'running' ? gpuMemory(gpu, holding, ram, ramAvailable)
      : gpu?.state === 'unavailable' ? cpuMemory(ram, ramAvailable) : null;
    const ollamaBytes = gpu?.count === 1
      ? loaded.reduce((sum, model) => sum + (model.sizeVram ?? 0), 0) : 0;
    // The rule it follows, with Fit to this PC, is modelVerdict's (chat/fit.js).
    return modelVerdict({
      size: info.size_bytes,
      detail: d,
      cacheType,
      context: contextFor(optionsFor(settings, info.name), d),
      memory,
      hardware: { gpu: { bytes: gpu?.state === 'running' ? gpu.memory_total_bytes : null,
        used: gpu?.memory_used_bytes, ollamaBytes }, ramBytes: ram, ramAvailable },
    });
  }

  return { refresh, fitFor };
}
