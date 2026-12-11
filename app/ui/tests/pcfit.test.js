import { test } from 'node:test';
import assert from 'node:assert/strict';
import { suggestFit, fitMeasurement, panelState, buildPcFit } from '../js/pages/pcfit.js';
import { kvBytesPerToken } from '../js/chat/fit.js';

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
  // Asking for Q8_0 does not confirm it: the size that can be applied keeps the f16 budget.
  const asked = suggestFit(model, detail, { ...snapshot, serverRunning: true });
  assert.equal(asked.rate, f16.rate);
  assert.equal(asked.context, f16.context);
  assert.equal(asked.cache, 'f16');
  assert.equal(asked.q8.rate, 69632);
  assert.ok(asked.q8.context > f16.context);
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

test('a missing attention width withholds the estimate unless the default is certain', () => {
  const shape = { layers: 32, heads: 32, kvHeads: 8, embedding: 4096 };
  const both = kvBytesPerToken(shape);
  assert.equal(both, 32 * 8 * 256 * 2);
  assert.equal(kvBytesPerToken({ ...shape, keyLength: 128 }), both, 'the one width given is the default');
  assert.equal(kvBytesPerToken({ ...shape, keyLength: 256, valueLength: 64 }), 32 * 8 * 320 * 2);
  // A width that is not the default says nothing about the other, in either direction.
  for (const lone of [{ keyLength: 256 }, { valueLength: 256 }]) {
    assert.equal(kvBytesPerToken({ ...shape, ...lone }), null);
    assert.match(suggestFit(model, { ...detail, shape: { ...shape, ...lone } }, snapshot).reason, /key or value width/);
  }
  assert.equal(kvBytesPerToken({ ...shape, embedding: 4100 }), null, 'no whole head size to fall back on');
  assert.equal(kvBytesPerToken({ ...shape, heads: null, keyLength: 128 }), null);
});

const ready = { ...snapshot, inventory: true, remoteOnly: false, rows: {}, version: '1.0',
  hardware: { gpu: { bytes: 8 * GiB, count: 1, state: 'ok' }, ramBytes: 16 * GiB } };

test('the panel names each state apart', () => {
  const id = (state) => panelState(state).id;
  const hardware = (gpu) => ({ ...ready, hardware: { ...ready.hardware, gpu } });
  assert.equal(id({}), 'loading');
  assert.equal(id({ snapshot: ready, reading: true }), 'loading');
  assert.equal(id({ snapshot: null, error: 'broken' }), 'error');
  assert.equal(id({ snapshot: hardware({ bytes: null, state: 'unavailable' }) }), 'gpu-unavailable');
  assert.equal(id({ snapshot: hardware({ bytes: null, state: 'absent' }) }), 'gpu-absent');
  assert.equal(id({ snapshot: { ...ready, inventory: false } }), 'ollama-off');
  assert.equal(id({ snapshot: ready }), 'ready');
  const remote = panelState({ snapshot: { ...ready, remoteOnly: true, inventory: false } });
  assert.equal(remote.id, 'remote-only');
  assert.doesNotMatch(remote.text, /re-check|local ollama|turn on/i);
});

/** Just enough of the DOM for the panel to draw into. */
function fakeNode(tag) {
  return {
    tag, children: [], dataset: {}, textContent: '', className: '', disabled: false,
    append(...nodes) { this.children.push(...nodes); },
    replaceChildren(...nodes) { this.children = nodes; },
    setAttribute() {}, addEventListener() {}, contains: () => false, querySelectorAll: () => [],
  };
}
const words = (node) => (typeof node === 'string' ? node
  : [node.textContent, ...node.children.map(words)].join('\n'));

test('the panel never says both that it is reading and that there are no models', (t) => {
  globalThis.document = { createElement: fakeNode, activeElement: null };
  t.after(() => { delete globalThis.document; });
  const panel = buildPcFit({});
  const draw = (state) => { panel.update({ cards: [], ...state }); return words(panel.node); };
  assert.match(draw({}), /Reading this PC/);
  assert.doesNotMatch(draw({}), /No models/);
  const again = draw({ snapshot: ready, reading: true });
  assert.match(again, /Re-checking/);
  assert.doesNotMatch(again, /No models|No installed models/);
  assert.match(draw({ snapshot: ready }), /No models installed/);
  assert.doesNotMatch(draw({ snapshot: null, error: 'broken' }), /No models/);
  assert.doesNotMatch(draw({ snapshot: { ...ready, inventory: false } }), /No models/);
  const remote = draw({ snapshot: { ...ready, remoteOnly: true, inventory: false } });
  assert.doesNotMatch(remote, /Turn on Local AI|Apply server fit|Ollama server settings/);
});

test('every estimate and reading in a row is labelled', (t) => {
  globalThis.document = { createElement: fakeNode, activeElement: null };
  t.after(() => { delete globalThis.document; });
  const panel = buildPcFit({});
  const withShape = { ...detail, capabilities: ['completion'] };
  panel.update({ snapshot: { ...ready, serverRunning: true }, cards: [
    { model: { ...model, name: 'sample:7b' }, detail: withShape },
    { model: { ...model, name: 'unknown:7b' }, detail: null },
  ] });
  const text = words(panel.node);
  assert.match(text, /Assumes the f16 context cache/);
  assert.match(text, /Estimated, conditional · Only if the Q8_0 context cache is in effect/);
  assert.match(text, /Estimated · No size\. Model metadata/);
  assert.match(text, /Measured · Graphics card: .*Read from/);
  assert.doesNotMatch(text, /Local replies queued during Game mode use/);
});

test('the preview bundles the panel before the page and mocks its reading and saving', async () => {
  const { readFileSync } = await import('node:fs');
  const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8');
  const order = read('../../preview/bundle.py').match(/ORDER = \[([^\]]*)\]/s)[1];
  const at = (m) => order.indexOf(`'js/${m}'`);
  assert.ok(at('pages/pcfit.js') > 0 && at('pages/pcfit.js') < at('pages/models.js'));
  assert.ok(at('chat/fit.js') < at('pages/pcfit.js') && at('pages/modelslibraryfmt.js') < at('pages/pcfit.js'));
  const mock = read('../../preview/mock.js');
  assert.match(mock, /fit: fitSnapshot\(\),/);
  assert.match(mock, /case 'models_fit_save'/);
});
