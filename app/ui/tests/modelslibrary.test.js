import { test } from 'node:test';
import assert from 'node:assert/strict';
import { fitCheck, gpuMemory, OLLAMA_CONTEXT } from '../js/chat/fit.js';
import { modelFit } from '../js/setup/setupfmt.js';
import { deleteMessage, libraryFit, measuredPlacement, memoryText, ollamaHere, quantNote, testDoneText, testedText, variantNotes } from '../js/pages/modelslibraryfmt.js';

const GiB = 1024 ** 3;

test('Local AI is offered while Ollama is off, whatever else answers', () => {
  assert.equal(ollamaHere({ reachable: true, localReachable: true }), true);
  assert.equal(ollamaHere({ reachable: true, localReachable: false }), false, 'your own server answers, Ollama does not');
  assert.equal(ollamaHere({ reachable: false, localReachable: false }), false);
  assert.equal(ollamaHere({ reachable: true }), true, 'only another computer’s models are used');
});

test('model fit matches the setup and chat fit check, context allowance included', () => {
  const card = (gib) => ({ memory_total_bytes: gib * GiB, memory_used_bytes: 5 * GiB });
  // 7.5 GiB on an 8 GiB card no longer "fits": the 4,096-token context and working room count.
  assert.equal(libraryFit(7.5 * GiB, card(8), 16 * GiB).id, 'ram');
  assert.equal(libraryFit(5 * GiB, card(8), 16 * GiB).id, 'gpu');
  assert.equal(libraryFit(6 * GiB, card(8), 16 * GiB).id, 'tight');
  assert.equal(libraryFit(22 * GiB, card(8), 16 * GiB).id, 'too-large');
  assert.equal(libraryFit(2 * GiB, null, 8 * GiB).id, 'ram');
  assert.equal(libraryFit(7 * GiB, null, 8 * GiB).id, 'too-large');
  assert.equal(libraryFit(3 * GiB, null, null).id, 'unknown');
  assert.equal(libraryFit(null, card(8), 16 * GiB).id, 'unknown');
  for (const size of [2, 4, 6, 6.5, 7, 7.5, 9, 12].map((n) => n * GiB)) {
    const setup = modelFit({ sizeBytes: size }, card(8), 16 * GiB);
    const memory = gpuMemory({ ...card(8), memory_used_bytes: 0 }, 0, 16 * GiB);
    const shared = fitCheck({ size, context: { tokens: OLLAMA_CONTEXT, source: 'x' }, memory });
    const fit = libraryFit(size, card(8), 16 * GiB);
    assert.equal(fit.check.level, setup.level);
    assert.equal(fit.check.level, shared.level);
    assert.equal(fit.id === 'gpu', setup.level === 'fits');
    assert.equal(fit.id === 'tight', setup.level === 'tight');
    assert.equal(fit.id === 'ram', setup.level === 'spill');
    assert.equal(fit.id === 'too-large', setup.level === 'no');
  }
});

test('measured placement distinguishes full GPU, spill-over, CPU and missing data', () => {
  assert.equal(measuredPlacement({ gpuBytes: 8, loadedBytes: 8, contextTokens: 8192 }), 'Fully on the GPU at 8,192 tokens of context');
  assert.equal(measuredPlacement({ gpuBytes: 3, loadedBytes: 4, contextTokens: 4096 }), '75% of loaded bytes on the GPU at 4,096 tokens of context');
  assert.equal(measuredPlacement({ gpuBytes: 0, loadedBytes: 4, contextTokens: 2048 }), 'System memory only at 2,048 tokens of context');
  assert.equal(measuredPlacement({ gpuBytes: 8, loadedBytes: 8 }), 'Fully on the GPU at an unrecorded context');
  assert.equal(measuredPlacement({ gpuBytes: null, loadedBytes: 4 }), 'GPU placement unknown');
});

test('quantisation and labelled variants have distinct explanations', () => {
  assert.match(quantNote('Q4_K_M'), /balance/);
  assert.match(quantNote('UD-IQ2_XXS'), /2-bit/);
  assert.match(quantNote('F16'), /16-bit/);
  assert.equal(variantNotes('example-abliterated-heretic-distilled').length, 3);
  assert.deepEqual(variantNotes('example-7b'), []);
});

test('a finished test says plainly whether its result was saved', () => {
  assert.match(testDoneText({ saved: true }), /saved on this PC/);
  assert.match(testDoneText({ saved: false, saveError: 'The disk is full.' }), /could not be saved: The disk is full\./);
  assert.match(testDoneText({ saved: false, noDigest: true }), /shown for this visit/);
});

test('the delete dialog says when the model is the default or loaded, and what replaces it', () => {
  const plain = deleteMessage({});
  assert.match(plain, /remove this model from disk/);
  assert.doesNotMatch(plain, /default|loaded/);
  assert.match(deleteMessage({ loaded: true }), /loaded in memory now, so Observatory unloads it first/);
  const def = deleteMessage({ isDefault: true, fallback: 'other:1b' });
  assert.match(def, /your default model\. New chats will use the first installed model, other:1b/);
  assert.match(deleteMessage({ isDefault: true, fallback: null }), /no other model is installed/);
});

test('the test date is plain visible text', () => {
  assert.equal(testedText(new Date(2026, 11, 11, 14, 3).toISOString()), 'Tested 11 Dec 2026, 14:03');
  assert.equal(testedText(null), '');
  assert.equal(testedText('not a date'), '');
});

test('a loaded model card says when Ollama will unload it by itself', () => {
  const now = Date.parse('2026-12-11T12:00:00Z');
  const entry = { name: 'sample:7b', sizeVram: 2e9, contextLength: 8192, expiresAt: '2026-12-11T12:04:00Z' };
  const text = memoryText(entry, { known: true }, now);
  assert.match(text, /^Loaded · /);
  assert.match(text, /context 8,192/);
  assert.match(text, /unloads by itself in about 4 min/);
  assert.equal(memoryText(null, { known: true }), 'Unloaded');
  assert.equal(memoryText(null, { known: true, error: 'x' }), 'Could not check');
  assert.equal(memoryText(null, { known: false }), 'Checking…');
});
