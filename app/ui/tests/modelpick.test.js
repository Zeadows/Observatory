import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { shortName, embeddingOnly, isPinned, groupModels, machineName, THIS_COMPUTER } from '../js/chat/modelpick.js';
import { placePopover } from '../js/popover.js';

test('a long model name is split into the name, its prefix and its tag', () => {
  assert.deepEqual(shortName('hf.co/example-publisher/Example-Coder-30B-GGUF:Q4_K_M'),
    { name: 'Example-Coder-30B', prefix: 'hf.co/example-publisher', tag: 'Q4_K_M' });
  assert.deepEqual(shortName('sample:7b'), { name: 'sample', prefix: '', tag: '7b' });
  assert.deepEqual(shortName('sample'), { name: 'sample', prefix: '', tag: '' });
  // A registry port is not a tag.
  assert.deepEqual(shortName('registry.example:5000/team/sample'),
    { name: 'sample', prefix: 'registry.example:5000/team', tag: '' });
});

test('only a model that can embed and cannot chat is hidden from the picker', () => {
  assert.equal(embeddingOnly({ capabilities: ['embedding'] }), true);
  assert.equal(embeddingOnly({ capabilities: ['embedding', 'completion'] }), false);
  assert.equal(embeddingOnly({ capabilities: ['completion', 'tools'] }), false);
  // Nothing read, or an Ollama that reports no capabilities: the model stays listed.
  assert.equal(embeddingOnly(null), false);
  assert.equal(embeddingOnly({}), false);
});

test('models are grouped by machine and ordered by fit, then name, with pins on top', () => {
  const here = (name) => ({ name });
  const there = (name) => ({ name, machine: 'Other desk' });
  const levels = { 'zeta:7b': 'fits', 'alpha:70b': 'no', 'beta:30b': 'spill', 'gamma:12b': 'tight', 'delta:7b': 'fits' };
  const models = [there('remote:7b'), here('alpha:70b'), here('beta:30b'), here('gamma:12b'), here('zeta:7b'), here('delta:7b')];
  const settings = { perModel: { 'gamma:12b': { pinned: true } } };
  const groups = groupModels(models, { levelOf: (m) => levels[m.name] ?? null, pinned: (name) => isPinned(settings, name) });
  assert.deepEqual(groups.map((g) => g.label), ['Pinned', 'This computer', 'Other desk']);
  assert.deepEqual(groups.map((g) => g.entries.map((e) => e.model.name)),
    [['gamma:12b'], ['delta:7b', 'zeta:7b', 'beta:30b', 'alpha:70b'], ['remote:7b']]);
  assert.equal(groups[2].entries[0].level, 'unknown', 'another computer has no fit verdict');
  assert.deepEqual(groupModels([], {}), []);
});

test('the popover opens below its chip, above when there is no room, and stays in the window', () => {
  const view = { width: 1000, height: 700 };
  const below = placePopover({ left: 100, top: 100, bottom: 130 }, { width: 300, height: 200 }, view);
  assert.deepEqual(below, { left: 100, top: 136, maxHeight: 440 });
  const above = placePopover({ left: 900, top: 650, bottom: 680 }, { width: 300, height: 200 }, view);
  assert.deepEqual(above, { left: 692, bottom: 56, maxHeight: 440 });
  const short = placePopover({ left: -20, top: 150, bottom: 180 }, { width: 300, height: 900 }, { width: 1000, height: 400 });
  assert.deepEqual(short, { left: 8, top: 186, maxHeight: 206 }, 'the larger side, and the list scrolls');
});

test('the preview bundles the picker modules before the files that use them', () => {
  const order = readFileSync(new URL('../../preview/bundle.py', import.meta.url), 'utf8').match(/ORDER = \[([^\]]*)\]/s)[1];
  const at = (m) => order.indexOf(`'js/${m}'`);
  for (const [first, then] of [['dom.js', 'popover.js'], ['popover.js', 'chat/permpicker.js'], ['fitdot.js', 'pages/pcfit.js'],
    ['chat/chatfmt.js', 'chat/modelpick.js'], ['chat/modelpick.js', 'chat/fitpicker.js'], ['chat/modelpick.js', 'chat/models.js']]) {
    assert.ok(at(first) >= 0 && at(first) < at(then), `${first} before ${then}`);
  }
});

test('Settings lists and the default-model fallbacks use the picker’s embedding check', async () => {
  const { readFileSync } = await import('node:fs');
  const read = (f) => readFileSync(new URL(`../js/${f}`, import.meta.url), 'utf8');
  const settings = read('pages/settings.js');
  assert.ok(settings.includes("import { embeddingOnly } from '../chat/modelpick.js';"));
  assert.ok(settings.includes('models.models.map((m) => m.name).filter((name) => !isEmbedding(name))'));
  assert.ok(read('pages/models.js').includes('!embeddingOnly(cards.get(name)?.detail)'),
    'the delete message names a model that can chat');
});

test('another computer is named by its host, with the full address kept for tooltips', () => {
  assert.equal(machineName('http://192.168.1.20:11434'), '192.168.1.20');
  assert.equal(machineName('http://gpu-box:8080'), 'gpu-box:8080');
  assert.equal(machineName('https://ollama.example.com'), 'ollama.example.com');
  assert.equal(machineName(undefined), THIS_COMPUTER);
  assert.equal(machineName('Other desk'), 'Other desk');
  const groups = groupModels([{ name: 'a', machine: 'http://gpu-box:11434' }]);
  assert.deepEqual(groups.map((g) => g.label), ['gpu-box']);
});
