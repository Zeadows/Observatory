import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { contextFor, fitCheck, kvBytesAt, kvBytesPerToken, kvCache, modelVerdict, suggestFit, suggestedLevel } from '../js/chat/fit.js';
import { fitMeasurement, panelState, buildPcFit, serverState } from '../js/pages/pcfit.js';
import { contextThatFits } from '../js/settings/genfactsfmt.js';

const GiB = 1024 ** 3;
const model = { sizeBytes: 5 * GiB };
const detail = { maxContext: 32768, shape: { layers: 32, kvHeads: 8, heads: 32, embedding: 4096 } };
const snapshot = { hardware: { gpu: { bytes: 8 * GiB, count: 1 }, ramBytes: 16 * GiB }, gameEnabled: true, serverRunning: false, fingerprint: 'current' };

test('PC fit uses metadata, cache block sizes, model limit, and a smaller gaming window', () => {
  const f16 = suggestFit(model, detail, snapshot);
  assert.equal(f16.rate, 131072);
  assert.equal(f16.context, 3072);
  assert.equal(f16.placement, 'gpu');
  assert.equal(f16.gaming.context, 1536);
  assert.equal(f16.gaming.placement, 'ram');
  assert.equal(f16.q8.rate, 69632);
  assert.ok(f16.q8.context > f16.context);
  const managed = suggestFit(model, detail, { ...snapshot, serverRunning: true, cacheType: 'q8_0' });
  assert.equal(managed.rate, f16.q8.rate);
  assert.equal(managed.context, f16.q8.context);
  assert.equal(managed.cache, 'q8_0');
  assert.equal(managed.q8, null);
  assert.equal(suggestFit(model, detail, { ...snapshot, serverApplied: true }).cache, 'f16');
  const limited = suggestFit(model, { ...detail, maxContext: 1000 }, { ...snapshot, gameEnabled: false });
  assert.equal(limited.context, 1000);
  assert.equal(limited.gaming, null);
});

const tenGiB = { hardware: { gpu: { bytes: 10 * GiB, used: 1.1 * GiB }, ramBytes: 48 * GiB } };
const largeContext = 262_144;
const qwenShape = (layers, kvHeads) => ({
  layers, kvHeads, keyLength: 256, valueLength: 256,
  recurrentLayers: Array.from({ length: layers }, (_, i) => (i + 1) % 4 !== 0),
});

test('Qwen3.5 9B counts only its eight full attention layers and reaches 32k', () => {
  const size = 6.6e9;
  const shape = { ...qwenShape(32, 4), heads: 16 };
  const detail = { maxContext: largeContext, shape };
  const fit = suggestFit({ sizeBytes: size }, detail, tenGiB);
  assert.equal(fit.placement, 'gpu');
  assert.equal(fit.rate, 8 * 4 * 512 * 2);
  assert.ok(fit.context >= 32_768, `suggested ${fit.context}`);
  assert.ok(fit.context <= 65_536, `suggested ${fit.context}`);
  const verdict = modelVerdict({ size, detail, hardware: tenGiB.hardware, context: contextFor(null, detail) });
  assert.match(verdict.tooltip, /8 of 32 layers keep a full cache/);
  assert.match(verdict.tooltip, /24 recurrent layers/);
});

test('Qwen4 MoE spill uses the combined budget and budgets compressed layers at full cost', () => {
  const shape = { ...qwenShape(41, 2), compressRatios: Array.from({ length: 41 }, (_, i) => i % 4 === 3 || i === 40 ? 4 : 0) };
  const detail = { maxContext: largeContext, shape };
  const fit = suggestFit({ sizeBytes: 24e9 }, detail, tenGiB);
  assert.equal(fit.placement, 'ram');
  assert.equal(fit.rate, 10 * 2 * 512 * 2);
  assert.equal(fit.context, 65_536);
  assert.ok(fit.size + fit.cacheBudget <= fit.budget);
  const scarce = { hardware: { ...tenGiB.hardware, ramAvailable: 20.5 * GiB } };
  const constrained = suggestFit({ sizeBytes: 27.5e9 }, detail, scarce);
  assert.equal(constrained.placement, 'ram');
  assert.ok(constrained.context > 4_096 && constrained.context < 65_536);
  assert.ok(constrained.size + constrained.cacheBudget <= constrained.budget);
});

test('Gemma 4 12B uses per-layer heads and caps the sliding cache even below the full window', () => {
  const slidingWindowPattern = Array.from({ length: 48 }, (_, i) => (i + 1) % 6 !== 0);
  const shape = {
    layers: 48, heads: 16, kvHeads: 8, kvHeadsByLayer: slidingWindowPattern.map((sliding) => sliding ? 8 : 1),
    keyLength: 512, valueLength: 512, keyLengthSwa: 256, valueLengthSwa: 256,
    slidingWindow: 1024, slidingWindowPattern, sharedKvLayers: 0,
  };
  const profile = kvCache(shape);
  const slidingRate = 40 * 8 * 512 * 2;
  assert.equal(profile.rate, 8 * 1024 * 2);
  assert.equal(kvBytesAt(profile, 512), (profile.rate + slidingRate) * 512);
  assert.equal(kvBytesAt(profile, 32_768), profile.rate * 32_768 + slidingRate * 1536);
  assert.equal(kvCache({ ...shape, kvHeads: shape.kvHeadsByLayer, kvHeadsByLayer: null }).rate, profile.rate);
  const size = 7.6e9;
  const fit = suggestFit({ sizeBytes: size }, { maxContext: largeContext, shape }, tenGiB);
  assert.equal(fit.placement, 'gpu');
  assert.ok(fit.context >= 4096 && fit.context <= 24_576, `suggested ${fit.context}`);
  assert.equal(fit.fixedBytes, slidingRate * Math.min(fit.context, 1536));
  const check = fitCheck({ size, shape, memory: { total: 10 * GiB, free: 10 * GiB }, context: { tokens: fit.context } });
  assert.equal(check.kv, fit.kv);
  assert.match(check.tooltip, /1,536 tokens for each of the 40 sliding layers/);
  assert.equal(contextThatFits({ size, shape, bytes: check.need, maxContext: largeContext }), fit.context);
});

test('memory budgets distinguish live use, an existing Ollama load, and missing readings', () => {
  const hardware = tenGiB.hardware;
  const measured = suggestFit(model, detail, tenGiB);
  const loaded = suggestFit(model, detail, { hardware: {
    ...hardware, gpu: { ...hardware.gpu, used: 6.1 * GiB, ollamaBytes: 5 * GiB },
  } });
  assert.equal(loaded.context, measured.context);
  const unknown = suggestFit(model, detail, { hardware: { ...hardware, gpu: { bytes: 10 * GiB } } });
  assert.equal(unknown.budget, 7.5 * GiB);
  const pinnedRam = suggestFit({ sizeBytes: 9 * GiB }, detail, { hardware: { ...hardware, ramAvailable: 0 } });
  assert.equal(pinnedRam.level, 'no');
  assert.equal(suggestFit({ sizeBytes: 9 * GiB }, detail, tenGiB).placement, 'ram');
});

test('unknown layouts keep the previous dense estimate and reject incomplete layer arrays', () => {
  const shape = { ...detail.shape, kvHeads: [8, 4], recurrentLayers: [true], slidingWindowPattern: [true], slidingWindow: 1024 };
  const fallback = suggestFit(model, { ...detail, shape }, snapshot);
  const dense = suggestFit(model, detail, snapshot);
  assert.equal(fallback.rate, 131072);
  assert.equal(fallback.context, dense.context);
  assert.equal(fallback.fixedBytes, 0);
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
  const cards = [
    { model: { ...model, name: 'sample:7b' }, detail: withShape },
    { model: { ...model, name: 'unknown:7b' }, detail: null },
  ];
  panel.update({ snapshot: ready, cards });
  const text = words(panel.node);
  assert.match(text, /I assume the f16 context cache/);
  assert.match(text, /With the Q8_0 context cache and Flash Attention/);
  assert.match(text, /Estimated · No size\. Model metadata/);
  assert.match(text, /Measured · Graphics card: .*Read from/);
  assert.doesNotMatch(text, /Local replies queued during Game mode use/);
  panel.update({ snapshot: { ...ready, serverRunning: true, cacheType: 'q8_0' }, cards });
  assert.match(words(panel.node), /I use the q8_0 cache setting I gave Ollama at launch/);
  assert.doesNotMatch(words(panel.node), /Apply saves the f16 estimate/);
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

test('only Apply checks by loading, and the verified context is shown after a refresh', async (t) => {
  globalThis.document = { createElement: fakeNode, activeElement: null };
  t.after(() => { delete globalThis.document; });
  const name = 'sample:7b';
  const cards = [{ model: { ...model, name }, detail }];
  const fit = suggestFit(model, detail, ready);
  const sent = [];
  const tested = [];
  let view = ready;
  const panel = buildPcFit({
    save: async (request) => {
      sent.push(request);
      const verification = { status: 'fits', context: 2048 };
      view = { ...ready, rows: { [name]: {
        active: true, requested: request.context, requestedGaming: request.gaming,
        context: verification.context, verification,
      } } };
      return verification;
    },
    recheck: async () => panel.update({ snapshot: view, cards }),
    runTest: (modelName, context) => tested.push([modelName, context]),
  });
  panel.update({ snapshot: view, cards });
  assert.deepEqual(sent, []);
  await action(panel, `apply-${name}`).listeners.click();
  assert.equal(sent.length, 1);
  assert.equal(sent[0].gpu, true);
  assert.equal(sent[0].context, fit.context);
  assert.match(words(panel.node), /I checked by loading\. It fits on the graphics card at 2,048 tokens\./);
  assert.equal(action(panel, `apply-${name}`).disabled, true);
  assert.equal(action(panel, `test-${name}`).disabled, false);
  action(panel, `test-${name}`).listeners.click();
  assert.deepEqual(tested, [[name, 2048]]);
});

test('an estimate saved during Game mode shows why and can be checked again', (t) => {
  globalThis.document = { createElement: fakeNode, activeElement: null };
  t.after(() => { delete globalThis.document; });
  const panel = buildPcFit({});
  const name = 'sample:7b';
  const fit = suggestFit(model, detail, ready);
  const snapshot = { ...ready, rows: { [name]: {
    active: true, context: fit.context, gaming: fit.gaming.context,
    verification: { status: 'gameMode', context: fit.context },
  } } };
  panel.update({ snapshot, cards: [{ model: { ...model, name }, detail }] });
  assert.match(words(panel.node), /I saved an unverified estimate.*Game mode is active\./);
  assert.equal(action(panel, `apply-${name}`).textContent, 'Check again');
  assert.equal(action(panel, `apply-${name}`).disabled, false);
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
