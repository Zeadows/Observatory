// Text for the Monitor's "Loaded models" card. Pure: runs under `node --test`.

import { failedTo } from '../errorfmt.js';

/** The card's line when Ollama cannot be asked: what, why, and that it tries again by itself. */
export function loadedErrorText(err) {
  return `${failedTo('ask Ollama which models are loaded', err)} If Ollama is not running, start it; this card checks again every 5 s.`;
}

const GIB = 1024 ** 3;
const MIB = 1024 ** 2;

export function memText(bytes) {
  if (typeof bytes !== 'number' || !Number.isFinite(bytes) || bytes <= 0) return '0 GiB';
  return bytes >= GIB ? `${(bytes / GIB).toFixed(1)} GiB` : `${Math.round(bytes / MIB)} MiB`;
}

/** "Unloads in 4 min 10 s" from Ollama's `expires_at`; far-off dates mean "kept loaded". */
export function untilUnloadText(expiresAt, now = Date.now()) {
  if (!expiresAt) return 'Unload time not known';
  const at = new Date(expiresAt).getTime();
  if (!Number.isFinite(at)) return 'Unload time not known';
  const secs = Math.round((at - now) / 1000);
  if (secs > 365 * 24 * 3600) return 'Kept loaded (no time limit)';
  if (secs <= 0) return 'Unloading now';
  if (secs < 60) return `Unloads in ${secs} s`;
  const mins = Math.floor(secs / 60);
  if (mins < 60) return `Unloads in ${mins} min ${String(secs % 60).padStart(2, '0')} s`;
  const hours = Math.floor(mins / 60);
  return `Unloads in ${hours} h ${mins % 60} min`;
}

/** Where the model sits: all on the graphics card, or split with normal memory. */
export function vramText(entry) {
  const size = entry?.size ?? 0;
  const vram = entry?.sizeVram ?? 0;
  if (!vram) return `${memText(size)} in normal memory (not on the graphics card)`;
  if (size > vram + MIB) return `${memText(vram)} on the graphics card, ${memText(size - vram)} in normal memory`;
  return `${memText(vram)} on the graphics card`;
}
