import { test } from 'node:test';
import assert from 'node:assert/strict';
import { suggestFit, fitMeasurement } from '../js/pages/pcfit.js';

const GiB = 1024 ** 3;
const model = { sizeBytes: 5 * GiB };
const detail = { maxContext: 32768, shape: { layers: 32, kvHeads: 8, heads: 32, embedding: 4096 } };
const snapshot = { hardware: { gpu: { bytes: 8 * GiB, count: 1 }, ramBytes: 16 * GiB }, gameEnabled: true, serverRunning: false, fingerprint: 'current' };

test('PC fit uses metadata, cache block sizes, model limit, and a smaller gaming window', () => {
  const f16 = suggestFit(model, detail, snapshot);
  assert.equal(f16.rate, 131072);
  assert.equal(f16.context, 14336);
  assert.equal(f16.placement, 'gpu');
  assert.equal(f16.gaming.context, 2048);
  assert.equal(f16.gaming.placement, 'ram');
  const q8 = suggestFit(model, detail, { ...snapshot, serverRunning: true });
  assert.equal(q8.rate, 69632);
  assert.ok(q8.context > f16.context);
  const limited = suggestFit(model, { ...detail, maxContext: 1000 }, { ...snapshot, gameEnabled: false });
  assert.equal(limited.context, 1000);
  assert.equal(limited.gaming, null);
});

test('PC fit labels RAM spill and refuses missing metadata or another machine', () => {
  assert.equal(suggestFit({ sizeBytes: 8 * GiB }, detail, snapshot).placement, 'ram');
  assert.match(suggestFit({ sizeBytes: 20 * GiB }, detail, snapshot).reason, /exceed/);
  assert.match(suggestFit({ ...model, remote: true }, detail, snapshot).reason, /other computer/);
  assert.match(suggestFit(model, { ...detail, shape: { ...detail.shape, kvHeads: null } }, snapshot).reason, /metadata/);
  assert.match(suggestFit(model, detail, { ...snapshot, hardware: {} }).reason, /reading/);
});

test('only matching test provenance and reported context confirm the estimate', () => {
  const fit = suggestFit(model, detail, snapshot);
  const result = { tokensPerSecond: 50, gpuBytes: 80, loadedBytes: 100,
    fit: { fingerprint: 'current', serverRunning: false, requestedContext: fit.context, reportedContext: fit.context } };
  assert.match(fitMeasurement(result, fit, snapshot), /Measured at this context.*50.0 tokens\/s.*80%/);
  assert.match(fitMeasurement(result, fit, { ...snapshot, fingerprint: 'new' }), /Earlier measurement/);
  assert.match(fitMeasurement({ ...result, fit: { ...result.fit, reportedContext: null } }, fit, snapshot), /did not report/);
});
