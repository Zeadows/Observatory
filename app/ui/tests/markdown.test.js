// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// Markdown parser hardening (review 07 G1 and G5, stage S2a): linear time on adversarial
// input, a live renderer that cannot hog the page, and one link check for every kind of link.
// The ordinary rendering cases stay in chat.test.js and security.test.js, unchanged.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { parseMarkdown, parseInline, matchHeading } from '../js/chat/markdown.js';
import { pageText } from '../js/chat/attachfmt.js';
import { chatMarkdown } from '../js/chat/exportfmt.js';
import { attrAllowed } from '../js/chat/preview-allowlist.js';
import { refusedFoldersText } from '../js/chat/toolfmt.js';
import { parentFolder } from '../js/settings/datafmt.js';

const repeat = (unit, size) => unit.repeat(Math.ceil(size / unit.length)).slice(0, size);

/**
 * Inputs that were quadratic before (07 measured 40 KB of `[` at 1.8 s), plus their cousins.
 * Each builds a string of about `size` characters.
 */
const CORPUS = {
  'open brackets': (n) => repeat('[', n),
  'bracket words': (n) => repeat('[a ', n),
  'image openers': (n) => repeat('![', n),
  'images without targets': (n) => repeat('![a](', n),
  'link with an open target': (n) => repeat('[x](', n),
  'nested brackets': (n) => repeat('[[a](', n),
  'open parentheses': (n) => repeat('(', n),
  'unclosed titles': (n) => repeat('[a](b "', n),
  'closing brackets': (n) => repeat(']', n),
  'underscore words': (n) => repeat('_a ', n),
  'underscore inside words': (n) => repeat('._a_b', n),
  'star words': (n) => repeat('*a ', n),
  'double stars': (n) => repeat('**a ', n),
  'tildes': (n) => repeat('~~a ', n),
  'mixed delimiters': (n) => repeat('[*_~`a', n),
  'escaped brackets': (n) => repeat('\\[', n),
  'backticks': (n) => repeat('`', n),
  'backtick runs, longest first': (n) =>
    Array.from({ length: 2000 }, (_, k) => '`'.repeat(2000 - k) + 'a').join('').slice(0, n),
  'angle autolinks without an end': (n) => repeat('<http:a ', n),
  'bare links': (n) => repeat(' http://x', n),
  'bare links that never become valid': (n) => repeat('(http://.', n),
  'a link ending in punctuation': (n) => 'http://a' + repeat('.', n) + 'x',
  'a link ending in alternating punctuation': (n) => 'see http://a' + repeat('.)', n) + 'b',
  'one long fence line': (n) => '```' + repeat('a', n) + '`',
  'table then a line of spaces': (n) => 'a|b\n' + ' '.repeat(n) + 'x',
  'a long separator row': (n) => 'a|b\n|' + repeat('-|', n) + 'x',
  'a table of empty rows': (n) => 'a|b\n-|-\n' + repeat('|\n', n),
  'a very wide table': (n) => repeat('a|', n / 3) + '\n' + repeat('-|', n / 3) + '\n' + repeat('|\n', n / 3),
  'heading of spaces': (n) => '# ' + ' '.repeat(n) + 'x',
  // S2a review: the old HEADING regex was cubic on these (3,200 spaces took 8 s; 100,000
  // hashes 18 s), and the hard-break trim `/ +$/` quadratic (100,000 spaces took 6 s).
  'heading text, a run of spaces, more text': (n) => '# a' + ' '.repeat(n) + 'b',
  'heading text, a run of tabs, more text': (n) => '## a' + '\t'.repeat(n) + 'b',
  'heading then a run of hashes': (n) => '# ' + '#'.repeat(n) + 'x',
  'seven hashes then spaces': (n) => '#######' + ' '.repeat(n) + 'x',
  'heading closing hashes then text': (n) => '# a ' + repeat('# ', n) + 'x',
  'many headings of spaces': (n) => repeat('# a' + ' '.repeat(200) + 'b\n', n),
  'hard break after a run of spaces': (n) => 'x' + ' '.repeat(n) + 'x  \nx',
  'many hard breaks after spaces': (n) => repeat('x' + ' '.repeat(100) + 'x  \n', n),
  'a hard break after only spaces': (n) => ' '.repeat(n) + '  \nx',
  'heading of hashes': (n) => '# ' + repeat('# ', n) + 'x',
  'rule-like line': (n) => '-' + repeat(' -', n) + 'x',
  'deep list': (n) => repeat('- ', n) + 'x',
  'numbered list': (n) => repeat('1. ', n),
  'task list': (n) => repeat('- [ ] ', n),
  'deep quote': (n) => repeat('>', n),
  'many short lines with pipes': (n) => repeat('a|b\n', n),
  // S11: maths. Unclosed openers of every kind, closed maths, prices, and display blocks whose
  // closer never comes (an opener line must not scan the rest of the text each time).
  'dollar openers': (n) => repeat('$a ', n),
  'inline maths': (n) => repeat('$a$ ', n),
  'prices': (n) => repeat('$5 and $10 ', n),
  'double dollars': (n) => repeat('$$a ', n),
  'paren openers': (n) => repeat('\\(a ', n),
  'bracket openers': (n) => repeat('\\[a ', n),
  'maths in emphasis': (n) => repeat('*a $b*c$ ', n),
  'display openers on lines': (n) => repeat('\\[\nx\n', n),
  'dollar lines': (n) => repeat('$$ x\ny\n', n),
  'unclosed display then many lines': (n) => '$$\n' + repeat('x\n', n),
};

/** The best of three runs, in milliseconds (the first run also pays for compiling). */
function bestTime(fn) {
  let best = Infinity;
  for (let k = 0; k < 3; k++) {
    const t = performance.now();
    fn();
    best = Math.min(best, performance.now() - t);
  }
  return best;
}

// Two checks, so the result does not depend on how fast the machine is (CI runners are slower
// and noisier than a desktop): (1) growth: 16x the input may cost at most 48x the time (linear
// is ~16x; quadratic would be ~256x, so the gap leaves room for a garbage-collection pause or a
// busy runner), and anything flagged is measured twice more and fails only if it is over every
// time; (2) a generous absolute backstop for 100 KB. Below 5 ms the ratio is noise.
function growthProblem(make) {
  const small = make(25_000);
  const mid = make(100_000);
  const big = make(400_000);
  const tSmall = bestTime(() => parseMarkdown(small));
  const tMid = bestTime(() => parseMarkdown(mid));
  const tBig = bestTime(() => parseMarkdown(big));
  if (tMid >= 250) return `${tMid.toFixed(1)} ms at 100 KB`;
  if (tBig >= 5 && tBig > 48 * Math.max(tSmall, 0.5)) {
    return `${tSmall.toFixed(1)} ms -> ${tBig.toFixed(1)} ms for 16x the input`;
  }
  return null;
}

test('every adversarial input scales linearly and 100 KB parses well under a quarter second', () => {
  const slow = [];
  for (const [name, make] of Object.entries(CORPUS)) {
    let problem = growthProblem(make);
    for (let retry = 0; problem && retry < 2; retry++) problem = growthProblem(make);
    if (problem) slow.push(`${name}: ${problem}`);
  }
  assert.deepEqual(slow, [], 'over budget');
});

test('parse time grows linearly: 1 MB of each adversarial input stays under a second', () => {
  // The old parser took 1.8 s for 40 KB of `[`; quadratic growth would take minutes here.
  const slow = [];
  for (const [name, make] of Object.entries(CORPUS)) {
    const text = make(1_000_000);
    const t = performance.now();
    parseMarkdown(text);
    const ms = performance.now() - t;
    if (ms >= 1000) slow.push(`${name}: ${ms.toFixed(0)} ms`);
  }
  assert.deepEqual(slow, [], 'over budget');
});

test('adversarial input still renders its text: nothing is dropped', () => {
  const flat = (nodes) => nodes.map((n) => n.text ?? n.alt ?? flat(n.children ?? [])).join('');
  for (const unit of ['[', '[a ', '_a ', '*a ', '~~a ', 'a``']) {
    const text = repeat(unit, 5000);
    const [p] = parseMarkdown(text);
    assert.equal(p.type, 'paragraph', unit);
    assert.equal(flat(p.children).replace(/[*_~`]/g, ''), text.replace(/[*_~`]/g, '').trim(), unit);
  }
});

test('tables wider than 64 columns, or past 20,000 cells, are left as text', () => {
  const wide = `${repeat('a|', 65 * 2)}\n${repeat('-|', 65 * 2)}`;
  assert.notEqual(parseMarkdown(wide)[0].type, 'table');
  const ok = `${repeat('a|', 64 * 2 - 1)}\n${repeat('-|', 64 * 2 - 1)}`;
  assert.equal(parseMarkdown(ok)[0].type, 'table');
  const tall = parseMarkdown(`a|b\n-|-\n${repeat('1|2\n', 4 * 30_000)}`);
  assert.equal(tall[0].type, 'table');
  assert.ok((tall[0].rows.length + 1) * 2 <= 20_000, 'cells are capped');
  assert.ok(tall.length > 1, 'the rows past the cap still show, as text');
});

test('code spans close only on a run of the same length', () => {
  const [p] = parseMarkdown('a `` b ` c `` d ``` e');
  assert.deepEqual(p.children.map((n) => n.type), ['text', 'code', 'text']);
  assert.equal(p.children[1].text, 'b ` c');
  // An unmatched backtick stays text and no longer hides the emphasis around it.
  assert.deepEqual(parseInline('_`_ x').map((n) => n.type), ['em', 'text']);
});

// ---- the live renderer --------------------------------------------------------------------

/** Just enough DOM for render.js: elements with children, text and attributes. */
function fakeDocument() {
  class FakeNode {
    constructor(tag) {
      this.tagName = tag?.toUpperCase();
      this.children = [];
      this.parent = null;
      this.dataset = {};
      this.attrs = {};
      this.textContent = '';
      this.className = '';
    }
    append(...nodes) {
      for (const n of nodes) {
        n.parent = this;
        this.children.push(n);
      }
    }
    replaceWith(node) {
      const list = this.parent.children;
      node.parent = this.parent;
      list[list.indexOf(this)] = node;
    }
    remove() {
      const list = this.parent.children;
      list.splice(list.indexOf(this), 1);
    }
    setAttribute(k, v) {
      this.attrs[k] = v;
    }
    get text() {
      return this.textContent + this.children.map((c) => c.text).join('');
    }
  }
  return {
    createElement: (tag) => new FakeNode(tag),
    createTextNode: (text) => Object.assign(new FakeNode(), { textContent: text }),
  };
}

test('the live renderer stays within budget on a growing 200 KB reply, and shows the end', async () => {
  globalThis.document ??= fakeDocument();
  const { LiveMarkdown } = await import('../js/chat/render.js');
  // A long reply: paragraphs, lists, code and degenerate bracket runs, as a looping model writes.
  const chunk = 'Some words with a [link](https://example.com) and `code`.\n\n- item\n- item\n\n'
    + '```js\nlet a = 1;\n```\n\n' + '['.repeat(400) + '\n\n';
  const full = repeat(chunk, 200_000);
  const timers = [];
  const md = new LiveMarkdown({
    now: () => performance.now(),
    later: (fn) => timers.push(fn),
    cancel: () => {},
  });
  const t = performance.now();
  for (let k = 1; k <= 1000; k++) md.update(full.slice(0, Math.round((full.length * k) / 1000)));
  const ms = performance.now() - t;
  assert.ok(ms < 2000, `1,000 updates took ${ms.toFixed(0)} ms`);
  // A text skipped while waiting is drawn when the wait ends.
  while (md.text !== full && timers.length) timers.shift()();
  assert.equal(md.text, full, 'the last text is shown');
});

test('a cheap live update is never delayed', async () => {
  globalThis.document ??= fakeDocument();
  const { LiveMarkdown } = await import('../js/chat/render.js');
  let clock = 0;
  const md = new LiveMarkdown({ now: () => clock, later: () => assert.fail('no wait expected'), cancel: () => {} });
  for (const text of ['Hel', 'Hello', 'Hello **wor', 'Hello **world**']) {
    md.update(text);
    assert.equal(md.text, text);
    clock += 16;
  }
});

test('an expensive live update makes the next one wait, then draws the latest text', async () => {
  globalThis.document ??= fakeDocument();
  const { LiveMarkdown } = await import('../js/chat/render.js');
  let clock = 0;
  const timers = [];
  const md = new LiveMarkdown({
    // Every read of the clock moves it on 10 ms: each update "costs" 10 ms.
    now: () => (clock += 10),
    later: (fn, ms) => timers.push({ fn, ms }),
    cancel: () => {},
  });
  md.update('one');
  assert.equal(md.text, 'one');
  md.update('two');
  md.update('three');
  assert.equal(md.text, 'one', 'skipped while waiting');
  assert.equal(timers.length, 1, 'one timer for the wait');
  assert.ok(timers[0].ms > 0 && timers[0].ms <= 1000);
  clock += 1000;
  timers.shift().fn();
  assert.equal(md.text, 'three', 'the latest text is drawn when the wait ends');
});

// ---- one link check for every kind of link (07 G5) -----------------------------------------

test('look-alike hosts are marked in bare, <…> and Markdown links', () => {
  const link = (src) => parseInline(src).find((n) => n.type === 'link');
  for (const src of [
    'see https://pаypal.com/login', // Cyrillic а
    'see <https://pаypal.com/login>',
    '[https://pаypal.com](https://pаypal.com)',
    '[pаypal.com](https://evil.example/)',
    'see http://2130706433/', // a numeric address that opens 127.0.0.1
  ]) {
    const l = link(src);
    assert.equal(l.deceptive, true, src);
    assert.equal(l.mismatch, true, src);
    assert.ok(l.host, src);
  }
  assert.equal(link('see https://pаypal.com/').host, 'xn--pypal-4ve.com', 'the host is shown as the browser sees it');
  // Ordinary links stay calm.
  for (const src of ['see https://example.com/a', 'see <https://www.example.com/>', 'see HTTPS://Example.com/x']) {
    assert.equal(link(src).mismatch, undefined, src);
  }
});

test('a link inside link words is flattened: one link node, opening the real target', () => {
  const nodes = parseInline('[https://a.example](https://b.example)');
  assert.equal(nodes.length, 1);
  assert.equal(nodes[0].type, 'link');
  assert.equal(nodes[0].href, 'https://b.example/');
  assert.deepEqual(nodes[0].children, [{ type: 'text', text: 'https://a.example' }]);
  assert.equal(nodes[0].deceptive, true);
  const inner = parseInline('[see [x](https://a.example) and <https://c.example>](https://b.example)')[0];
  assert.equal(inner.type, 'link');
  assert.ok(inner.children.every((n) => n.type === 'text'), JSON.stringify(inner.children));
  // An image inside link words is a reference only, never a second link.
  const img = parseInline('[![i](https://a.example/c.png)](https://b.example)')[0].children[0];
  assert.equal(img.type, 'image');
  assert.equal(img.href, null);
});

test('the heading scan matches exactly what the old heading regex matched', () => {
  // The old pattern (cubic on long lines), run here only on short strings.
  const OLD = /^ {0,3}(#{1,6})(?:\s+(.*?))?\s*#*\s*$/;
  const old = (line) => {
    const m = line.match(OLD);
    return m ? { level: m[1].length, text: m[2] || '' } : null;
  };
  // Every string of up to 6 characters over an alphabet with the interesting cases, plus
  // random longer ones.
  const alphabet = [' ', '#', 'a', '\t', '\u00a0', '\u2028', '\\'];
  let checked = 0;
  const check = (s) => {
    assert.deepEqual(matchHeading(s), old(s), JSON.stringify(s));
    checked++;
  };
  const walk = (prefix, left) => {
    check(prefix);
    if (left) for (const c of alphabet) walk(prefix + c, left - 1);
  };
  walk('', 6);
  let seed = 7;
  const rand = (k) => ((seed = (seed * 1103515245 + 12345) % 2 ** 31) % k);
  for (let k = 0; k < 20000; k++) {
    let s = ' '.repeat(rand(5)) + '#'.repeat(rand(9));
    for (let len = rand(24); len > 0; len--) s += alphabet[rand(alphabet.length)];
    check(s);
  }
  assert.ok(checked > 100000);
  for (const [line, want] of [
    ['# Title', { level: 1, text: 'Title' }],
    ['###### six ###', { level: 6, text: 'six' }],
    ['####### seven', null],
    ['#######', { level: 6, text: '' }],
    ['####### ', { level: 6, text: '' }],
    ['####### #', null],
    ['#hash', null],
    ['    # code', null],
    ['# foo#', { level: 1, text: 'foo' }],
    ['# a # b', { level: 1, text: 'a # b' }],
  ]) assert.deepEqual(matchHeading(line), want, line);
});

test('the other text helpers that read model or imported text are linear too', () => {
  // S2a review sweep: each was a `run+$`-style regex that restarted at every character of a
  // long inner run (quadratic: 100,000 characters took 5-7 s each).
  const n = 100_000;
  const sp = ' '.repeat(n);
  const cases = {
    'PDF page text (trailing spaces before a break)': () => pageText([{ str: `a${sp}x`, hasEOL: true }, { str: 'b' }]),
    'chat export (a run of blank lines)': () =>
      chatMarkdown({ title: 't', messages: [{ role: 'assistant', content: `a${'\n'.repeat(n)}x` }] }),
    'preview picture address (spaces inside)': () => attrAllowed('img', 'src', `data:${sp}x`),
    'preview url(#id) reference (spaces before junk)': () => attrAllowed('path', 'fill', `url(#a)${sp}!`, true),
    'refused folder reason (full stops inside)': () =>
      refusedFoldersText([{ path: 'C:\\x', reason: `a${'.'.repeat(n)}x` }]),
    'parent folder (separators inside)': () => parentFolder(`C:${'\\'.repeat(n)}x\\`),
  };
  const slow = [];
  for (const [name, run] of Object.entries(cases)) {
    const ms = bestTime(run);
    if (ms >= 50) slow.push(`${name}: ${ms.toFixed(1)} ms`);
  }
  assert.deepEqual(slow, [], 'over budget');
  // Same results as before.
  assert.equal(pageText([{ str: 'a \t ', hasEOL: true }, { str: 'b  ' }]), 'a\nb');
  assert.equal(pageText([{ str: 'a', hasEOL: true }, { str: '', hasEOL: true }, { str: '', hasEOL: true }, { str: 'b' }]), 'a\n\nb');
  assert.ok(chatMarkdown({ title: 't', messages: [{ role: 'user', content: 'hi\n\n\n' }] }).endsWith('hi\n'));
  assert.equal(attrAllowed('img', 'src', ' \u0001data:image/png;base64,AA \t'), true);
  assert.equal(attrAllowed('img', 'src', '\u00a0data:image/png;base64,AA'), false);
  assert.equal(attrAllowed('path', 'fill', 'url(#a) none', true), true);
  assert.equal(attrAllowed('path', 'fill', 'url(#a) no-repeat', true), false);
  assert.equal(attrAllowed('path', 'fill', 'url(#a)  !', true), false);
  assert.match(refusedFoldersText([{ path: 'C:\\x', reason: 'Not allowed。.' }]), /\(Not allowed\)/);
  assert.equal(parentFolder('C:\\data\\settings.json\\\\'), 'C:\\data');
});
