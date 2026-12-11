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
