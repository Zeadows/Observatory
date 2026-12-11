import { WORKING_ALLOWANCE } from '../chat/fit.js';

const RAM_ALLOWANCE = 2 * 1024 ** 3;
const positive = (n) => Number.isFinite(n) && n > 0;

export function libraryFit(size, gpu, ram) {
  if (!positive(size)) return { id: 'unknown', label: 'Size unknown', speed: 'Speed unknown' };
  const vram = positive(gpu) ? Math.max(0, gpu - WORKING_ALLOWANCE) : 0;
  if (vram >= size) return { id: 'gpu', label: 'Fits on the GPU', speed: 'Likely faster on the GPU' };
  if (!positive(ram)) return { id: 'unknown', label: 'Memory reading unavailable', speed: 'Speed unknown' };
  if (vram + Math.max(0, ram - RAM_ALLOWANCE) >= size) {
    return { id: 'ram', label: vram ? 'Fits with spill-over into RAM, slower' : 'Fits in RAM, slower', speed: 'Likely slower with system memory' };
  }
  return { id: 'too-large', label: 'Won’t fit on the memory measured', speed: 'Too large to estimate speed' };
}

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
