// Settings rules shared by the Settings page and the Chat page, ported from LOCAL's
// public/js/settings/{general,model,generation,ui}.js. Pure functions only, so they run under
// `node --test` with no browser or Tauri. The settings object is LOCAL's (camelCase), as
// `settings_get` returns it (docs/architecture/2026-12-09-phase2c-chat-contract.md, 2d-1).

import { bytesText } from '../format.js';

export const THEMES = [
  ['system', 'System'],
  ['dark', 'Dark'],
  ['light', 'Light'],
  // S12b: presets (css/tokens.css; the Rust core accepts exactly these: appearance.rs THEMES).
  ['midnight', 'Midnight'],
  ['high-contrast', 'High contrast'],
  ['warm', 'Warm'],
];
/** S12b: every theme but System sets data-theme on <html>. */
export const THEME_IDS = THEMES.map(([id]) => id);

/** LOCAL's MAX_SYSTEM_PROMPT_CHARS. */
export const MAX_PROMPT = 20000;

const isObject = (v) => Boolean(v) && typeof v === 'object' && !Array.isArray(v);
const finite = (v) => typeof v === 'number' && Number.isFinite(v);

/** The theme to apply: a hand-edited file may hold anything, which means "system". */
export function themeOf(settings) {
  const t = settings?.theme;
  return THEME_IDS.includes(t) ? t : 'system';
}

/** One model's stored choices ({ think?, options? }), or {}. */
export function prefsFor(settings, model) {
  const p = settings?.perModel?.[model];
  return isObject(p) ? p : {};
}

/** LOCAL's `prefs.think === true`: thinking is off unless turned on for this model. */
export function thinkFor(settings, model) {
  return prefsFor(settings, model).think === true;
}

/** The options changed for this model ({ temperature: 0.5, ... }). */
export function optionsFor(settings, model) {
  const o = prefsFor(settings, model).options;
  return isObject(o) ? o : {};
}

/** Ollama's documented defaults (docs.ollama.com/modelfile), used when a model sets nothing. */
export const OLLAMA_DEFAULTS = {
  num_predict: -1,
  num_ctx: 4096,
  temperature: 0.8,
  top_p: 0.9,
  top_k: 40,
  min_p: 0,
  repeat_penalty: 1.1,
  presence_penalty: 0,
};

/** The generation settings, LOCAL's wording and limits (the limits match Rust's OPTION_LIMITS). */
export const FIELDS = [
  {
    key: 'num_predict',
    label: 'Max response tokens',
    help: 'The longest a single reply can be, in tokens (about ¾ of a word each). -1 means no limit: the reply ends when the model is done.',
    min: -1, max: 131072, step: 1, integer: true,
  },
  {
    key: 'num_ctx',
    label: 'Context window limit',
    help: 'How much of the chat (in tokens) the model can see at once. Bigger uses more memory, and the oldest messages drop out once a chat goes past it.',
    min: 512, max: 262144, step: 512, integer: true,
  },
  {
    key: 'temperature',
    label: 'Temperature',
    help: 'How adventurous the wording is: lower is more focused and predictable, higher is more varied and creative.',
    min: 0, max: 2, step: 0.05,
  },
  {
    key: 'top_p',
    label: 'Top P',
    help: 'Only picks from the most likely next words that together add up to this share of the chances; lower is safer and plainer.',
    min: 0, max: 1, step: 0.01,
  },
  {
    key: 'top_k',
    label: 'Top K',
    help: 'Only picks from this many of the most likely next words; lower is more focused, and 0 switches the limit off.',
    min: 0, max: 1000, step: 1, integer: true,
  },
  {
    key: 'min_p',
    label: 'Min P',
    help: 'Skips any word far less likely than the best choice (as a fraction of it); 0 switches it off, around 0.05 trims nonsense.',
    min: 0, max: 1, step: 0.01,
  },
  {
    key: 'repeat_penalty',
    label: 'Repetition penalty',
    help: 'Discourages repeating words it has just used; 1 means no penalty and higher pushes harder against repeats.',
    min: 0, max: 2, step: 0.05,
  },
  {
    key: 'presence_penalty',
    label: 'Presence penalty',
    help: 'Nudges the model toward new words and topics once a word has appeared at all; 0 means off.',
    min: -2, max: 2, step: 0.1,
  },
];

export const SOURCE_LABEL = { model: 'set in the model', card: 'model card', ollama: 'Ollama default', server: 'your server’s own' };

/**
 * LOCAL's recommended values: the model's own parameters, then its model card, then Ollama's
 * default. Returns { rec: {key: number}, source: {key: 'model' | 'card' | 'ollama'} }.
 * Your own server (`server`) keeps its defaults to itself: the value is null (source 'server'),
 * and nothing is sent until you set one.
 */
export function recommended(details, { server = false } = {}) {
  const rec = {};
  const source = {};
  for (const f of FIELDS) {
    const fromModel = f.key === 'num_ctx' ? details?.configuredContext : details?.parameters?.[f.key];
    const fromCard = details?.cardDefaults?.[f.key];
    if (finite(fromModel)) {
      rec[f.key] = fromModel;
      source[f.key] = 'model';
    } else if (finite(fromCard)) {
      rec[f.key] = fromCard;
      source[f.key] = 'card';
    } else if (server) {
      rec[f.key] = null;
      source[f.key] = 'server';
    } else {
      rec[f.key] = OLLAMA_DEFAULTS[f.key];
      source[f.key] = 'ollama';
    }
  }
  return { rec, source };
}

/** 0.95 → "0.95", 1 → "1", 0.1 + 0.2 → "0.3". */
export function formatOption(v) {
  if (v === null) return '';
  return Number.isInteger(v) ? String(v) : String(Number(v.toFixed(4)));
}

/** "Recommended: 0.8 · Ollama default". */
export function recLine(field, value, source) {
  if (source === 'server') return 'Default: your server’s own setting';
  const unlimited = field.key === 'num_predict' && value === -1 ? ' (no limit)' : '';
  return `Recommended: ${formatOption(value)}${unlimited} · ${SOURCE_LABEL[source]}`;
}

/** The input's range: num_ctx never above what the model was trained for. */
export function inputBounds(field, details) {
  const cap = field.key === 'num_ctx' && finite(details?.maxContext) ? details.maxContext : null;
  return {
    min: cap === null ? field.min : Math.min(field.min, cap),
    max: cap === null ? field.max : Math.min(field.max, cap),
  };
}

/**
 * LOCAL's change handler: an empty or unreadable entry goes back to the recommended value,
 * whole-number settings are rounded, and the value is kept within bounds.
 */
export function cleanOptionInput(field, raw, rec, bounds) {
  let v = Number(raw);
  if (rec === null && (String(raw ?? '').trim() === '' || !Number.isFinite(v))) return null; // your server's own
  if (String(raw ?? '').trim() === '' || !Number.isFinite(v)) v = rec;
  if (field.integer) v = Math.round(v);
  return Math.min(bounds.max, Math.max(bounds.min, v));
}

/** Whether a value is the recommended one (then it is cleared rather than stored). */
export function sameAsRecommended(v, rec) {
  if (v === null || rec === null) return v === rec;
  return Math.abs(v - rec) < 1e-9;
}

export const formatInt = (n) => (typeof n === 'number' ? n.toLocaleString('en-GB') : 'unknown');

/** A size in binary units (format.js's bytesText), "unknown" when missing. */
export function formatBytes(n) {
  return bytesText(n, 'unknown');
}

const hasVram = (bytes) => finite(bytes) && bytes > 0;

/**
 * The graphics memory the context warning compares against: this PC's card as the Monitor
 * reads it (`gpu.memory_total_bytes` of a telemetry sample). Without a reading it says so and
 * points at Fit to this PC; it never assumes a card size.
 */
export function vramPhrase(vramTotalBytes) {
  return hasVram(vramTotalBytes)
    ? `your graphics card’s ${bytesText(vramTotalBytes)} (as the Monitor reads it)`
    : 'your graphics memory (this PC’s card could not be read, so check Fit to this PC on the Models page)';
}

/**
 * The context warning for a num_ctx value: past the ceiling on record for the model, past the
 * context the model was set up with, or different from it (Ollama then reloads). `vramTotalBytes`: the graphics card's memory when the telemetry has it.
 * Returns { text, warn } or null.
 */
export function contextNote(value, details, vramTotalBytes = null) {
  const msgs = [];
  const budget = details?.contextBudget;
  const configured = details?.configuredContext;
  if (budget && value > budget) {
    const card = hasVram(vramTotalBytes) ? `; this PC’s card has ${bytesText(vramTotalBytes)}` : '';
    msgs.push(`Past your memory budget: the safe ceiling on record for this model is about ${formatInt(budget)} tokens${card}. Above that it may spill into normal RAM and slow right down. Fit to this PC on the Models page sizes the context for your card.`);
  } else if (!budget && configured && value > configured) {
    msgs.push(`There is no memory budget on record for this model. Going above the ${formatInt(configured)} tokens it was set up with may not fit in ${vramPhrase(vramTotalBytes)}.`);
  }
  if (configured && value !== configured) {
    msgs.push('Using a different context than other apps makes Ollama reload the model (a few seconds) when you and they take turns.');
  }
  if (!msgs.length) return null;
  const warn = Boolean(budget ? value > budget : configured && value > configured);
  return { text: msgs.join(' '), warn };
}

/** Models whose thinking switch was tried both ways (8 Dec 2026): off was as accurate. */
export const THINKING_TESTED = new Set(['qwen3:8b']);

/** The help line under "Think before answering" for one model's details. */
export function thinkingHelp(name, details, { server = false } = {}) {
  if (!details) return 'Shown once the model’s details are read.';
  if (!details.thinking && server) return 'Unavailable: your server doesn’t report a thinking switch for this model. Thinking it does on its own is still shown.';
  if (!details.thinking) return 'This model has no thinking mode, so this switch does nothing for it.';
  if (server) return 'The model writes private notes before its answer. Off is faster, but some models think whatever this says; on may help with harder questions.';
  return THINKING_TESTED.has(name)
    ? 'The model writes private notes before its answer. Off is faster; in testing on 8 Dec 2026 it was also as accurate for this model.'
    : 'The model writes private notes before its answer. Off is faster; on may help with harder questions.';
}

/** LOCAL's "Loaded right now" line for one entry of `models_loaded`. */
export function loadedText(entry, now = Date.now()) {
  const parts = ['Loaded'];
  if (entry?.sizeVram) parts.push(`${formatBytes(entry.sizeVram)} on the graphics card (Ollama’s figure)`);
  if (entry?.contextLength) parts.push(`context ${formatInt(entry.contextLength)}`);
  if (entry?.expiresAt) {
    const at = new Date(entry.expiresAt).getTime();
    if (Number.isFinite(at)) {
      const mins = Math.max(0, Math.round((at - now) / 60000));
      parts.push(`unloads by itself in about ${mins} min`);
    }
  }
  return parts.join(' · ');
}

/**
 * Rows for "About this model" (LOCAL's Model tab): [label, text, muted?, hidden?]. The hash
 * row shows only when LOCAL's model plan records the model's published SHA-256.
 */
export function aboutRows(name, details, sizeBytes, defaultModel) {
  const yesNo = (v) => (v ? 'Yes' : 'No');
  const d = details ?? {};
  return [
    ['Name', `${name}${name === defaultModel ? ' (default for new chats)' : ''}`],
    ['Size on disk', formatBytes(sizeBytes)],
    ['Parameters', d.parameterSize || 'unknown'],
    ['Quantization', d.quantization || 'unknown'],
    ['Max context (model)', d.maxContext ? `${formatInt(d.maxContext)} tokens` : 'unknown'],
    ['Context set for this name', d.configuredContext ? `${formatInt(d.configuredContext)} tokens` : 'none (Ollama’s default applies)'],
    ['Can see images', yesNo(d.vision)],
    ['Can use tools', d.tools ? 'Yes, used in Developer mode' : 'No'],
    ['Can think before answering', d.thinking ? 'Yes (switch it in Generation)' : 'No'],
    ['Published SHA-256', d.knownSha256 || '', false, !d.knownSha256],
  ];
}
