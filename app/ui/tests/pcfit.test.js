import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { contextFor, fitCheck, modelVerdict, suggestFit, suggestedLevel } from '../js/chat/fit.js';
import { fitMeasurement, panelState, buildPcFit, serverState } from '../js/pages/pcfit.js';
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
    tag, children: [], dataset: {}, textContent: '', className: '', disabled: false, listeners: {},
    append(...nodes) { this.children.push(...nodes); },
    replaceChildren(...nodes) { this.children = nodes; },
    setAttribute() {}, addEventListener(type, fn) { this.listeners[type] = fn; }, contains: () => false, querySelectorAll: () => [],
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

const find = (node, test) => (typeof node === 'string' ? null
  : test(node) ? node : node.children.reduce((hit, child) => hit ?? find(child, test), null));
const action = (panel, id) => find(panel.node, (node) => node.dataset.fitAction === id);

/** A panel whose saves are recorded; each re-check hands back a new fingerprint, as the app's does. */
function applyPanel(failOn = null) {
  const shaped = { ...detail, capabilities: ['completion'] };
  const cards = ['first:7b', 'second:7b'].map((name) => ({ model: { ...model, name }, detail: shaped }));
  const sent = [];
  let current = { ...ready, fingerprint: 'one', serverApplied: false };
  let panel = null;
  panel = buildPcFit({
    save: async (request) => {
      if (request.name === failOn) throw new Error('Nothing was saved for this model.');
      sent.push(request);
      if (request.action === 'applyServer') current = { ...current, serverApplied: true, fingerprint: 'two' };
      else current = { ...current, rows: { ...current.rows, [request.name]: { active: true, context: request.context, gaming: request.gaming } } };
    },
    recheck: async () => panel.update({ snapshot: current, cards }),
  });
  panel.update({ snapshot: current, cards });
  return { panel, sent };
}

test('apply all saves the server preset first, then every model with the re-read fingerprint', async (t) => {
  globalThis.document = { createElement: fakeNode, activeElement: null };
  t.after(() => { delete globalThis.document; });
  const { panel, sent } = applyPanel();
  await action(panel, 'apply-all').listeners.click();
  await new Promise((done) => setImmediate(done));
  assert.deepEqual(sent.map((r) => [r.action, r.name ?? null, r.fingerprint]),
    [['applyServer', null, 'one'], ['applyModel', 'first:7b', 'two'], ['applyModel', 'second:7b', 'two']]);
  assert.match(words(panel.node), /Applied the server preset .* and 2 context sizes\./);
  assert.equal(action(panel, 'apply-all').disabled, true, 'nothing is left to apply');
});

test('apply all says what was already saved when a later one fails', async (t) => {
  globalThis.document = { createElement: fakeNode, activeElement: null };
  t.after(() => { delete globalThis.document; });
  const { panel, sent } = applyPanel('second:7b');
  await action(panel, 'apply-all').listeners.click();
  await new Promise((done) => setImmediate(done));
  assert.equal(sent.length, 2);
  assert.match(words(panel.node), /Nothing was saved for this model.*1 context size had already been saved\./s);
});

test('a model with nothing to apply shows its reason and no applied state', (t) => {
  globalThis.document = { createElement: fakeNode, activeElement: null };
  t.after(() => { delete globalThis.document; });
  const panel = buildPcFit({});
  panel.update({ snapshot: ready, cards: [{ model: { ...model, name: 'unknown:7b' }, detail: null }] });
  assert.doesNotMatch(words(panel.node), /Not applied/);
  assert.equal(action(panel, 'apply-unknown:7b'), null);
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

// ---- Polish C: one verdict in the model picker and in Fit to this PC ------------------------

const hardware = snapshot.hardware;
const verdict = (over = {}) => modelVerdict({
  size: model.sizeBytes, detail, hardware,
  context: contextFor(null, detail),
  memory: { total: 8 * GiB, free: 5 * GiB, held: 0, ram: 16 * GiB },
  ...over,
});
const own = (tokens) => contextFor({ num_ctx: tokens }, detail);

test('the picker takes the Fit to this PC verdict, applied or only estimated', () => {
  const fit = suggestFit(model, detail, snapshot);
  assert.equal(suggestedLevel(fit), 'fits');
  // Other programs hold card memory: the file and context alone would not read "Fits".
  const alone = fitCheck({ size: model.sizeBytes, shape: detail.shape, context: contextFor(null, detail), memory: { total: 8 * GiB, free: 5 * GiB, held: 0, ram: 16 * GiB } });
  assert.notEqual(alone.level, 'fits');
  for (const context of [contextFor(null, detail), own(fit.context), own(2048)]) {
    const got = verdict({ context });
    assert.equal(got.level, 'fits');
    assert.equal(got.label, 'Fits');
    assert.match(got.tooltip, /^Fits \(estimate by Fit to this PC\)\n/);
  }
  const spill = suggestFit({ sizeBytes: 8 * GiB }, detail, snapshot);
  assert.equal(verdict({ size: 8 * GiB, context: own(spill.context) }).level, suggestedLevel(spill));
  assert.equal(suggestedLevel(spill), 'spill');
  // Too big to run at all stays so, whatever context is set.
  assert.equal(verdict({ size: 20 * GiB, context: own(512) }).level, 'no');
});

test('a larger context of the owner’s own, or no estimate, uses the shared fit check', () => {
  const fit = suggestFit(model, detail, snapshot);
  const memory = { total: 8 * GiB, free: 8 * GiB, held: 0, ram: 16 * GiB };
  const check = (over) => fitCheck({ size: model.sizeBytes, shape: detail.shape, memory, ...over });
  for (const context of [own(fit.context * 2), contextFor(null, { ...detail, configuredContext: 32768 })]) {
    assert.deepEqual(verdict({ context, memory }), check({ context }));
  }
  assert.equal(verdict({ context: own(32768), memory }).level, 'spill');
  // No shape (details not read yet), no card reading: no estimate.
  const context = own(2048);
  assert.deepEqual(verdict({ context, memory, detail: null }), check({ context, shape: null }));
  assert.deepEqual(verdict({ context, memory, hardware: { gpu: { bytes: null }, ramBytes: 16 * GiB } }), check({ context }));
});

test('the server preset reads as a state in words, never as a switch', () => {
  assert.deepEqual(serverState({ serverRunning: false, serverApplied: false }), ['suggested', 'Suggested']);
  assert.deepEqual(serverState({ serverRunning: false, serverApplied: true }), ['inactive', 'Not active']);
  assert.deepEqual(serverState({ serverRunning: true, serverApplied: true }), ['active', 'Active']);
  const css = readFileSync(new URL('../css/models.css', import.meta.url), 'utf8');
  const js = readFileSync(new URL('../js/pages/pcfit.js', import.meta.url), 'utf8');
  assert.ok(!css.includes('fit-toggle') && !js.includes('fit-toggle'));
  assert.ok(js.includes("el('span', 'fit-pill', label)"));
});
