// How a workflow is shown: words that fit, a setting's value in words, numbers, colours, the small
// map and the list. The drawing itself is not under test here.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { clipLine, lightMarkdown, wrapLines } from '../js/workflows/wftext.js';
import { fadeColour, mixColour, readPalette, WF_COLOURS } from '../js/workflows/wftheme.js';
import { numberText, stepNumber } from '../js/workflows/wffield.js';
import { describeSetting } from '../js/workflows/wfsources.js';
import { optionWords } from '../js/workflows/wfdialogs.js';
import { workflowFacts } from '../js/workflows/wfhome.js';
import { mapFrame } from '../js/workflows/wfminimap.js';

const letters = (s) => s.length; // every character one wide

test('words break at spaces, long words inside, and nothing is lost', () => {
  assert.deepEqual(wrapLines('one two three', 7, letters), { lines: ['one two', 'three'], cut: false });
  assert.deepEqual(wrapLines('abcdefgh', 3, letters).lines, ['abc', 'def', 'gh']);
  assert.deepEqual(wrapLines('a\n\nb', 9, letters).lines, ['a', '', 'b']);
  assert.deepEqual(wrapLines('a b c d', 1, letters, 2), { lines: ['a', 'b'], cut: true });
  const long = 'word '.repeat(500).trim();
  assert.equal(wrapLines(long, 23, letters).lines.join(' '), long);
  assert.ok(wrapLines(long, 23, letters).lines.every((l) => l.length <= 23));
  assert.equal(wrapLines('😀😀', 1, letters).lines.join(''), '😀😀');
  assert.ok(wrapLines('😀😀', 1, letters).lines.every((l) => !/^[\udc00-\udfff]/.test(l)));
});

test('a huge paragraph is only measured as far as it is shown', () => {
  let measured = 0;
  wrapLines('x'.repeat(1_000_000), 40, (s) => { measured += s.length; return s.length; }, 5);
  assert.ok(measured < 50_000, String(measured));
});

test('a line that is too long ends in an ellipsis and fits', () => {
  assert.equal(clipLine('short', 9, letters), 'short');
  assert.equal(clipLine('a longer name', 6, letters), 'a lon…');
  assert.equal(clipLine('abc', 1, letters), '…');
});

test('Markdown becomes plain styled lines', () => {
  assert.deepEqual(lightMarkdown('# Title\n\n- **one** `two`\n  2. [link](https://example.com)\n> said\n```\n# code\n```'), [
    { text: 'Title', style: 'head', indent: 0 }, { text: '', style: 'plain', indent: 0 },
    { text: '• one two', style: 'item', indent: 0 }, { text: '2. link', style: 'item', indent: 1 },
    { text: 'said', style: 'quote', indent: 1 }, { text: '# code', style: 'code', indent: 0 },
  ]);
  assert.equal(lightMarkdown('2 * 3 * 4 and snake_case_name')[0].text, '2 * 3 * 4 and snake_case_name');
  assert.equal(lightMarkdown('x\n'.repeat(9), 4).length, 4);
});

test('numbers step inside their limits without rounding noise', () => {
  const s = { min: 0, max: 1, step: 0.1 };
  assert.equal(stepNumber(s, 0.1, 2), 0.3);
  assert.equal(stepNumber(s, 0.9, 5), 1);
  assert.equal(stepNumber(s, 0.1, -5), 0);
  assert.equal(numberText({ step: 0.1 }, 0.1 + 0.2), '0.3');
  assert.equal(numberText({ step: 1 }, 20), '20');
});

test('a setting says what is chosen, what is not, and what is gone', () => {
  const known = { picks: { p1: { name: 'garden', path: 'D:\\notes\\garden' } }, defaultModel: 'qwen3:8b', models: [{ name: 'qwen3:8b' }], collections: [{ id: 'c1', name: 'Manuals' }], chats: [] };
  const say = (field, value, more = {}) => describeSetting({ field, ...more }, value, known);
  assert.deepEqual(say('folder', { pick: 'p1' }), { text: 'garden', title: 'D:\\notes\\garden' });
  assert.equal(say('folder', null).missing, true);
  assert.deepEqual(say('folder', { pick: 'from-elsewhere' }), { text: 'Choose again…', missing: true });
  assert.equal(say('model', '').quiet, true);
  assert.equal(say('model', 'qwen3:8b').missing, false);
  assert.equal(say('model', 'gone:1b').missing, true);
  assert.equal(say('collections', ['c1']).text, 'Manuals');
  assert.equal(say('collections', ['c1', 'c9']).missing, true);
  assert.equal(say('chat', 'x').missing, true);
  assert.equal(say('text', 'two\nlines').text, 'two ⏎ lines');
  assert.equal(say('choice', 'b', { options: [['a', 'First'], ['b', 'Second']] }).text, 'Second');
});

test('colours come from the theme, and a value I can’t read falls back', () => {
  assert.equal(mixColour('#000000', '#ffffff', 0.5), 'rgb(128, 128, 128)');
  assert.equal(fadeColour('#ff0000', 0.5), 'rgba(255, 0, 0, 0.5)');
  const P = readPalette((name) => ({ '--bg': '#ffffff', '--text': 'nonsense', '--code-string': '#112233' }[name] ?? ''));
  assert.equal(P.canvas, '#ffffff');
  assert.equal(P.text, '#e6e8eb');
  assert.equal(P.kinds.text, '#112233');
  // Every theme file token the canvas uses exists, or the canvas would not follow the theme.
  const css = ['tokens.css', 'app.css'].map((f) => readFileSync(new URL(`../css/${f}`, import.meta.url), 'utf8')).join('');
  const used = new Set(WF_COLOURS.map(([, , t]) => t));
  readPalette((name) => { used.add(name); return ''; });
  for (const name of used) assert.ok(css.includes(`${name}:`), name);
});

test('the small map holds everything and the part on screen', () => {
  const all = { x: 0, y: 0, w: 1000, h: 400 };
  for (const view of [{ x: 100, y: 50, w: 300, h: 200 }, { x: -5000, y: 900, w: 300, h: 200 }]) {
    const f = mapFrame(all, view, 190, 124);
    for (const r of [all, view]) {
      assert.ok((r.x - f.x) * f.scale >= 7.9 && (r.x + r.w - f.x) * f.scale <= 182.1);
      assert.ok((r.y - f.y) * f.scale >= 7.9 && (r.y + r.h - f.y) * f.scale <= 116.1);
    }
  }
});

test('the list says how many boxes, when it changed and how the last run went', () => {
  const now = new Date('2026-05-02T12:00:00Z');
  const w = { state: 'ok', boxes: 1, updatedAt: '2026-05-02T11:00:00Z', lastRun: { outcome: 'failed', startedAt: '2026-05-02T11:30:00Z' } };
  assert.match(workflowFacts(w, now), /^1 box · changed .+ · failed .+$/);
  assert.match(workflowFacts({ ...w, boxes: 3, lastRun: null }, now), /^3 boxes · changed [^·]+$/);
  assert.equal(workflowFacts({ state: 'newer', reason: 'Newer.' }), 'Newer.');
});

test('the canvas library is loaded only when a workflow opens', () => {
  const files = (dir) => readdirSync(new URL(dir, import.meta.url), { withFileTypes: true })
    .flatMap((e) => (e.isDirectory() ? files(`${dir}${e.name}/`) : e.name.endsWith('.js') ? [`${dir}${e.name}`] : []));
  const naming = files('../js/').filter((f) => readFileSync(new URL(f, import.meta.url), 'utf8').includes('litegraph.es.js'));
  assert.deepEqual(naming, ['../js/pages/workflows.js']);
  const page = readFileSync(new URL('../js/pages/workflows.js', import.meta.url), 'utf8');
  assert.match(page, /import\(LITEGRAPH_SRC\)/);
  assert.doesNotMatch(page, /from '[^']*litegraph/);
  assert.doesNotMatch(readFileSync(new URL('../index.html', import.meta.url), 'utf8'), /litegraph/);
});

test('the options of a request read the same for Ollama and for my own server', () => {
  const messages = [{ role: 'user', content: 'Hi' }];
  assert.equal(optionWords({ model: 'm', messages, stream: true }), '');
  assert.equal(
    optionWords({ model: 'm', messages, stream: true, think: false, options: { temperature: 0.2 }, format: {} }),
    'temperature 0.2 · think false · answer in the fields’ form',
  );
  assert.equal(
    optionWords({ model: 'm', messages, stream: true, stream_options: {}, temperature: 0.2, chat_template_kwargs: { enable_thinking: false }, response_format: {} }),
    'temperature 0.2 · think false · answer in the fields’ form',
  );
});
