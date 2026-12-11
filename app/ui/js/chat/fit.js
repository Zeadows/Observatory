// "Will this model fit on the graphics card?" for the model picker: Fits / Tight / Won't fit.
// It is an estimate and says so. Pure: no DOM, so it runs under `node --test`.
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

/** The graphics card's memory: { total, free } in bytes, or null with no card reading. */
export function gpuMemory(gpu, loadedVram = 0) {
  if (!gpu || !positive(gpu.memory_total_bytes)) return null;
  const used = Number.isFinite(gpu.memory_used_bytes) ? gpu.memory_used_bytes : 0;
  const free = Math.max(0, gpu.memory_total_bytes - used) + (positive(loadedVram) ? loadedVram : 0);
  return { total: gpu.memory_total_bytes, free: Math.min(free, gpu.memory_total_bytes), held: positive(loadedVram) ? loadedVram : 0 };
}

export const FIT_LABEL = { fits: 'Fits', tight: 'Tight', no: 'Won’t fit' };

export const gib = (bytes) => `${(bytes / GIB).toFixed(1)} GiB`;

/**
 * The fit check. `size` is the model file's size in bytes; `memory` comes from gpuMemory.
 * Returns null when there is nothing to compare against (no size, or no card reading).
 */
export function fitCheck({ size, shape = null, context, memory }) {
  if (!positive(size) || !memory || !context) return null;
  const perToken = kvBytesPerToken(shape);
  const kvRate = perToken ?? ROUGH_KV_PER_TOKEN;
  const kv = kvRate * context.tokens;
  const need = size + kv + WORKING_ALLOWANCE;
  const level = need <= memory.free * FIT_SHARE ? 'fits' : need <= memory.total ? 'tight' : 'no';
  const ctx = context.tokens.toLocaleString('en-GB');
  const lines = [
    `${FIT_LABEL[level]} (estimate)`,
    `Model file ${gib(size)}`,
    perToken
      ? `+ context ${ctx} tokens × ${Math.round(perToken / KIB).toLocaleString('en-GB')} KiB = ${gib(kv)} (from the model’s shape)`
      : `+ context ${ctx} tokens × 128 KiB = ${gib(kv)} (rough rule: the model’s shape is not known)`,
    `+ working room ${gib(WORKING_ALLOWANCE)}`,
    `= about ${gib(need)} needed`,
    `Graphics card: ${gib(memory.free)} free of ${gib(memory.total)}${memory.held ? ` (counting the ${gib(memory.held)} this model holds now)` : ''}`,
    `Context: ${context.source}.`,
  ];
  if (level === 'tight') lines.push('It may spill into normal memory and run slower.');
  if (level === 'no') lines.push('Part of it would run from normal memory, much slower.');
  return { level, label: FIT_LABEL[level], need, kv, perToken, rough: !perToken, lines, tooltip: lines.join('\n') };
}
