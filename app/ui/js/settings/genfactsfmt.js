// S10: the model facts on Settings › Generation, next to the context control: the same facts
// the Model tab shows (prefs.js `aboutRows`), Observatory's estimate of how much context fits on
// the graphics card (the model picker's fit check, chat/fit.js, run backwards), a plain warning
// when the chosen context goes past it, and the "How is this estimated?" words.
// Pure: runs under `node --test`.

import { cacheLayers, cacheWithBuffers, contextWithinBudget, kvCache, MAX_FIT_CONTEXT, ROUGH_KV, ROUGH_KV_PER_TOKEN, WORKING_ALLOWANCE, FIT_SHARE, gpuMemory, fitCheck, gib } from '../chat/fit.js';
import { aboutRows, formatInt } from './prefs.js';

/** The context control's step: estimates are rounded down to it. */
export const CTX_STEP = 512;
const KIB = 1024;

const positive = (v) => typeof v === 'number' && Number.isFinite(v) && v > 0;

/** The Model tab's rows that matter next to the context control, in its words. */
const FACT_LABELS = ['Size on disk', 'Parameters', 'Quantization', 'Max context (model)', 'Context set for this name'];

/**
 * The largest context (a multiple of 512, at most `maxContext` when known) whose estimate
 * (model file + context cache + working room) stays within `bytes`. 0 when the
 * model alone does not fit; null when the size or the budget is unknown.
 */
export function contextThatFits({ size, shape = null, bytes, maxContext = null, cache = 'f16' }) {
  if (!positive(size) || !(typeof bytes === 'number' && Number.isFinite(bytes))) return null;
  const profile = kvCache(shape, cache) ?? ROUGH_KV;
  const room = bytes - size - WORKING_ALLOWANCE;
  if (room <= 0) return 0;
  const limit = positive(maxContext) ? maxContext
    : profile.rate ? Number.MAX_SAFE_INTEGER : MAX_FIT_CONTEXT;
  const tokens = contextWithinBudget(cacheWithBuffers(profile), room, Math.ceil(limit / CTX_STEP) * CTX_STEP);
  return Math.min(limit, Math.floor(tokens / CTX_STEP) * CTX_STEP);
}

/**
 * What fits on this PC's graphics card. `gpu` is a telemetry sample's `gpu` (null when there
 * is no reading), `holding` the bytes this model already holds on the card (it would reuse
 * them). Returns null when it can't be worked out, else
 * { comfortable, ceiling, perToken, rough, memory }: `comfortable` leaves 10 % of the free
 * memory spare (the picker's "Fits"), `ceiling` would fill the whole card.
 */
export function fitEstimate({ size, shape = null, gpu, holding = 0, maxContext = null, cache = 'f16' }) {
  if (!gpu || gpu.state && gpu.state !== 'running') return null;
  const memory = gpuMemory(gpu, holding);
  if (!memory || !positive(size)) return null;
  const profile = kvCache(shape, cache);
  return {
    comfortable: contextThatFits({ size, shape, bytes: memory.free * FIT_SHARE, maxContext, cache }),
    ceiling: contextThatFits({ size, shape, bytes: memory.total, maxContext, cache }),
    perToken: profile?.rate ?? ROUGH_KV_PER_TOKEN,
    profile,
    rough: !profile,
    memory,
  };
}

/** The estimate as one line for the facts list. */
export function estimateText(est, { reason = null } = {}) {
  if (!est) return reason ?? 'Not known';
  if (est.ceiling === 0) return 'The model alone is larger than the graphics card’s memory';
  if (est.comfortable === 0) return `None with what is free now (the whole card would allow about ${formatInt(est.ceiling)} tokens)`;
  const capped = est.comfortable === est.ceiling ? '' : ` (about ${formatInt(est.ceiling)} if nothing else used the card)`;
  return `About ${formatInt(est.comfortable)} tokens with what is free now${capped}`;
}

/**
 * The facts list: [label, text, muted]. `est` from fitEstimate (null when unknown),
 * `estReason` what to say then.
 */
export function factRows(name, details, sizeBytes, est, { estReason = null, defaultModel = null } = {}) {
  const about = new Map(aboutRows(name, details, sizeBytes, defaultModel).map(([k, text]) => [k, text]));
  const rows = FACT_LABELS.map((k) => [k, about.get(k), about.get(k) === 'unknown']);
  if (positive(details?.contextBudget)) {
    rows.push(['Safe ceiling on record', `${formatInt(details.contextBudget)} tokens (Fit to this PC on the Models page checks your card)`, false]);
  }
  rows.push(['Fits on the graphics card (estimate)', estimateText(est, { reason: estReason }), !est]);
  return rows;
}

/** Why there is no estimate, in plain words (the facts row says it). */
export function noEstimateReason({ gpu, size }) {
  if (!gpu) return 'Not known: the graphics card’s memory could not be read (the Monitor shows why)';
  if (gpu.state === 'starting') return 'Waiting for the first graphics card reading';
  if (gpu.state && gpu.state !== 'running') return 'Not known: no graphics card reading (the Monitor shows why)';
  if (!positive(size)) return 'Not known: Ollama didn’t say how big the model file is';
  return 'Not known';
}

/**
 * The note under the context control for `value` tokens: how it compares with the estimate.
 * Returns { level: 'fits' | 'tight' | 'spill' | 'no', text, warn } or null when there is no
 * estimate. A value past what fits warns plainly; one within it says so quietly. `ramBytes`
 * (system memory) tells a value that spills into it from one that won't fit at all.
 */
export function contextFitNote(value, { size, shape = null, gpu, holding = 0, ramBytes = null, cache = 'f16' }) {
  if (!positive(value) || !gpu || (gpu.state && gpu.state !== 'running')) return null;
  const memory = gpuMemory(gpu, holding, ramBytes);
  const check = memory ? fitCheck({ size, shape, context: { tokens: value, source: 'this setting' }, memory, cache }) : null;
  if (!check) return null;
  const need = gib(check.need);
  const free = gib(memory.free) + ' free' + (holding > 0 ? ', counting what this model already holds' : '');
  const tokens = formatInt(value);
  if (check.level === 'fits') {
    return { level: 'fits', text: `${tokens} tokens fits on the graphics card (estimate: about ${need} needed, ${free}).`, warn: false };
  }
  if (check.level === 'tight') {
    return {
      level: 'tight',
      text: `${tokens} tokens is more than Observatory estimates fits comfortably on the graphics card: about ${need} needed, ${free}. Part of it may spill into normal memory, and replies would slow down.`,
      warn: true,
    };
  }
  if (check.level === 'spill') {
    return {
      level: 'spill',
      text: `${tokens} tokens is more than the graphics card holds by Observatory’s estimate: about ${need} needed, and the card has ${gib(memory.total)} in all. Part of the model would run from system memory, and replies would be much slower.`,
      warn: true,
    };
  }
  if (check.level === 'no') {
    return {
      level: 'no',
      text: `${tokens} tokens won’t fit even with system memory by Observatory’s estimate: about ${need} needed, with ${gib(memory.total)} on the graphics card and ${gib(memory.ram)} of system memory.`,
      warn: true,
    };
  }
  return {
    level: 'no',
    text: `${tokens} tokens won’t fit on the graphics card by Observatory’s estimate: about ${need} needed, and the card has ${gib(memory.total)} in all. Part of the model would run from normal memory, and replies would be much slower.`,
    warn: true,
  };
}

/** "How is this estimated?": paragraphs in plain words, with this model's numbers when known. */
export function estimateExplanation(est, { size = null } = {}) {
  const perToken = est
    ? (est.rough
      ? `this model doesn’t say its shape, so a rough ${Math.round(ROUGH_KV_PER_TOKEN / KIB)} KiB per token is used (about right for 7–8B models)`
      : `for this model about ${formatInt(Math.round(est.perToken / KIB))} KiB per token, worked out from its layers and attention heads`)
    : 'worked out from the model’s layers and attention heads, or a rough 128 KiB per token when it doesn’t say';
  return [
    'Observatory adds up what the model needs and compares it with your graphics card’s memory, as the Monitor reads it:',
    `• the model file, which is loaded whole${positive(size) ? ` (${gib(size)} here)` : ''};`,
    est?.profile?.slidingLayers || est?.profile?.recurrentLayers
      ? `• the context cache. ${cacheLayers(est.profile)}`
      : `• the context: every token the model can see keeps a little memory (the “KV cache”): ${perToken};`,
    `• about ${gib(WORKING_ALLOWANCE)} of working room and 25% of the full attention cache estimate for buffers.`,
    `“With what is free now” leaves a tenth of the free memory spare. Free means the card’s total minus what the system, other apps and other loaded models use at this moment (memory this model already holds counts as free), so it changes. The bigger figure is what the whole card could hold.`,
    'It is an estimate. Ollama’s real use can differ by a few hundred MiB, for example with flash attention or a compressed KV cache. Past what fits, Ollama keeps part of the model in normal memory, and replies get much slower.',
  ];
}
