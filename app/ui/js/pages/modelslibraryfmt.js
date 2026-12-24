import { cpuMemory, fitCheck, OLLAMA_CONTEXT } from '../chat/fit.js';
import { modelFit } from '../setup/setupfmt.js';
import { loadedText } from '../settings/prefs.js';

const positive = (n) => Number.isFinite(n) && n > 0;

/**
 * The fit of a catalogue file on this PC, judged exactly as the setup judges its suggestions
 * (setupfmt.js modelFit → chat/fit.js fitCheck): the file, the context's memory at Ollama's
 * default 4,096 tokens and the working allowance, against the whole graphics card (`gpu` is the
 * telemetry sample's `gpu`) and then system memory (`ram`, total bytes). Without a card
 * reading, system memory alone.
 */
export function libraryFit(size, gpu, ram) {
  if (!positive(size)) return { id: 'unknown', label: 'Size unknown', speed: 'Speed unknown', check: null };
  const check = modelFit({ sizeBytes: size }, gpu, ram)
    ?? fitCheck({ size, context: { tokens: OLLAMA_CONTEXT, source: 'Ollama’s default', assumed: true }, memory: cpuMemory(ram) });
  if (check?.level === 'fits') return { id: 'gpu', label: 'Fits on the GPU', speed: 'Likely faster on the GPU', check };
  if (check?.level === 'tight') return { id: 'tight', label: 'Tight on the GPU, may spill into RAM', speed: 'May run slower if it spills into system memory', check };
  if (!check || check.level === 'unknown') return { id: 'unknown', label: 'Memory reading unavailable', speed: 'Speed unknown', check };
  if (check.level === 'spill') {
    return { id: 'ram', label: gpu?.memory_total_bytes ? 'Fits with spill-over into RAM, slower' : 'Fits in RAM, slower', speed: 'Likely slower with system memory', check };
  }
  return { id: 'too-large', label: 'Won’t fit on the memory measured', speed: 'Too large to estimate speed', check };
}

/** The fits the "Only show choices that fit this PC" filter keeps. */
export const FITTING = new Set(['gpu', 'tight', 'ram']);

export function quantNote(quant) {
  if (!quant) return 'Compression level unpublished.';
  const q = quant.replace(/^UD-/, '');
  if (q === 'Q4_K_M') return '4-bit mixed compression, a balance of size and quality.';
  if (q === 'Q4_K_S') return 'Smaller 4-bit mix with more quality loss than Q4_K_M.';
  if (q === 'MXFP4') return '4-bit floating point with scaling, a compact format.';
  if (/^(BF|FP?)16$/.test(q)) return '16-bit weights, close to original quality and large.';
  if (/^FP?32$/.test(q)) return '32-bit weights with the largest download and memory use.';
  const bits = /^I?Q([1-8])_/.exec(q)?.[1];
  if (!bits) return 'Compression trade-off unpublished.';
  if (q.startsWith('IQ')) return bits + '-bit weights that prioritise important values.';
  if (Number(bits) <= 3) return bits + '-bit compression saves memory with more quality loss.';
  if (Number(bits) >= 5) return bits + '-bit compression keeps more detail and takes more memory.';
  return '4-bit compression saves memory while retaining much of the original quality.';
}

export function variantNotes(name) {
  const lower = name.toLowerCase();
  return [
    [/abliterat/, 'Abliterated variants are tuned to refuse fewer requests and may give unsafe answers.'],
    [/heretic/, 'Heretic variants use an automated method to reduce refusals and may give unsafe answers.'],
    [/distill/, 'Distilled variants learn from a larger model and can lose some of its abilities.'],
    [/fine[-_ ]?tun/, 'Fine-tuned variants were adapted to particular tasks or examples.'],
  ].filter(([pattern]) => pattern.test(lower)).map(([, description]) => description);
}

export function toolTestLabel(result) {
  return ({
    passed: 'Tool call passed',
    failed: 'Tool call failed',
    unsupported: 'Ollama reports no tool support',
    unavailable: 'Tool test could not finish',
  })[result] ?? 'Tool test unavailable';
}

/** Where the test found the model, with the context it was measured at (placement depends on it). */
export function measuredPlacement(result) {
  const { gpuBytes, loadedBytes, contextTokens } = result;
  if (!positive(loadedBytes) || !Number.isFinite(gpuBytes) || gpuBytes < 0) return 'GPU placement unknown';
  const at = positive(contextTokens) ? ` at ${contextTokens.toLocaleString('en-GB')} tokens of context` : ' at an unrecorded context';
  if (gpuBytes === 0) return `System memory only${at}`;
  if (gpuBytes >= loadedBytes) return `Fully on the GPU${at}`;
  return `${Math.min(99, Math.round(100 * gpuBytes / loadedBytes))}% of loaded bytes on the GPU${at}`;
}

/** The status line after a finished test: saved, not saved (and why), or shown for this visit only. */
export function testDoneText(reply) {
  if (reply?.saved) return 'Local test complete. Result saved on this PC.';
  if (reply?.saveError) return `Local test complete. The result is shown below but could not be saved: ${reply.saveError}`;
  return 'Local test complete. Ollama did not report a model digest, so the result is shown for this visit.';
}

/**
 * The delete dialog's message. `isDefault`: it is the saved default model; `loaded`: Ollama has
 * it in memory (it is unloaded first); `fallback`: the model new chats use instead (the first
 * other installed model, as the chat picker chooses), or null when none is left.
 */
export function deleteMessage({ isDefault = false, loaded = false, fallback = null } = {}) {
  const lines = ['Ollama will remove this model from disk. Existing chats are kept. Using this model again will require another download.'];
  if (loaded) lines.push('It is loaded in memory now, so Observatory unloads it first.');
  if (isDefault) {
    lines.push(fallback
      ? `It is your default model. New chats will use the first installed model, ${fallback}, until you choose another default in Settings.`
      : 'It is your default model and no other model is installed, so new chats will have no model until you install one.');
  }
  return lines.join(' ');
}

/** "Tested 11 Dec 2026, 14:03" for a saved test's time, or '' when it has none. */
export function testedText(testedAt) {
  const at = new Date(testedAt ?? NaN);
  if (!testedAt || Number.isNaN(at.getTime())) return '';
  return `Tested ${at.toLocaleString('en-GB', { day: 'numeric', month: 'short', year: 'numeric', hour: '2-digit', minute: '2-digit' })}`;
}

/**
 * A card's Memory line: Settings' former "Loaded right now" text (graphics card share, context,
 * when Ollama unloads it by itself) for a loaded model, else whether the check worked.
 */
export function memoryText(entry, state, now = Date.now()) {
  if (entry) return loadedText(entry, now);
  return state?.error ? 'Could not check' : state?.known ? 'Unloaded' : 'Checking…';
}

/**
 * Whether this PC's Ollama answered, from a `models_installed` reply. `reachable` alone can mean
 * another connection did. A reply without `localReachable` is about another computer only.
 */
export function ollamaHere(reply) {
  return reply.localReachable ?? Boolean(reply.reachable && !reply.localError);
}
