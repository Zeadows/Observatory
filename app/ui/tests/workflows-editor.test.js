// The workflow editor as a whole, on the real canvas library: undo, typing, groups, copy and paste
// between workflows, the first look, and what a press does from afar.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import * as D from '../js/workflows/wfdoc.js';
import { steadyTail } from '../js/workflows/wftext.js';
import { settle, stageEditor, starter } from './wf-stage.js';

const box = (id, type, settings = {}, more = {}) => ({ id, type, x: 0, y: 0, w: 260, h: 0, settings, ...more });
const wire = (id, from, to) => ({ id, from, to });
const docOf = (boxes, wires = [], more = {}) => ({
  format: D.WF_FORMAT, version: 1, id: 'wf-1', name: 'Test', description: 'First', boxes, wires, points: [], groups: [],
  view: { ...D.DEFAULT_VIEW, x: -10, y: -40 }, ...more,
});
const pair = () => docOf(
  [box('b1', 'text', { text: 'Hi' }), box('b2', 'template', { text: 'Say {{name}}' }, { x: 400 })],
  [wire('w1', ['b1', 'text'], ['b2', 'slot.name'])],
);
const grouped = () => docOf([box('b1', 'text', { text: 'in' }, { x: 40, y: 60 }), box('b2', 'text', { text: 'out' }, { x: 900 })], [], {
  groups: [{ id: 'g1', title: 'All', color: 'blue', x: 0, y: 0, w: 400, h: 320 }, { id: 'g2', title: 'Inner', color: 'red', x: 20, y: 25, w: 340, h: 260 }],
});

const stage = await stageEditor();
const { editor, canvas, told } = stage;
const say = async (command) => {
  editor.command(command);
  await settle();
};
const wiresNow = () => editor.doc().wires.map((w) => `${w.from.join('.')}>${w.to.join('.')}`);

test('a document that is loaded and saved is the same, and every edit can be undone and done again', async () => {
  for (const name of ['ask-knowledge', 'draft-critique', 'fields-table', 'folder-report', 'sort-files']) {
    const first = { id: 'wf-1', points: [], ...starter(name) };
    await stage.open(first);
    const loaded = editor.doc();
    await stage.open(loaded);
    assert.deepEqual(editor.doc().wires, loaded.wires, name);
    assert.deepEqual(editor.doc().boxes, loaded.boxes, name);
    assert.equal(loaded.wires.length, first.wires.length, name);
  }
  await stage.open(pair());
  const states = [stage.facts()];
  const edits = [
    () => stage.type('b1', 'text', 'Hello', true),
    () => { editor.select(['b1']); editor.command('right'); },
    () => editor.describe('Second'),
    () => editor.connect(null, '', 'b2', 'slot.name'),
    () => { editor.select(['b1']); editor.command('delete'); },
    () => editor.setTitle('b2', 'Greeting'),
  ];
  for (const edit of edits) {
    edit();
    await settle();
    states.push(stage.facts());
  }
  assert.equal(new Set(states).size, states.length);
  for (let i = states.length - 2; i >= 0; i--) {
    await say('undo');
    assert.equal(stage.facts(), states[i], `back to ${i}`);
  }
  assert.equal(editor.canUndo(), false);
  for (let i = 1; i < states.length; i++) {
    await say('redo');
    assert.equal(stage.facts(), states[i], `forward to ${i}`);
  }
  assert.equal(editor.canRedo(), false);
});

test('undo gives back what the workflow is about, and goes on from there', async () => {
  await stage.open(pair());
  stage.type('b1', 'text', 'Changed', true);
  await settle();
  editor.describe('Second');
  await settle();
  await say('undo');
  assert.equal(editor.description(), 'First');
  await say('undo');
  assert.equal(stage.node('b1').box.settings.text, 'Hi');
});

test('renaming a wired name with a pause is one step, never a wire to nowhere', async () => {
  await stage.open(pair());
  const start = stage.facts();
  for (const text of ['Say {{nam}}', 'Say {{', 'Say {{who}}']) {
    stage.type('b2', 'text', text);
    await settle();
    const now = editor.doc();
    for (const w of now.wires) {
      const to = now.boxes.find((b) => b.id === w.to[0]);
      assert.ok(D.socketsOf(stage.catalogue, to).inputs.some((s) => s.id === w.to[1]), `${text}: ${w.to}`);
    }
  }
  stage.type('b2', 'text', 'Say {{who}}', true);
  await settle();
  assert.deepEqual(wiresNow(), ['b1.text>b2.slot.who']);
  const end = stage.facts();
  await say('undo');
  assert.equal(stage.facts(), start);
  assert.equal(editor.canUndo(), false);
  await say('redo');
  assert.equal(stage.facts(), end);
});

test('undo in the middle of typing takes back all of it', async () => {
  await stage.open(pair());
  const start = stage.facts();
  stage.type('b2', 'text', 'Say {{na}}');
  await settle();
  await say('undo');
  assert.equal(stage.facts(), start);
});

test('a step that did not load whole is kept as it loaded, so undo is never stuck', async () => {
  await stage.open(pair());
  const { createUndo } = await import('../js/workflows/wfhistory.js');
  const undo = createUndo({ doc: 'a' }, { key: String });
  undo.push({ doc: 'broken' });
  undo.push({ doc: 'c' });
  assert.equal(undo.undo().doc, 'broken');
  undo.settle({ doc: 'mended' });
  assert.equal(undo.push({ doc: 'mended' }), false);
  assert.equal(undo.undo().doc, 'a');
  assert.equal(undo.redo().doc, 'mended');
  assert.equal(undo.redo().doc, 'c');
});

test('the arrow keys move a box once, however many selected groups it is in', async () => {
  for (const ids of [['b1', 'g1'], ['g1'], ['b1', 'g1', 'g2'], ['g1', 'g2']]) {
    await stage.open(grouped());
    editor.select(ids);
    await say('right');
    const { boxes, groups } = editor.doc();
    assert.deepEqual([boxes[0].x, boxes[1].x, groups[0].x, groups[1].x], [50, 900, 10, 30], ids.join());
  }
});

test('cutting a group takes the boxes that are copied with it', async () => {
  await stage.open(grouped());
  editor.select(['g1']);
  await say('cut');
  let now = editor.doc();
  assert.deepEqual([now.boxes.map((b) => b.id), now.groups.length], [['b2'], 0]);
  await say('paste');
  now = editor.doc();
  assert.deepEqual([now.boxes.length, now.groups.length], [2, 2]);
});

test('pasting twice without moving the mouse puts the second beside the first', async () => {
  await stage.open(pair());
  stage.editor.element.dispatchEvent(Object.assign(new Event('pointermove'), { clientX: 300, clientY: 300, canvasX: 300, canvasY: 300 }));
  editor.select(['b1']);
  await say('copy');
  await say('paste');
  await say('paste');
  const [, , one, two] = editor.doc().boxes;
  assert.ok(two.x - one.x >= 20 && two.y - one.y >= 20, JSON.stringify([one, two]));
});

test('in another workflow a paste is wired to nothing there and has no file of the first', async () => {
  const files = docOf([box('b1', 'text', { text: 'x' }), box('b2', 'save', { file: { pick: 'p1' }, how: 'add' }, { x: 400 })], [wire('w1', ['b1', 'text'], ['b2', 'text'])]);
  await stage.open(files);
  editor.select(['b2']);
  await say('copy');
  await say('pasteWired');
  assert.equal(editor.doc().wires.length, 2, 'the same workflow: wired as the original');
  assert.deepEqual(editor.doc().boxes[2].settings.file, { pick: 'p1' });
  told.again.length = 0;
  await stage.open(docOf([box('b1', 'text', { text: 'someone else' })], [], { id: 'wf-2' }));
  await say('pasteWired');
  const now = editor.doc();
  assert.deepEqual(now.wires, []);
  assert.deepEqual(now.boxes[1].settings, { how: 'add' });
  assert.deepEqual(told.again, [now.boxes[1].id]);
});

test('a double-click renames a group on its title only', async () => {
  await stage.open(grouped());
  const dbl = async (x, y) => {
    stage.page.body.children = [];
    editor.element.dispatchEvent(Object.assign(new Event('litegraph:canvas'), {
      detail: { subType: 'group-double-click', group: stage.group('g1'), originalEvent: { canvasX: x, canvasY: y, clientX: x, clientY: y } },
    }));
    await settle();
    return stage.page.body.children.map((x_) => x_.localName);
  };
  const title = await dbl(200, 10);
  const inside = await dbl(200, 200);
  assert.ok(title.includes('dialog') && !inside.includes('dialog') && inside.length > 0, JSON.stringify([title, inside]));
});

test('from afar a press on a box changes none of its settings', async () => {
  await stage.open(docOf([box('b1', 'toggle', { on: true })]));
  const at = () => {
    const node = stage.node('b1');
    node.arrange();
    const r = node.widgets[0].rect();
    const { scale, offset } = canvas.ds;
    return [(node.pos[0] + r.x + r.w / 2 + offset[0]) * scale, (node.pos[1] + r.y + r.h / 2 + offset[1]) * scale];
  };
  canvas.ds.scale = 1;
  await stage.click(...at());
  assert.notEqual(stage.node('b1').box.settings.on, true, 'close by it is switched');
  const before = JSON.stringify(stage.node('b1').box.settings);
  canvas.ds.scale = 0.3;
  await stage.click(...at());
  assert.equal(JSON.stringify(stage.node('b1').box.settings), before);
});

test('one turn of the wheel zooms by a fifth at most, with Ctrl too', async () => {
  await stage.open(pair());
  for (const ctrlKey of [false, true]) {
    for (const deltaY of [-120, 120, -5000]) {
      canvas.ds.scale = 1;
      canvas.processMouseWheel({ deltaY, deltaX: 0, deltaMode: 0, ctrlKey, shiftKey: false, clientX: 9, clientY: 9, preventDefault() {} });
      assert.ok(canvas.ds.scale > 0.8 && canvas.ds.scale < 1.23 && canvas.ds.scale !== 1, `${deltaY}: ${canvas.ds.scale}`);
    }
  }
});

test('an empty canvas says what to do, and one with boxes does not', async () => {
  const pen = { ...editor.element.getContext('2d') };
  const words = () => {
    pen.written = [];
    canvas.paintForeground(new Proxy(pen, { get: (o, k) => (k in o ? o[k] : () => {}) }));
    return pen.written.join(' ');
  };
  await stage.open(docOf([]));
  assert.match(words(), /Double-click to add a box, or pick a starter/);
  await stage.open(pair());
  assert.doesNotMatch(words(), /Double-click/);
});

test('every starter opens readable, with its note and first boxes in view, and nothing overlaps', async () => {
  for (const name of ['ask-knowledge', 'draft-critique', 'fields-table', 'folder-report', 'sort-files']) {
    await stage.open({ id: 'wf-1', points: [], ...starter(name) });
    const { scale, offset } = canvas.ds;
    assert.ok(scale >= D.READABLE_ZOOM, `${name}: ${scale}`);
    const nodes = stage.graph._nodes;
    for (const n of nodes) n.arrange();
    const rects = nodes.map((n) => [n.box.type, n.pos[0], n.pos[1] - 30, n.pos[0] + n.size[0], n.pos[1] + n.size[1]]);
    const width = Math.max(...rects.map((r) => r[3])) - Math.min(...rects.map((r) => r[1]));
    assert.ok(width <= 1166, `${name} is ${width} wide`);
    const seen = (r) => (r[1] + offset[0]) * scale >= 0 && (r[2] + offset[1]) * scale >= 0 && (r[3] + offset[0]) * scale <= 700 && (r[4] + offset[1]) * scale <= 640;
    assert.ok(rects.filter(seen).length >= 3 && seen(rects.find((r) => r[0] === 'note')), name);
    rects.forEach((a, i) => rects.slice(i + 1).forEach((b) => {
      assert.ok(a[3] + 20 <= b[1] || b[3] + 20 <= a[1] || a[4] + 20 <= b[2] || b[4] + 20 <= a[2], `${name}: ${a} and ${b}`);
    }));
  }
});

test('the first look is all of it, or where it begins without empty room beside it', () => {
  const near = D.firstView({ x: 0, y: 0, w: 400, h: 300 }, { x: 0, y: 0, w: 200, h: 100 }, 700, 640);
  assert.equal(near.zoom, 1);
  const big = D.firstView({ x: 0, y: 0, w: 9000, h: 3000 }, { x: 4000, y: 1000, w: 700, h: 500 }, 700, 640);
  assert.ok(big.zoom >= D.READABLE_ZOOM);
  assert.ok(Math.abs(big.x + 350 / big.zoom - 4350) < 1, 'its beginning is in the middle');
  assert.equal(D.firstView({ x: 0, y: 0, w: 9000, h: 3000 }, { x: 0, y: 0, w: 200, h: 100 }, 700, 640).x, -24);
});

test('an edit is told with the boxes it touched, and moving one touches none', async () => {
  await stage.open(pair());
  const last = () => [...told.changed.at(-1)].sort().join();
  stage.type('b1', 'text', 'More', true);
  await settle();
  assert.equal(last(), 'b1');
  editor.select(['b1']);
  await say('down');
  assert.equal(last(), '');
  editor.connect(null, '', 'b2', 'slot.name');
  await settle();
  assert.equal(last(), 'b1,b2');
});

test('a save waits for a pause, but no longer than five seconds', () => {
  assert.equal(D.saveDelay(1000, 1000), 800);
  assert.equal(D.saveDelay(1000, 5600), 400);
  assert.equal(D.saveDelay(1000, 9000), 0);
  const page = readFileSync(new URL('../js/pages/workflows.js', import.meta.url), 'utf8');
  assert.doesNotMatch(page, /setAttribute\('role', 'status'\)/, 'Saved and Saving are not read out at every edit');
  assert.match(page, /could not be saved[^\n]*assertive/);
});

test('text that is being written keeps its line breaks while it grows', () => {
  let text = '';
  const starts = new Set();
  for (let i = 0; i < 700; i++) {
    text += 'word ';
    const tail = steadyTail(text, 600);
    assert.ok(text.endsWith(tail) && tail.length >= Math.min(600, text.length));
    starts.add(text.length - tail.length);
  }
  assert.ok(starts.size <= 4, [...starts].join());
  const lines = `${'x'.repeat(1100)}\n${'y'.repeat(700)}`;
  assert.equal(steadyTail(lines, 600), 'y'.repeat(700));
});
