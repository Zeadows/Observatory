// "Will this model fit on this PC?" for the setup, Discover and the model picker. It is an
// estimate and says so. Pure: no DOM, so it runs under `node --test`.
//
// Levels: `fits` (on the graphics card), `tight` (on the card, with little to spare), `spill`
// (partly or wholly in system memory: it runs, but slower), `no` (more than the card and system
// memory can hold) and `unknown` (over the card, and system memory was not read).
//
// Need = the model file's size (its weights) + the memory for its context (the KV cache) +
// a working allowance. The KV cache per token is
//   layers × KV heads × (key length + value length) × 2 bytes (16-bit numbers, Ollama's default),
// read from the model's shape (`models_details` → shape). When the shape is unknown the rough
// rule is 128 KiB per token, which is about right for 7–8B models.
// Free memory = the card's total − what is in use now (telemetry), plus what this model
// already holds if it is loaded (that memory would be reused).

const KIB = 1024;
const GIB = 1024 ** 3;

export const ROUGH_KV_PER_TOKEN = 128 * KIB;
export const WORKING_ALLOWANCE = 0.5 * GIB;
/** Ollama's own context when nothing sets one. */
export const OLLAMA_CONTEXT = 4096;
/** "Fits" leaves at least this share of the free memory spare. */
export const FIT_SHARE = 0.9;
/** System memory kept for the operating system and other programs. */
export const RAM_ALLOWANCE = 2 * GIB;

const positive = (v) => typeof v === 'number' && Number.isFinite(v) && v > 0;
const whole = (n) => Number.isSafeInteger(n) && n > 0;

/**
 * The key and value widths of one attention head, or null when they cannot be known. With
 * neither reported both are the format's default, embedding ÷ heads. One width alone says
 * nothing about the other unless it is that default too.
 */
export function headWidths(shape) {
  const { heads, embedding, keyLength, valueLength } = shape ?? {};
  if (positive(keyLength) && positive(valueLength)) return [keyLength, valueLength];
  const perHead = positive(embedding) && positive(heads) ? embedding / heads : null;
  if (!Number.isInteger(perHead)) return null;
  const reported = [keyLength, valueLength].filter(positive);
  return reported.every((width) => width === perHead) ? [perHead, perHead] : null;
}

/** KV-cache bytes per token from a model's shape, or null when the shape is not enough. */
export function kvBytesPerToken(shape, cache = 'f16') {
  if (!shape || typeof shape !== 'object') return null;
  const { layers, heads, kvHeads } = shape;
  if (!positive(layers)) return null;
  const kv = positive(kvHeads) ? kvHeads : positive(heads) ? heads : null;
  const widths = headWidths(shape);
  if (!kv || !widths) return null;
  const [k, v] = widths;
  if (cache === 'q8_0') {
    // GGML Q8_0 stores 32 values and a two-byte scale per block.
    return layers * 34 * (Math.ceil(kv * k / 32) + Math.ceil(kv * v / 32));
  }
  return layers * kv * (k + v) * 2;
}

/**
 * The context the next reply would use: this model's own setting in Observatory, else the
 * model's configured context, else Ollama's 4,096. `assumed` is true for the last.
 */
export function contextFor(modelOptions, details) {
  if (positive(modelOptions?.num_ctx)) return { tokens: modelOptions.num_ctx, source: 'your setting', assumed: false };
  if (positive(details?.configuredContext)) return { tokens: details.configuredContext, source: 'set in the model', assumed: false };
  return { tokens: OLLAMA_CONTEXT, source: 'Ollama’s default (assumed)', assumed: true };
}

/**
 * The graphics card's memory: { total, free, held } in bytes, or null with no card reading.
 * `ram`, the computer's total system memory, is added when it was read.
 */
export function gpuMemory(gpu, loadedVram = 0, ramBytes = null) {
  if (!gpu || !positive(gpu.memory_total_bytes)) return null;
  const used = Number.isFinite(gpu.memory_used_bytes) ? gpu.memory_used_bytes : 0;
  const free = Math.max(0, gpu.memory_total_bytes - used) + (positive(loadedVram) ? loadedVram : 0);
  return { total: gpu.memory_total_bytes, free: Math.min(free, gpu.memory_total_bytes), held: positive(loadedVram) ? loadedVram : 0, ...(positive(ramBytes) ? { ram: ramBytes } : {}) };
}

/** A computer with no graphics card to count: models run from system memory. Null without it. */
export function cpuMemory(ramBytes) {
  return positive(ramBytes) ? { total: 0, free: 0, held: 0, ram: ramBytes } : null;
}

export const FIT_LABEL = { fits: 'Fits', tight: 'Tight', spill: 'Uses system memory', no: 'Won’t fit', unknown: 'Over the card' };

export const gib = (bytes) => `${(bytes / GIB).toFixed(1)} GiB`;

/**
 * The fit check. `size` is the model file's size in bytes; `memory` comes from gpuMemory or
 * cpuMemory. Returns null when there is nothing to compare against (no size, or no reading).
 */
export function fitCheck({ size, shape = null, context, memory }) {
  if (!positive(size) || !memory || !context) return null;
  const perToken = kvBytesPerToken(shape);
  const kvRate = perToken ?? ROUGH_KV_PER_TOKEN;
  const kv = kvRate * context.tokens;
  const need = size + kv + WORKING_ALLOWANCE;
  const cpuOnly = memory.total === 0;
  const ram = positive(memory.ram) ? memory.ram : null;
  const level = need <= memory.free * FIT_SHARE ? 'fits'
    : need <= memory.total ? 'tight'
      : ram === null ? 'unknown'
        : need <= memory.total + Math.max(0, ram - RAM_ALLOWANCE) ? 'spill' : 'no';
  const ctx = context.tokens.toLocaleString('en-GB');
  const lines = [
    `${FIT_LABEL[level]} (estimate)`,
    `Model file ${gib(size)}`,
    perToken
      ? `+ context ${ctx} tokens × ${Math.round(perToken / KIB).toLocaleString('en-GB')} KiB = ${gib(kv)} (from the model’s shape)`
      : `+ context ${ctx} tokens × 128 KiB = ${gib(kv)} (rough rule: the model’s shape is not known)`,
    `+ working room ${gib(WORKING_ALLOWANCE)}`,
    `= about ${gib(need)} needed`,
    cpuOnly ? 'No graphics card reading, so it is compared with system memory.'
      : `Graphics card: ${gib(memory.free)} free of ${gib(memory.total)}${memory.held ? ` (counting the ${gib(memory.held)} this model holds now)` : ''}`,
    ...(ram === null ? [] : [`System memory: ${gib(ram)}, of which ${gib(RAM_ALLOWANCE)} is kept for the system.`]),
    `Context: ${context.source}.`,
  ];
  if (level === 'tight') lines.push('It may spill into normal memory and run slower.');
  if (level === 'spill') lines.push(cpuOnly ? 'It runs from system memory, much slower than on a graphics card.' : 'Part of it runs from system memory, much slower.');
  if (level === 'no') lines.push('It is more than the graphics card and system memory hold together.');
  if (level === 'unknown') lines.push('It is more than the graphics card holds. System memory was not read, so whether the rest fits there is not known.');
  return { level, label: FIT_LABEL[level], need, kv, perToken, rough: !perToken, lines, tooltip: lines.join('\n') };
}

/**
 * The context Fit to this PC suggests for a model and where it would run, or the reason there
 * is no suggestion (with `level: 'no'` when it cannot run at all). Budgets leave headroom on
 * the whole card and system memory. `snapshot` is { hardware: { gpu: { bytes }, ramBytes },
 * gameEnabled }.
 */
export function suggestFit(model, detail, snapshot) {
  if (model.remote) return { reason: 'This Ollama connection cannot measure the other computer’s graphics card or system memory.' };
  if (!detail) return { reason: 'Model metadata from Ollama is unavailable.' };
  if (detail.capabilities?.includes('embedding') && !detail.capabilities.includes('completion')) {
    return { reason: 'This is an embedding model. Chat context and effort do not apply.' };
  }
  const { gpu, ramBytes } = snapshot?.hardware ?? {};
  if (!whole(gpu?.bytes) || !whole(ramBytes)) return { reason: 'A current graphics-memory and system-memory reading is needed for a fit.' };
  const shape = detail.shape;
  if (!whole(model.sizeBytes) || !whole(detail.maxContext) || !whole(shape?.layers) || !whole(shape?.kvHeads)) {
    return { reason: 'Ollama did not report enough size, context or attention metadata for an estimate.' };
  }
  if (!headWidths(shape)) {
    return { reason: 'Ollama’s attention metadata lacks a key or value width, and it cannot be worked out from the embedding length and head count.' };
  }
  // f16 is what Ollama uses unless told otherwise, and nothing it reports says whether a
  // model and backend took Q8_0. The Q8_0 size is therefore only ever a conditional estimate.
  const rate = kvBytesPerToken(shape);
  if (!whole(rate)) return { reason: 'The reported attention dimensions are outside the supported range.' };
  const gpuBudget = Math.max(0, gpu.bytes - Math.max(WORKING_ALLOWANCE, gpu.bytes * 0.15));
  const ramBudget = Math.max(0, ramBytes - Math.max(2 * GIB, ramBytes * 0.25));
  const cap = Math.min(262_144, detail.maxContext);
  const size = model.sizeBytes;
  const room = (budget, limit, perToken) => {
    const fit = Math.min(limit, Math.floor((budget - size) / perToken));
    return fit === cap ? cap : 512 * Math.floor(fit / 512);
  };
  const choose = (budget, limit, spillLimit, perToken = rate) => {
    const full = room(budget, limit, perToken);
    if (full >= 512) return { context: full, placement: 'gpu', budget, rate: perToken };
    const split = room(budget + ramBudget, Math.min(limit, spillLimit), perToken);
    return split >= 512 ? { context: split, placement: 'ram', budget, rate: perToken } : null;
  };
  const fit = choose(gpuBudget, cap, OLLAMA_CONTEXT);
  if (!fit) return { reason: 'Estimated: the model and a 512-token cache exceed the graphics and system memory budgets with headroom.', level: 'no' };
  const gaming = snapshot.gameEnabled ? choose(Math.min(gpuBudget, gpu.bytes / 2), Math.floor(fit.context / 2), 2048) : null;
  const q8Rate = kvBytesPerToken(shape, 'q8_0');
  const q8 = whole(q8Rate) ? choose(gpuBudget, cap, OLLAMA_CONTEXT, q8Rate) : null;
  return { ...fit, gaming, q8: q8?.context > fit.context ? q8 : null, cache: 'f16', size, gpuCount: gpu.count };
}

/** The verdict a suggestion carries: 'fits', 'spill', 'no', or null when there is none. */
export function suggestedLevel(fit) {
  if (fit?.context) return fit.placement === 'gpu' ? 'fits' : 'spill';
  return fit?.level ?? null;
}

/**
 * One fit verdict per model, the same words and colours in the model picker and in Fit to this
 * PC (Polish C; HANDOFF "Polish C"):
 *  1. When Fit to this PC can estimate the model (card, system memory and the model's shape
 *     were read), the picker uses that verdict: the model file plus the suggested context,
 *     against the same budgets. It counts for the applied fit, for any smaller context of the
 *     owner's, and when no context is set. A model that cannot run at all stays "Won't fit".
 *  2. Otherwise, with no estimate or with a larger context of the owner's own (their setting,
 *     or one set in the model), the shared fitCheck judges the model file plus that context.
 *
 * `context` is contextFor()'s answer; `memory` and `hardware` are the same readings, as
 * fitCheck and suggestFit take them. Answers as fitCheck does (null: nothing to compare).
 */
export function modelVerdict({ size, detail = null, context, memory, hardware }) {
  const fit = suggestFit({ sizeBytes: size }, detail, { hardware });
  const level = suggestedLevel(fit);
  const covered = level && (!fit.context || context.assumed || context.tokens <= fit.context);
  if (!covered) return fitCheck({ size, shape: detail?.shape ?? null, context, memory });
  const count = (n) => n.toLocaleString('en-GB');
  const lines = [`${FIT_LABEL[level]} (estimate by Fit to this PC)`];
  if (fit.context) {
    lines.push(`Model file ${gib(size)} + ${count(fit.context)} tokens of context ${gib(fit.rate * fit.context)}, against a ${gib(fit.budget)} graphics budget.`);
    if (level === 'spill') lines.push('Part of it runs from system memory, much slower.');
    lines.push(context.tokens === fit.context && !context.assumed
      ? `Context: ${count(context.tokens)} tokens, ${context.source}.`
      : `Suggested context: ${count(fit.context)} tokens. Replies use ${count(context.tokens)} (${context.source}) until you apply it in Models > Fit to this PC.`);
  } else {
    lines.push('The model file and the smallest context are more than the graphics card and system memory can take.');
  }
  return { level, label: FIT_LABEL[level], lines, tooltip: lines.join('\n') };
}
