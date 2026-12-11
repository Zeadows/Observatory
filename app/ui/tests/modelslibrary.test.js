import { test } from 'node:test';
import assert from 'node:assert/strict';
import { libraryFit, measuredPlacement, quantNote, testDoneText, variantNotes } from '../js/pages/modelslibraryfmt.js';

const GiB = 1024 ** 3;

test('model fit accounts for GPU and RAM headroom and shows unknown readings honestly', () => {
  assert.equal(libraryFit(7.5 * GiB, 8 * GiB, 16 * GiB).id, 'gpu');
  assert.equal(libraryFit(8 * GiB, 8 * GiB, 16 * GiB).id, 'ram');
  assert.equal(libraryFit(22 * GiB, 8 * GiB, 16 * GiB).id, 'too-large');
  assert.equal(libraryFit(3 * GiB, null, 8 * GiB).id, 'ram');
  assert.equal(libraryFit(3 * GiB, null, null).id, 'unknown');
  assert.equal(libraryFit(null, 8 * GiB, 16 * GiB).id, 'unknown');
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
