// The workflow editor's own logic: sockets, documents, copy and paste, undo, the box search, keys
// and the state of a run. The vendored canvas library is not under test here.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import * as D from '../js/workflows/wfdoc.js';
import { createUndo } from '../js/workflows/wfhistory.js';
import { boxChoices, boxScore, socketFor } from '../js/workflows/wfsearch.js';
import { WF_KEYS, wfCommand, wfKeyOf, wfShortcutList } from '../js/workflows/wfkeys.js';
import { applyRunEvent, isRunning, runFrom, runProgress, stateLine, tookText, wireCard } from '../js/workflows/wfrun.js';

const fixture = (name) => JSON.parse(readFileSync(new URL(`./fixtures/${name}`, import.meta.url), 'utf8'));
const catalogue = D.indexCatalogue(fixture('workflow-catalogue.json'));
const box = (id, type, settings = {}, more = {}) => ({ id, type, x: 0, y: 0, w: 260, h: 0, settings, ...more });
const wire = (id, from, to, more = {}) => ({ id, from, to, ...more });
const docOf = (boxes, wires = [], more = {}) => ({
  format: D.WF_FORMAT, version: 1, id: 'wf-1', name: 'Test', description: '', boxes, wires, points: [], groups: [],
  view: { ...D.DEFAULT_VIEW }, ...more,
});

test('sockets are the same here as in the core, for every shared case', () => {
  const cases = fixture('workflow-sockets.json');
  assert.ok(cases.length >= 50);
  for (const { box: b, sockets } of cases) {
    const got = D.socketsOf(catalogue, b);
    assert.deepEqual(got === null ? null : JSON.parse(JSON.stringify(got)), sockets, JSON.stringify(b));
  }
});

test('every setting of the catalogue has a default it accepts', () => {
  for (const type of catalogue.boxes) {
    for (const s of type.settings) {
      const value = D.defaultOf(s);
      if (value !== null) assert.deepEqual(D.acceptSetting(s, value), value, `${type.id}.${s.id}`);
      assert.deepEqual(D.settingValue(s, {}), value);
      assert.ok(D.isDefault(s, value));
    }
  }
});

test('a wire follows a renamed socket, stays with a kept one and is let go with a removed one', () => {
  const s = (...ids) => ids.map((id) => ({ id }));
  assert.deepEqual([...D.followSockets(s('a', 'b', 'c'), s('a', 'x', 'c'))], [['a', 'a'], ['b', 'x'], ['c', 'c']]);
  assert.deepEqual([...D.followSockets(s('a', 'b'), s('b'))], [['a', null], ['b', 'b']]);
  assert.deepEqual([...D.followSockets(s('a', 'b'), s('x', 'y'))], [['a', null], ['b', null]]);
  assert.deepEqual([...D.followSockets(s('a', 'b'), s('b', 'a'))], [['a', 'a'], ['b', 'b']]);
});

test('circles are found, except back into the Result of a loop', () => {
  const doc = docOf([box('a', 'text'), box('b', 'prompt'), box('c', 'prompt'), box('l', 'loop')], [
    wire('w1', ['a', 'text'], ['b', 'x']), wire('w2', ['b', 'text'], ['c', 'x']), wire('w3', ['l', 'item'], ['b', 'y']),
  ]);
  assert.equal(D.makesCircle(doc, 'c', 'a', 'x'), true);
  assert.equal(D.makesCircle(doc, 'a', 'c', 'x'), false);
  assert.equal(D.makesCircle(doc, 'a', 'a', 'x'), true);
  assert.equal(D.makesCircle(doc, 'c', 'l', 'result'), false);
  assert.equal(D.makesCircle(doc, 'c', 'l', 'items'), true);
});

test('pasting gives everything new ids, keeps the wires inside and the bends on them', () => {
  const doc = docOf(
    [box('b1', 'text', { text: 'hello' }), box('b2', 'prompt', {}, { x: 300 }), box('b3', 'show', {}, { x: 600 })],
    [wire('w1', ['b1', 'text'], ['b2', 'slot.a'], { point: 'p2' }), wire('w2', ['b2', 'text'], ['b3', 'value'])],
    { points: [{ id: 'p1', x: 1, y: 2 }, { id: 'p2', x: 3, y: 4, parent: 'p1' }], groups: [{ id: 'g1', title: 'G', color: 'blue', x: 0, y: 0, w: 900, h: 300 }] },
  );
  const before = JSON.stringify(doc);
  assert.deepEqual(D.bendsOf(doc, doc.wires[0]).map((p) => p.id), ['p1', 'p2']);
  const part = D.copyPart(doc, new Set(['b1', 'b2']), new Set(['g1']));
  const { doc: next, boxes, groups } = D.pastePart(doc, part, 40, 50);
  assert.equal(JSON.stringify(doc), before, 'the original is not touched');
  assert.equal(next.boxes.length, 5);
  assert.equal(new Set([...next.boxes, ...next.wires, ...next.points, ...next.groups].map((x) => x.id)).size, 5 + 3 + 4 + 2);
  const added = next.wires.at(-1);
  assert.deepEqual([added.from[0], added.to[0]], boxes);
  assert.deepEqual(D.bendsOf(next, added).map((p) => [p.x, p.y]), [[41, 52], [43, 54]]);
  assert.equal(groups.length, 1);
  // Two pastes never share settings.
  next.boxes[3].settings.text = 'changed';
  assert.equal(part.boxes[0].settings.text, 'hello');

  // "Paste with wires" also takes what came in from outside, but only where that box exists.
  const tail = D.copyPart(doc, new Set(['b3']));
  assert.equal(D.pastePart(doc, tail, 0, 0).doc.wires.length, 2);
  assert.deepEqual(D.pastePart(doc, tail, 0, 0, true).doc.wires.at(-1).from, ['b2', 'text']);
  assert.equal(D.pastePart(docOf([box('b9', 'text')]), tail, 0, 0, true).doc.wires.length, 0);
});

test('boxes are read by column, then from the top', () => {
  const at = (id, x, y) => box(id, 'text', {}, { x, y });
  assert.deepEqual(D.readingOrder([at('d', 600, 0), at('c', 310, 300), at('b', 300, 20), at('a', 0, 500)]).map((b) => b.id), ['a', 'b', 'c', 'd']);
});

test('undo and redo give back exactly what was there', () => {
  let now = 0;
  const first = docOf([box('b1', 'text', { text: '' })]);
  const h = createUndo({ doc: first }, { key: D.contentKey, now: () => now });
  const typed = (text) => docOf([box('b1', 'text', { text })]);
  assert.equal(h.push({ doc: structuredClone(first) }), false, 'no change is no step');
  // Looking around is not a step either.
  assert.equal(h.push({ doc: { ...first, view: { x: 9, y: 9, zoom: 2 } } }), false);
  // Typing joins into one step, until there is a pause.
  h.push({ doc: typed('a') }, 'b1.text');
  now += 100;
  h.push({ doc: typed('ab') }, 'b1.text');
  now += 5000;
  h.push({ doc: typed('abc') }, 'b1.text');
  assert.equal(h.undo().doc.boxes[0].settings.text, 'ab');
  assert.deepEqual(h.undo().doc, first);
  assert.equal(h.undo(), null);
  assert.equal(h.redo().doc.boxes[0].settings.text, 'ab');
  // A new change drops what could be redone, and never joins across an undo.
  h.push({ doc: typed('ax'), selected: ['b1'] }, 'b1.text');
  assert.equal(h.canRedo, false);
  assert.equal(h.undo().doc.boxes[0].settings.text, 'ab');
  assert.deepEqual(h.redo().selected, ['b1']);
});

test('undo keeps a bounded number of steps', () => {
  const h = createUndo({ doc: docOf([]) }, { key: D.contentKey });
  for (let i = 0; i < 400; i++) h.push({ doc: docOf([box('b1', 'text', { text: String(i) })]) });
  let steps = 0;
  while (h.undo()) steps += 1;
  assert.ok(steps > 100 && steps <= 200, String(steps));
});

const best = (query) => catalogue.boxes.map((type) => ({ type, score: boxScore(type, query) }))
  .filter((x) => x.score !== null).sort((a, b) => a.score - b.score).map((x) => x.type.id);

test('the box search puts the name first and finds other words for it', () => {
  for (const type of catalogue.boxes) assert.equal(best(type.title)[0], type.id, type.title);
  assert.ok(best('llm').length > 0);
  assert.deepEqual(best('no such thing at all'), []);
  assert.equal(best('').length, catalogue.boxes.length);
});

test('a dropped wire offers only boxes it can go to, and the best socket of each', () => {
  const all = boxChoices(catalogue);
  assert.equal(all.flatMap((g) => g.options).length, catalogue.boxes.length);
  assert.deepEqual(all.map((g) => g.label), catalogue.categories.filter((c) => catalogue.boxes.some((b) => b.category === c)));
  for (const side of ['output', 'input']) {
    for (const kind of ['text', 'number', 'toggle', 'list', 'data', 'any']) {
      const offered = boxChoices(catalogue, { side, kind }).flatMap((g) => g.options);
      assert.ok(offered.length, `${side} ${kind}`);
      for (const { socket } of offered) {
        assert.ok(side === 'output' ? D.kindFits(kind, socket.kind) : D.kindFits(socket.kind, kind));
      }
    }
  }
  assert.equal(socketFor(catalogue, catalogue.byId.get('note'), { side: 'output', kind: 'text' }), null);
  assert.equal(socketFor(catalogue, catalogue.byId.get('loop'), { side: 'output', kind: 'list' }).kind, 'list');
});

const press = (key, more = {}) => wfCommand({ key, ctrlKey: false, shiftKey: false, altKey: false, metaKey: false, ...more });

test('keys do what the list of shortcuts says', () => {
  for (const [command, keys] of WF_KEYS) {
    for (const combo of keys) {
      const parts = combo.split('+');
      const key = combo.endsWith('+') ? '+' : parts.at(-1);
      const got = press(key, { ctrlKey: parts.includes('Ctrl'), altKey: parts.includes('Alt'), shiftKey: parts.includes('Shift') });
      assert.equal(got, command, combo);
    }
  }
  const flat = WF_KEYS.flatMap(([, keys]) => keys);
  assert.equal(new Set(flat).size, flat.length, 'no key does two things');
  assert.equal(press('ArrowLeft', { shiftKey: true }), 'left');
  assert.equal(press('+', { ctrlKey: true, shiftKey: true }), 'zoomIn');
  assert.equal(press('?', { shiftKey: true }), 'help');
  assert.equal(press('a', { isComposing: true }), null);
  assert.equal(press('q'), null);
  assert.equal(press('k', { ctrlKey: true }), null, 'the command palette keeps its key');
  assert.equal(wfKeyOf('run'), 'Ctrl+Enter');
  assert.ok(wfShortcutList().every(([, rows]) => rows.length && rows.every(([k, what]) => k && what)));
});

const event = (seq, type, more = {}) => ({ type, seq, run: 'run-1', workflow: 'wf-1', ...more });

test('a run is put together from its events', () => {
  let run = runFrom({ run: 'run-1', workflow: 'wf-1', seq: 0, boxes: { a: { state: 'waiting' }, b: { state: 'waiting' } } });
  const go = (e) => { const r = applyRunEvent(run, e); run = r.run; return r; };
  assert.equal(go(event(1, 'box', { box: 'a', state: 'running', fresh: true })).changed, 'a');
  go(event(2, 'text', { box: 'a', text: 'Hel' }));
  go(event(3, 'text', { box: 'a', text: 'lo' }));
  assert.equal(run.boxes.get('a').text, 'Hello');
  go(event(4, 'request', { box: 'a', requests: 1 }));
  go(event(5, 'box', { box: 'a', state: 'done', ms: 1200, text: null, outputs: { text: { kind: 'text', text: 'Hello', chars: 5 } } }));
  assert.equal(run.boxes.get('a').text, undefined, 'null takes a field away');
  assert.deepEqual(runProgress(run), { done: 1, of: 2 });
  assert.equal(go(event(5, 'text', { box: 'a', text: 'again' })).run, run, 'an event already seen changes nothing');
  assert.equal(run.boxes.get('a').text, undefined);
  // Around again in a loop: everything goes but the count of what was sent.
  go(event(6, 'box', { box: 'a', state: 'running', fresh: true }));
  assert.deepEqual(run.boxes.get('a'), { requests: 1, state: 'running' });
  go(event(7, 'ask', { ask: { id: 'q', box: 'b', kind: 'approve' } }));
  assert.ok(isRunning(run) && run.ask);
  go(event(8, 'done', { outcome: 'stopped', ms: 5 }));
  assert.equal(isRunning(run), false);
  assert.equal(run.ask, null);
  assert.equal(run.boxes.get('a').state, 'stopped');
});

test('a missed event or another run asks for the whole state', () => {
  const held = () => runFrom({ run: 'run-1', workflow: 'wf-1', seq: 3, boxes: {} });
  assert.equal(applyRunEvent(held(), event(5, 'log', { line: {} })).run, null);
  assert.equal(applyRunEvent(held(), { ...event(4, 'log'), run: 'run-2' }).run, null);
  assert.equal(applyRunEvent(null, event(1, 'start')).run, null);
  assert.equal(runFrom(null), null);
});

test('states and values are put in words', () => {
  assert.equal(stateLine({ state: 'reused', note: 'last answer used again' }), 'Unchanged · last answer used again');
  assert.equal(stateLine(undefined), '');
  assert.equal(stateLine({ state: 'failed', error: 'No model.' }), 'Failed: No model.');
  assert.equal(stateLine({ state: 'running', progress: { done: 2, of: 5 } }), 'Running, 2 of 5');
  assert.equal(stateLine({ state: 'done', ms: 2400 }), 'Done · 2.4 s');
  assert.equal(tookText(75_000), '1 min 15 s');
  assert.deepEqual(wireCard('text', null), { title: 'Text', text: null });
  assert.deepEqual(wireCard('any', { kind: 'list', items: 1, text: '["a"]', chars: 5 }), { title: 'List · 1 item', text: '["a"]' });
  assert.deepEqual(wireCard('text', { kind: 'text', text: '', chars: 0 }), { title: 'Text · 0 characters', text: '(empty)' });
});

test('a text full of brackets is read at once, with the same limit as in the core', () => {
  const began = Date.now();
  for (const piece of ['{{a', '{{', '{{é ']) {
    assert.deepEqual(D.slotsOf(`${piece.repeat(Math.floor(200_000 / piece.length))}${' '.repeat(200)}}}`), []);
  }
  assert.ok(Date.now() - began < 1500, `${Date.now() - began} ms`);
  const padded = (n) => `{{${'\u2003'.repeat(n)}a}}`;
  assert.equal(D.slotsOf(padded(129)).length, 1);
  assert.equal(D.slotsOf(padded(130)).length, 0);
});
