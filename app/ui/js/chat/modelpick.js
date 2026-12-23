// How the message box's model picker names, filters, orders and groups the installed models.
// Pure: no DOM, so it runs under `node --test`. The picker itself is chat/models.js.

import { modelDisplayName } from './chatfmt.js';

export const THIS_COMPUTER = 'This computer';
const OLLAMA_PORT = '11434';

/**
 * A model's computer as people read it: "This computer", or the other computer's host name
 * (with its port when it is not Ollama's usual 11434). Tooltips show the full address.
 */
export function machineName(machine) {
  if (!machine || machine === THIS_COMPUTER) return THIS_COMPUTER;
  try {
    const url = new URL(machine);
    return url.port && url.port !== OLLAMA_PORT ? url.host : url.hostname;
  } catch {
    return String(machine);
  }
}

/** The picker's heading for a model's computer, or for your own server wherever it runs. */
export function sourceName(model) {
  return model?.server ? `Your server (${machineName(model.machine)})` : machineName(model?.machine);
}
/** Green first, then amber, then not known, then red. */
export const FIT_RANK = { fits: 0, tight: 1, spill: 2, unknown: 3, no: 4 };

/**
 * "hf.co/owner/Model-GGUF:Q4_K_M" → { name: 'Model', prefix: 'hf.co/owner', tag: 'Q4_K_M' }.
 * The name is what tells models apart; the full name stays in the tooltip.
 */
export function shortName(id) {
  const full = modelDisplayName(id);
  const slash = full.lastIndexOf('/');
  const colon = full.lastIndexOf(':');
  const base = colon > slash ? full.slice(0, colon) : full;
  const tag = colon > slash ? full.slice(colon + 1) : '';
  const name = (slash >= 0 ? base.slice(slash + 1) : base).replace(/[-_]gguf$/i, '');
  return { name: name || full, prefix: slash >= 0 ? base.slice(0, slash) : '', tag };
}

/** An embedding model that cannot chat, by Ollama's /api/show capabilities. Unknown: it can. */
export function embeddingOnly(detail) {
  const caps = detail?.capabilities;
  return Array.isArray(caps) && caps.includes('embedding') && !caps.includes('completion');
}

/** Whether the owner pinned this model to the top of the picker (settings perModel). */
export const isPinned = (settings, id) => settings?.perModel?.[id]?.pinned === true;

const rank = (entry) => FIT_RANK[entry.level] ?? FIT_RANK.unknown;

function order(a, b) {
  return rank(a) - rank(b)
    || shortName(a.model.name).name.localeCompare(shortName(b.model.name).name, 'en', { sensitivity: 'base', numeric: true })
    || modelDisplayName(a.model.name).localeCompare(modelDisplayName(b.model.name), 'en', { numeric: true });
}

/**
 * [{ label, entries: [{ model, level }] }]: pinned models first, then this computer, then the
 * other computers by name. Inside each group by fit, then by name.
 * `levelOf(model)` is its fit level (or null); `pinned(name)` whether it is pinned.
 */
export function groupModels(models, { levelOf = () => null, pinned = () => false } = {}) {
  const top = [];
  const machines = new Map();
  for (const model of models ?? []) {
    const entry = { model, level: levelOf(model) ?? 'unknown' };
    if (pinned(model.name)) {
      top.push(entry);
      continue;
    }
    const label = sourceName(model);
    if (!machines.has(label)) machines.set(label, []);
    machines.get(label).push(entry);
  }
  const labels = [...machines.keys()].sort((a, b) => (b === THIS_COMPUTER) - (a === THIS_COMPUTER) || a.localeCompare(b));
  const groups = labels.map((label) => ({ label, entries: machines.get(label).sort(order) }));
  return top.length ? [{ label: 'Pinned', entries: top.sort(order) }, ...groups] : groups;
}
