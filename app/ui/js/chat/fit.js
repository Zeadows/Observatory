// "Will this model fit on this PC?" for the setup, Discover and the model picker. It is an
// estimate and says so. Pure: no DOM, so it runs under `node --test`.
//
// Levels: `fits` (on the graphics card), `tight` (on the card, with little to spare), `spill`
// (partly or wholly in system memory: it runs, but slower), `no` (more than the card and system
// memory can hold) and `unknown` (over the card, and system memory was not read).
//
// Need = the model file's size (its weights) + the memory for its context (the KV cache) +
// a working allowance. Each attention layer's cache uses its own heads and dimensions.
// When the shape is unknown the rough rule is 128 KiB per token for a 7–8B model.
// Free memory = the card's total − what is in use now (telemetry), plus what this model
// already holds if it is loaded (that memory would be reused).

const KIB = 1024;
const GIB = 1024 ** 3;

export const ROUGH_KV_PER_TOKEN = 128 * KIB;
export const MAX_FIT_CONTEXT = 262_144;
export const WORKING_ALLOWANCE = 1.25 * GIB;
// The measured Qwen f16 cache grew at about 33 KiB/token against an estimate of 32 KiB.
// Gemma still spilled at 32k. Add 25% to the growing full cache for scheduling and compute
// buffers. Sliding layers have their own allowance for a batch.
const FULL_CACHE_BUDGET_FACTOR = 1.25;
const SLIDING_BATCH = 512;
/** Ollama's own context when nothing sets one. */
export const OLLAMA_CONTEXT = 4096;
/** "Fits" leaves at least this share of the free memory spare. */
export const FIT_SHARE = 0.9;
/** System memory kept for the operating system and other programs. */
export const RAM_ALLOWANCE = 2 * GIB;

const positive = (v) => typeof v === 'number' && Number.isFinite(v) && v > 0;
const whole = (n) => Number.isSafeInteger(n) && n > 0;
const count = (n) => n.toLocaleString('en-GB');
export const cacheFor = (type) => type === 'q8_0' ? 'q8_0' : 'f16';
const hasReading = (n) => Number.isFinite(n) && n >= 0;
const gpuReserve = (total, occupied) => hasReading(occupied)
  ? WORKING_ALLOWANCE + occupied : Math.max(2.5 * GIB, total * 0.2);
const systemBudget = (total, available) => Math.max(0,
  hasReading(available) ? Math.min(available, total) - RAM_ALLOWANCE
    : Math.min(total / 2, total - RAM_ALLOWANCE));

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

function layerRate(kvHeads, [k, v], cache) {
  if (cache === 'q8_0') {
    // GGML Q8_0 stores 32 values and a two-byte scale per block.
    return 34 * (Math.ceil(kvHeads * k / 32) + Math.ceil(kvHeads * v / 32));
  }
  return kvHeads * (k + v) * 2;
}

function maxKvHeads(kvHeads) {
  return Array.isArray(kvHeads)
    ? kvHeads.reduce((max, heads) => whole(heads) ? Math.max(heads, max) : max, 0)
    : kvHeads;
}

const layerFlags = (list, layers) => Array.isArray(list) && list.length === layers
  && list.every((v) => typeof v === 'boolean');

/** Full-cache rate, capped sliding-cache rate, and layer counts, or null without dimensions. */
export function kvCache(shape, cache = 'f16') {
  const { layers, heads, kvHeads, kvHeadsByLayer, slidingWindow, slidingWindowPattern,
    recurrentLayers, keyLengthSwa, valueLengthSwa } = shape ?? {};
  const byLayer = kvHeadsByLayer ?? (Array.isArray(kvHeads) ? kvHeads : null);
  const maxHeads = maxKvHeads(kvHeads ?? byLayer);
  const kv = whole(maxHeads) ? maxHeads : heads;
  const widths = headWidths(shape);
  if (!whole(layers) || !whole(kv) || !widths) return null;
  const recurrent = layerFlags(recurrentLayers, layers) ? recurrentLayers : null;
  const sliding = whole(slidingWindow) && layerFlags(slidingWindowPattern, layers) ? slidingWindowPattern : null;
  const layerHeads = Array.isArray(byLayer) && byLayer.length === layers
    && byLayer.every((n, i) => whole(n) || (n === 0 && recurrent?.[i])) ? byLayer : null;
  const profile = { rate: 0, slidingRate: 0, window: sliding ? slidingWindow + SLIDING_BATCH : 0,
    layers, fullLayers: 0, slidingLayers: 0, recurrentLayers: 0 };
  if (!recurrent && !sliding && !layerHeads) {
    profile.rate = layers * layerRate(kv, widths, cache);
    profile.fullLayers = layers;
    return profile;
  }
  const slidingWidths = [whole(keyLengthSwa) ? keyLengthSwa : widths[0],
    whole(valueLengthSwa) ? valueLengthSwa : widths[1]];
  // Recurrent state is fixed and left to the working allowance. Count sharing and compression
  // at full cost until we know how the runner allocates them (including compress_ratios = 4).
  for (let i = 0; i < layers; i += 1) {
    if (recurrent?.[i]) {
      profile.recurrentLayers += 1;
    } else if (sliding?.[i]) {
      profile.slidingRate += layerRate(layerHeads?.[i] ?? kv, slidingWidths, cache);
      profile.slidingLayers += 1;
    } else {
      profile.rate += layerRate(layerHeads?.[i] ?? kv, widths, cache);
      profile.fullLayers += 1;
    }
  }
  return profile;
}

/** Bytes each additional token needs once the sliding window is full. */
export function kvBytesPerToken(shape, cache = 'f16') {
  return kvCache(shape, cache)?.rate ?? null;
}

export const ROUGH_KV = { rate: ROUGH_KV_PER_TOKEN, slidingRate: 0, window: 0 };
const fixedKvAt = (profile, tokens) => profile.slidingRate * Math.min(tokens, profile.window);
export const kvBytesAt = (profile, tokens) => profile.rate * tokens + fixedKvAt(profile, tokens);
export const cacheWithBuffers = (profile) => ({ ...profile, rate: profile.rate * FULL_CACHE_BUDGET_FACTOR });

/** Largest whole context within the KV budget, before the caller rounds to its control step. */
export function contextWithinBudget(profile, bytes, cap) {
  if (bytes < 0) return 0;
  const atWindow = kvBytesAt(profile, profile.window);
  const fit = bytes < atWindow ? bytes / (profile.rate + profile.slidingRate)
    : profile.rate ? (bytes - fixedKvAt(profile, profile.window)) / profile.rate : cap;
  return Math.min(cap, Math.floor(fit));
}

export function cacheLayers(profile) {
  if (!profile?.layers) return '';
  const lines = [`${count(profile.fullLayers)} of ${count(profile.layers)} layers keep a full cache.`];
  if (profile.slidingLayers) lines.push(`I budget up to ${count(profile.window)} tokens for each of the ${count(profile.slidingLayers)} sliding layers, including room for a batch.`);
  if (profile.recurrentLayers) lines.push(`I allow for fixed state from ${count(profile.recurrentLayers)} recurrent layers in the working room.`);
  return lines.join(' ');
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
export function gpuMemory(gpu, loadedVram = 0, ramBytes = null, ramAvailable = null) {
  if (!gpu || !positive(gpu.memory_total_bytes)) return null;
  const used = hasReading(gpu.memory_used_bytes) ? gpu.memory_used_bytes : null;
  const total = gpu.memory_total_bytes;
  const held = positive(loadedVram) ? loadedVram : 0;
  const free = used === null ? Math.max(0, total - gpuReserve(total, null) + WORKING_ALLOWANCE)
    : Math.max(0, total - used) + held;
  return { total, free: Math.min(free, total), held,
    ...(used === null ? { usageUnknown: true } : {}),
    ...(positive(ramBytes) ? { ram: ramBytes } : {}), ...(hasReading(ramAvailable) ? { ramAvailable } : {}) };
}

/** A computer with no graphics card to count: models run from system memory. Null without it. */
export function cpuMemory(ramBytes, ramAvailable = null) {
  return positive(ramBytes) ? { total: 0, free: 0, held: 0, ram: ramBytes,
    ...(hasReading(ramAvailable) ? { ramAvailable } : {}) } : null;
}

export const FIT_LABEL = { fits: 'Fits', tight: 'Tight', spill: 'Uses system memory', no: 'Won’t fit', unknown: 'Over the card' };

export const gib = (bytes) => `${(bytes / GIB).toFixed(1)} GiB`;

/**
 * The fit check. `size` is the model file's size in bytes; `memory` comes from gpuMemory or
 * cpuMemory. Returns null when there is nothing to compare against (no size, or no reading).
 */
export function fitCheck({ size, shape = null, context, memory, cache = 'f16' }) {
  if (!positive(size) || !memory || !context) return null;
  const profile = kvCache(shape, cache);
  const perToken = profile?.rate ?? null;
  const kv = kvBytesAt(profile ?? ROUGH_KV, context.tokens);
  const buffer = kvBytesAt(cacheWithBuffers(profile ?? ROUGH_KV), context.tokens) - kv;
  const need = size + kv + buffer + WORKING_ALLOWANCE;
  const cpuOnly = memory.total === 0;
  const ram = positive(memory.ram) ? memory.ram : null;
  const ramBudget = ram === null ? 0 : systemBudget(ram, memory.ramAvailable);
  const free = memory.free;
  const level = need <= free * FIT_SHARE ? 'fits'
    : need <= memory.total ? 'tight'
      : ram === null ? 'unknown'
        : need <= memory.total + ramBudget ? 'spill' : 'no';
  const ctx = context.tokens.toLocaleString('en-GB');
  const lines = [
    `${FIT_LABEL[level]} (estimate)`,
    `Model file ${gib(size)}`,
    profile
      ? profile.slidingLayers || profile.recurrentLayers || cache !== 'f16'
        ? `+ context ${ctx} tokens = ${gib(kv)} (${cache} cache estimate)`
        : `+ context ${ctx} tokens × ${count(Math.round(perToken / KIB))} KiB = ${gib(kv)} (from the model’s shape)`
      : `+ context ${ctx} tokens × 128 KiB = ${gib(kv)} (rough rule: the model’s shape is not known)`,
    ...(profile ? [cacheLayers(profile)] : []),
    `+ working room ${gib(WORKING_ALLOWANCE)} + ${gib(buffer)} for buffers that grow with context`,
    `= about ${gib(need)} needed`,
    cpuOnly ? 'No graphics card reading, so it is compared with system memory.'
      : `Graphics card: ${gib(free)} ${memory.usageUnknown ? 'estimated free' : 'free'} of ${gib(memory.total)}${memory.held && !memory.usageUnknown ? ` (counting the ${gib(memory.held)} this model holds now)` : ''}`,
    ...(ram === null ? [] : [`System memory budget: ${gib(ramBudget)} of ${gib(ram)} total.`]),
    `Context: ${context.source}.`,
  ];
  if (level === 'tight') lines.push('It may spill into normal memory and run slower.');
  if (level === 'spill') lines.push(cpuOnly ? 'It runs from system memory, much slower than on a graphics card.' : 'Part of it runs from system memory, much slower.');
  if (level === 'no') lines.push('It is more than the graphics card and system memory hold together.');
  if (level === 'unknown') lines.push('It is more than the graphics card holds. System memory was not read, so whether the rest fits there is not known.');
  const fixedBytes = profile ? fixedKvAt(profile, context.tokens) : 0;
  return { level, label: FIT_LABEL[level], need, kv, perToken, fixedBytes, rough: !profile, lines, tooltip: lines.join('\n') };
}

/**
 * The context Fit to this PC suggests for a model and where it would run, or the reason there
 * is no suggestion (with `level: 'no'` when it cannot run at all). Budgets leave headroom on
 * the whole card and system memory. `snapshot` is { hardware: { gpu: { bytes }, ramBytes },
 * gameEnabled }.
 */
export function suggestFit(model, detail, snapshot) {
  if (model.server) return { reason: 'Your own server decides how its models load, so Observatory can’t fit them. Set the context and graphics layers when you start that server.' };
  if (model.remote) return { reason: 'This Ollama connection cannot measure the other computer’s graphics card or system memory.' };
  if (!detail) return { reason: 'Model metadata from Ollama is unavailable.' };
  if (detail.capabilities?.includes('embedding') && !detail.capabilities.includes('completion')) {
    return { reason: 'This is an embedding model. Chat context and effort do not apply.' };
  }
  const { gpu, ramBytes, ramAvailable } = snapshot?.hardware ?? {};
  if (!whole(gpu?.bytes) || !whole(ramBytes)) return { reason: 'A current graphics-memory and system-memory reading is needed for a fit.' };
  const shape = detail.shape;
  if (!whole(model.sizeBytes) || !whole(detail.maxContext) || !whole(shape?.layers)
    || !whole(maxKvHeads(shape.kvHeads ?? shape.kvHeadsByLayer))) {
    return { reason: 'Ollama did not report enough size, context or attention metadata for an estimate.' };
  }
  if (!headWidths(shape)) {
    return { reason: 'Ollama’s attention metadata lacks a key or value width, and it cannot be worked out from the embedding length and head count.' };
  }
  const cache = cacheFor(snapshot.cacheType);
  const profile = kvCache(shape, cache);
  if (!profile || !Number.isSafeInteger(profile.rate) || !Number.isSafeInteger(profile.slidingRate)) {
    return { reason: 'The reported attention dimensions are outside the supported range.' };
  }
  const occupied = hasReading(gpu.used) ? Math.max(0, gpu.used - (gpu.ollamaBytes ?? 0)) : null;
  const gpuBudget = Math.max(0, gpu.bytes - gpuReserve(gpu.bytes, occupied));
  const ramBudget = systemBudget(ramBytes, ramAvailable);
  const cap = Math.min(MAX_FIT_CONTEXT, detail.maxContext);
  const size = model.sizeBytes;
  const room = (budget, limit, profile) => {
    const fit = contextWithinBudget(cacheWithBuffers(profile), budget - size, limit);
    return fit === cap ? cap : 512 * Math.floor(fit / 512);
  };
  const choose = (budget, limit, spillLimit, profile) => {
    const full = room(budget, limit, profile);
    const choice = (context, placement, budget) => ({
      context, placement, budget, rate: profile.rate, fixedBytes: fixedKvAt(profile, context),
      kv: kvBytesAt(profile, context), cacheBudget: kvBytesAt(cacheWithBuffers(profile), context),
    });
    if (full >= 512) return choice(full, 'gpu', budget);
    const combined = budget + ramBudget;
    const split = room(combined, Math.min(limit, spillLimit), profile);
    return split >= 512 ? choice(split, 'ram', combined) : null;
  };
  // Combined memory is an estimate. Cap spill at 64 Ki tokens because actual GPU offload
  // can limit cache placement, and long prompts get expensive to process on the CPU.
  const spillCap = 65_536;
  const fit = choose(gpuBudget, cap, spillCap, profile);
  if (!fit) return { reason: 'Estimated: the model and a 512-token cache exceed the graphics and system memory budgets with headroom.', level: 'no' };
  const gaming = snapshot.gameEnabled ? choose(Math.min(gpuBudget, gpu.bytes / 2), Math.floor(fit.context / 2), 2048, profile) : null;
  const q8 = cache === 'f16' ? choose(gpuBudget, cap, spillCap, kvCache(shape, 'q8_0')) : null;
  return { ...fit, gaming, q8: q8?.context > fit.context ? q8 : null, cache, profile, size, gpuCount: gpu.count };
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
export function modelVerdict({ size, detail = null, context, memory, hardware, cacheType }) {
  const fit = suggestFit({ sizeBytes: size }, detail, { hardware, cacheType });
  const level = suggestedLevel(fit);
  const covered = level && (!fit.context || context.assumed || context.tokens <= fit.context);
  if (!covered) return fitCheck({ size, shape: detail?.shape ?? null, context, memory, cache: cacheFor(cacheType) });
  const lines = [`${FIT_LABEL[level]} (estimate by Fit to this PC)`];
  if (fit.context) {
    const budget = level === 'spill' ? 'combined graphics and system memory' : 'graphics memory';
    lines.push(`Model file ${gib(size)} + ${count(fit.context)} tokens of ${fit.cache} context cache and buffers ${gib(fit.cacheBudget)}, against a ${gib(fit.budget)} ${budget} budget.`);
    lines.push(cacheLayers(fit.profile));
    if (level === 'spill') lines.push('Part of it runs from system memory, much slower.');
    lines.push(context.tokens === fit.context && !context.assumed
      ? `Context: ${count(context.tokens)} tokens, ${context.source}.`
      : `Suggested context: ${count(fit.context)} tokens. Replies use ${count(context.tokens)} (${context.source}) until you apply it in Models > Fit to this PC.`);
  } else {
    lines.push('The model file and the smallest context are more than the graphics card and system memory can take.');
  }
  return { level, label: FIT_LABEL[level], lines, tooltip: lines.join('\n') };
}
