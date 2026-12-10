// S11: maths (KaTeX) and coloured code (Prism) in replies. Finding maths in Markdown, the limits,
// KaTeX's options and its untrusted commands, Prism's tokens turned into safe DOM, the language
// labels, the size cap, the worker's time limit, and the vendored files themselves.
// Run: node --test "app/ui/tests/*.test.js"
import { test } from 'node:test';
import assert from 'node:assert/strict';
import vm from 'node:vm';
import { createHash } from 'node:crypto';
import { readFileSync, readdirSync, statSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { join } from 'node:path';
import { parseMarkdown, parseInline, MAX_TEX_LENGTH, MAX_MATH_PER_MESSAGE } from '../js/chat/markdown.js';
import {
  codeLanguage, codeWithinLimits, tokenTree, treeText, TOKEN_CLASSES, PRISM_FILES, MAX_CODE_CHARS, MAX_CODE_LINES,
} from '../js/chat/codefmt.js';
import { messagePieces, joinPieces, pointIn, countMatches, findMatches } from '../js/chat/findfmt.js';
import { chatMarkdown } from '../js/chat/exportfmt.js';

const ui = fileURLToPath(new URL('..', import.meta.url));
const read = (p) => readFileSync(join(ui, p), 'utf8');

// ---- a small fake DOM (enough for richtext.js) ----------------------------------------------

class FakeNode {
  constructor(tag, text = '') {
    this.tagName = tag ? tag.toUpperCase() : null;
    this.childNodes = [];
    this.dataset = {};
    this.attrs = {};
    this.className = '';
    this.text = text;
    this.parent = null;
  }
  get textContent() {
    return this.tagName === null ? this.text : this.childNodes.map((c) => c.textContent).join('');
  }
  set textContent(t) {
    this.childNodes = [];
    if (this.tagName === null) this.text = t;
    else this.childNodes.push(new FakeNode(null, t));
  }
  append(...nodes) {
    for (const n of nodes) {
      if (n.fragment) this.childNodes.push(...n.childNodes);
      else this.childNodes.push(n);
    }
  }
  replaceChildren(...nodes) {
    this.childNodes = [];
    this.append(...nodes);
  }
  cloneNode() {
    return Object.assign(new FakeNode(this.tagName), { childNodes: [...this.childNodes], className: this.className });
  }
  set title(v) { this.attrs.title = v; }
  get title() { return this.attrs.title ?? ''; }
  removeAttribute(k) { delete this.attrs[k]; }
  /** Every element below, depth first. */
  all() {
    return this.childNodes.flatMap((c) => (c.tagName ? [c, ...c.all()] : []));
  }
}

const created = [];
globalThis.document ??= {};
Object.assign(globalThis.document, {
  createElement: (tag) => {
    created.push(tag);
    return new FakeNode(tag);
  },
  createTextNode: (t) => new FakeNode(null, t),
  createDocumentFragment: () => Object.assign(new FakeNode('#fragment'), { fragment: true }),
  querySelector: () => ({}), // "KaTeX's stylesheet is there"
});

const {
  mathElement, drawMath, colourTokens, colourCode, tokenize, drawAllNow, KATEX_OPTIONS, CODE_TIMEOUT_MS, WORKER_START_MS, RICHTEXT_CHANGED,
} = await import('../js/chat/richtext.js');

// ---- the real libraries, in sandboxes -------------------------------------------------------

function loadKatex() {
  const ctx = vm.createContext({});
  vm.runInContext(read('vendor/katex/katex.min.js'), ctx);
  return ctx.katex;
}

function loadPrism({ frozen = false } = {}) {
  const ctx = vm.createContext({});
  // As in the app's window (tauri.conf.json `freezePrototype`), the libraries must still start.
  if (frozen) vm.runInContext('Object.freeze(Object.prototype)', ctx);
  vm.runInContext('var Prism = { manual: true, disableWorkerMessageHandler: true };', ctx);
  for (const f of PRISM_FILES) vm.runInContext(read(`vendor/prism/prism-${f}.min.js`), ctx);
  return ctx.Prism;
}
const Prism = loadPrism();
const tokens = (text, lang) => JSON.parse(JSON.stringify(Prism.tokenize(text, Prism.languages[lang]))); // as the worker sends them

// ---- finding maths --------------------------------------------------------------------------

/** The inline nodes of `src` in short form: text as is, maths as [I:tex] or [D:tex]. */
function short(src) {
  const flat = (nodes) => nodes.map((n) => {
    if (n.type === 'math') return `[${n.display ? 'D' : 'I'}:${n.tex}]`;
    if (n.type === 'text') return n.text;
    if (n.type === 'code') return `<code:${n.text}>`;
    return `<${n.type}:${flat(n.children ?? [])}>`;
  }).join('');
  return flat(parseInline(src));
}

test('the example the owner saw is maths, and prices stay text', () => {
  assert.equal(short('Console leak $\\rightarrow$ Decompilation'), 'Console leak [I:\\rightarrow] Decompilation');
  for (const s of ['$5 and $10', 'between $5 and $10.', '$5-$10', 'it costs $5, or $10 with tax', 'US$ 5 and US$ 10', '$20,000 and $30,000']) {
    assert.equal(short(s), s, s);
  }
  // A space just inside either `$`, or a digit right after the closing one: not maths.
  for (const s of ['$ x$', '$x $', '$x$5', 'a $ b $ c']) assert.equal(short(s), s, s);
  // One `$` per line at most: inline maths never spans lines.
  assert.equal(short('$a\nb$'), '$a<br:>b$');
  assert.equal(short('costs $5, or $x$ in maths'), 'costs $5, or [I:x] in maths');
});

test('escaped dollars stay literal, also inside maths', () => {
  assert.equal(short('costs \\$5 and \\$10'), 'costs $5 and $10');
  assert.equal(short('\\$x\\$'), '$x$');
  assert.equal(short('$\\$$'), '[I:\\$]');
  assert.equal(short('a \\\\(b\\\\)'), 'a \\(b\\)', 'an escaped backslash does not open maths');
});

test('maths is never found inside code spans or code blocks', () => {
  assert.equal(short('`$x$` and $y$'), '<code:$x$> and [I:y]');
  assert.equal(short('``$a` $b``'), '<code:$a` $b>');
  // A closing `$` inside a code span does not close maths opened before it.
  assert.equal(short('$a `$` b'), '$a <code:$> b');
  const blocks = parseMarkdown('```\n$$x$$\n\\[y\\]\n$z$\n```');
  assert.deepEqual(blocks.map((b) => b.type), ['code']);
  // A fence between `$$` lines stops the display block.
  assert.deepEqual(parseMarkdown('$$\na\n```\n$$\n```').map((b) => b.type), ['paragraph', 'code']);
});

test('\\( \\) and \\[ \\] are maths; an unterminated one stays as it was', () => {
  assert.equal(short('\\(a+b\\) and \\[c\\]'), '[I:a+b] and [D:c]');
  assert.equal(short('$$x^2$$ inline'), '[D:x^2] inline');
  for (const [s, want] of [['\\(x', '(x'], ['\\[x', '[x'], ['$x', '$x'], ['$$x', '$$x'], ['$$ $$', '$$ $$'], ['\\( \\)', '( )']]) {
    assert.equal(short(s), want, s);
  }
  const [p, m, q] = parseMarkdown('Text:\n$$\nx = 1\n+ 2\n$$\nafter');
  assert.deepEqual([p.type, m.type, q.type], ['paragraph', 'math', 'paragraph']);
  assert.deepEqual({ tex: m.tex, display: m.display, raw: m.raw }, { tex: '\nx = 1\n+ 2\n', display: true, raw: '$$\nx = 1\n+ 2\n$$' });
  assert.deepEqual(parseMarkdown('\\[\n\\int_0^1 x\\,dx\n\\]')[0], { type: 'math', tex: '\n\\int_0^1 x\\,dx\n', display: true, raw: '\\[\n\\int_0^1 x\\,dx\n\\]' });
  // Streaming: until the closer arrives the text is shown as it is, never as half a formula.
  assert.equal(parseMarkdown('$$\nx = \\frac{1}{2')[0].type, 'paragraph');
  assert.equal(short('so $\\frac{1}{2'), 'so $\\frac{1}{2');
  // A blank line ends the search for the closer.
  assert.deepEqual(parseMarkdown('$$\na\n\nb\n$$').map((b) => b.type), ['paragraph', 'paragraph']);
});

test('maths nests inside emphasis, lists, quotes and tables, and emphasis never ends inside maths', () => {
  assert.equal(short('*a $x*y$ b*'), '<em:a [I:x*y] b>');
  assert.equal(short('**bold $a_1$**'), '<strong:bold [I:a_1]>');
  assert.equal(short('$a_1$ and $b_1$'), '[I:a_1] and [I:b_1]');
  const [list] = parseMarkdown('- $x^2$\n- $$y$$');
  assert.equal(list.items[0].children[0].type, 'math');
  const [quote] = parseMarkdown('> $$\n> q\n> $$');
  assert.equal(quote.children[0].type, 'math');
  const [table] = parseMarkdown('| a | b |\n|---|---|\n| $x$ | 1 |');
  assert.equal(table.rows[0][0][0].type, 'math');
});

test('long expressions and too many of them are marked to stay as source', () => {
  const long = `$${'x'.repeat(MAX_TEX_LENGTH + 1)}$`;
  assert.equal(parseInline(long)[0].over, 'length');
  assert.equal(parseInline(`$${'x'.repeat(MAX_TEX_LENGTH)}$`)[0].over, undefined);
  const many = Array.from({ length: MAX_MATH_PER_MESSAGE + 5 }, (_, i) => `$x_${i}$`).join(' ');
  const maths = parseMarkdown(`${many}\n\n- $a$`).flatMap((b) => (b.children ?? b.items.flatMap((it) => it.children))).filter((n) => n.type === 'math');
  assert.equal(maths.length, MAX_MATH_PER_MESSAGE + 6);
  assert.equal(maths.filter((n) => !n.over).length, MAX_MATH_PER_MESSAGE, 'the count runs across the whole message');
  assert.ok(maths.slice(MAX_MATH_PER_MESSAGE).every((n) => n.over === 'count'));
  // Each message counts afresh.
  assert.equal(parseMarkdown('$y$')[0].children[0].over, undefined);
});

test('a long input of maths parses in linear time', () => {
  // (The adversarial maths inputs are also in markdown.test.js's growth corpus.)
  const text = '$a$ $$b$$ \\(c\\) \\[d\\] $5 and $10 '.repeat(30_000); // ~1 MB
  const t = performance.now();
  parseMarkdown(text);
  assert.ok(performance.now() - t < 1500, `${(performance.now() - t).toFixed(0)} ms`);
});

test('find and exports use the source: maths is left out of find, and exports keep the LaTeX', () => {
  const msg = { role: 'assistant', content: 'Leak $\\rightarrow$ decompile\n\n$$\nx^2\n$$' };
  assert.deepEqual(messagePieces(msg), ['Leak ', ' decompile']);
  const md = chatMarkdown({ id: 'a'.repeat(24), title: 'T', createdAt: '2026-12-10T00:00:00Z', updatedAt: '2026-12-10T00:00:00Z', messages: [msg] });
  assert.match(md, /Leak \$\\rightarrow\$ decompile/);
  assert.match(md, /\$\$\nx\^2\n\$\$/);
});

// ---- drawing maths --------------------------------------------------------------------------

test('KaTeX runs with trust off, small limits, MathML for screen readers, and errors caught', () => {
  assert.deepEqual({ ...KATEX_OPTIONS }, {
    throwOnError: true, trust: false, strict: 'ignore', maxSize: 10, maxExpand: 500, output: 'htmlAndMathml',
  });
  assert.ok(Object.isFrozen(KATEX_OPTIONS));
  const src = read('js/chat/richtext.js');
  assert.match(src, /katex\.render\(i\.tex, host, \{ \.\.\.KATEX_OPTIONS, displayMode/);
  assert.doesNotMatch(src, /renderToString|innerHTML|outerHTML|insertAdjacentHTML/);
});

test('one expression renders, with the source kept for screen readers', () => {
  const katex = loadKatex();
  const html = katex.renderToString('\\rightarrow', { ...KATEX_OPTIONS });
  assert.match(html, /class="katex"/);
  assert.match(html, /<math xmlns="http:\/\/www\.w3\.org\/1998\/Math\/MathML">/);
  assert.match(html, /<annotation encoding="application\/x-tex">\\rightarrow<\/annotation>/);
  assert.match(html, /aria-hidden="true"/);
});

test('with trust off, \\href, \\url, \\includegraphics and \\html… do nothing', () => {
  const katex = loadKatex();
  const hostile = [
    '\\href{javascript:alert(1)}{click}', '\\href{https://evil.example}{x}', '\\url{https://evil.example}',
    '\\includegraphics{https://evil.example/a.png}', '\\htmlClass{md-link}{x}', '\\htmlId{chat-input}{x}',
    '\\htmlStyle{position:fixed;inset:0}{x}', '\\htmlData{href=x}{y}',
  ];
  for (const tex of hostile) {
    // The source itself stays in MathML's <annotation> as text; nothing else may carry it out.
    const html = katex.renderToString(tex, { ...KATEX_OPTIONS }).replace(/<annotation[^>]*>[^<]*<\/annotation>/, '');
    assert.doesNotMatch(html, /<a\b|href=|<img|src=|id="chat-input"|class="[^"]*md-link|style="[^"]*position|data-href/, tex);
    assert.match(html, /color:#cc0000/, `${tex} is shown as an unsupported command`);
  }
  // Runaway macros stop at maxExpand instead of hanging; huge sizes are capped by maxSize.
  assert.throws(() => katex.renderToString('\\def\\a{\\a}\\a', { ...KATEX_OPTIONS }), /Too many expansions/);
  const rule = katex.renderToString('\\rule{1000em}{1000em}', { ...KATEX_OPTIONS }).replace(/<annotation[^>]*>[^<]*<\/annotation>/, '');
  assert.doesNotMatch(rule, /1000em/);
  assert.match(rule, /border-right-width:10em/);
});

test('a KaTeX error shows the source, muted, with the reason; nothing throws', () => {
  globalThis.katex = { render: () => { throw new Error('KaTeX parse error: Undefined control sequence: \\nope'); } };
  try {
    assert.deepEqual(drawMath({ tex: '\\nope', display: false }), { error: 'KaTeX parse error: Undefined control sequence: \\nope' });
    // A stack overflow on deep nesting is caught the same way.
    globalThis.katex = { render: () => { throw new RangeError('Maximum call stack size exceeded'); } };
    assert.match(drawMath({ tex: '{{{x}}}', display: true }).error, /call stack/);
  } finally {
    delete globalThis.katex;
  }
  // Over the limits: the source as typed, with why it was not drawn.
  const over = mathElement({ tex: 'x'.repeat(5000), display: false, raw: `$${'x'.repeat(5000)}$`, over: 'length' });
  assert.equal(over.dataset.math, 'over');
  assert.equal(over.textContent, `$${'x'.repeat(5000)}$`);
  assert.match(over.title, /longer than 4,000 characters/);
  const many = mathElement({ tex: 'y', display: true, raw: '$$y$$', over: 'count' }, true);
  assert.equal(many.tagName, 'DIV');
  assert.match(many.title, /more than 400 pieces of maths/);
  // Not drawn yet (KaTeX not loaded): the source, never a half-drawn formula.
  const plain = mathElement({ tex: 'x', display: false, raw: '$x$' });
  assert.deepEqual([plain.dataset.math, plain.textContent, plain.className], ['source', '$x$', 'md-math']);
  const css = read('css/app.css');
  assert.match(css, /\.md-math\[data-math="error"\], \.md-math\[data-math="over"\] \{ color: var\(--muted\); \}/);
});

// ---- coloured code --------------------------------------------------------------------------

test('fence labels map to Prism grammars; anything else stays plain, with no guessing', () => {
  const want = {
    sh: 'bash', shell: 'bash', bash: 'bash', zsh: 'bash', ps1: 'powershell', pwsh: 'powershell', PowerShell: 'powershell',
    js: 'javascript', mjs: 'javascript', ts: 'typescript', py: 'python', Python3: 'python', rs: 'rust', yml: 'yaml',
    html: 'markup', xml: 'markup', svg: 'markup', 'c++': 'cpp', cs: 'csharp', 'c#': 'csharp', golang: 'go', md: 'markdown',
    patch: 'diff', rb: 'ruby', h: 'c', toml: 'toml', ini: 'ini', lua: 'lua', php: 'php', sql: 'sql', json: 'json', css: 'css', java: 'java',
  };
  for (const [label, lang] of Object.entries(want)) {
    assert.equal(codeLanguage(label), lang, label);
    assert.ok(Prism.languages[lang], `${lang} is shipped`);
  }
  for (const label of ['', 'text', 'plaintext', 'jsx', 'kotlin', 'haskell', 'console', '__proto__', 'constructor', 'extend', 'toString', 'rust,ignore']) {
    assert.equal(codeLanguage(label), null, label);
  }
});

test('hostile code becomes text: only spans with allowed classes are built', () => {
  const hostile = '<img src=x onerror="alert(1)"><script>alert(2)</script><a href="javascript:x">y</a>&lt;';
  for (const lang of ['markup', 'javascript', 'markdown', 'php']) {
    const stream = tokens(hostile, lang);
    const tree = tokenTree(stream);
    assert.equal(treeText(tree), hostile, lang);
    created.length = 0;
    const frag = colourTokens(stream, hostile);
    assert.ok(created.every((tag) => tag === 'span'), `${lang}: ${created}`);
    assert.equal(frag.textContent, hostile, lang);
    for (const el of frag.all()) {
      assert.equal(el.tagName, 'SPAN');
      assert.deepEqual(Object.keys(el.attrs), []);
      for (const c of el.className.split(' ')) assert.ok(c.startsWith('tok-') && TOKEN_CLASSES.has(c.slice(4)), c);
    }
  }
  // A token type outside the allowlist keeps its text but no class; aliases are filtered too.
  const tree = tokenTree([{ type: 'evil" onclick="x', content: 'a', alias: ['keyword', 'md-link'] }, { type: 'zzz', content: ['b'] }]);
  assert.deepEqual(tree, [{ classes: ['tok-keyword'], children: ['a'] }, 'b']);
  // Tokens whose text is not the source are refused (Copy must copy what is shown).
  assert.equal(colourTokens([{ type: 'keyword', content: 'other' }], 'text'), null);
});

test('every common language colours its code and keeps its text exactly', () => {
  const samples = {
    rust: 'fn main() { let v: Vec<u32> = vec![1]; println!("{v:?}"); } // c',
    python: 'def f(x):\n    """doc"""\n    return x ** 2  # c',
    javascript: 'const a = `x${1}`; // c', typescript: 'let a: number = 1;', json: '{"a": [1, true, null]}',
    bash: 'for f in *; do echo "$f"; done', powershell: 'Get-ChildItem | Where-Object { $_.Length -gt 1 }',
    csharp: 'public class A { int B => 1; }', go: 'func main() { fmt.Println("x") }', sql: "SELECT 1 FROM t WHERE a = 'x';",
    yaml: 'a: [1, 2]\nb: "x"', toml: '[a]\nb = 1', markdown: '# T\n*a* `b`', diff: '-a\n+b', ini: '[a]\nb=1', lua: 'local a = 1 -- c',
    php: '<?php echo "x"; ?>', ruby: 'def a; puts "x"; end', java: 'class A { void b() {} }', c: 'int main(void) { return 0; }',
    cpp: 'std::vector<int> v;', css: 'a { color: red; }', markup: '<p class="a">x</p>',
  };
  for (const [lang, text] of Object.entries(samples)) {
    const tree = tokenTree(tokens(text, lang));
    assert.equal(treeText(tree), text, lang);
    assert.ok(tree.some((t) => typeof t === 'object'), `${lang} has coloured tokens`);
  }
});

test('Prism and KaTeX start with Object.prototype frozen, as in the app window', () => {
  const frozen = loadPrism({ frozen: true });
  assert.equal(treeText(tokenTree(frozen.tokenize('fn a() {}', frozen.languages.rust))), 'fn a() {}');
  const ctx = vm.createContext({});
  vm.runInContext('Object.freeze(Object.prototype)', ctx);
  vm.runInContext(read('vendor/katex/katex.min.js'), ctx);
  assert.match(ctx.katex.renderToString('x^2', { ...KATEX_OPTIONS }), /katex/);
});

test('blocks over the size cap stay plain and are never handed to Prism', () => {
  assert.ok(codeWithinLimits('a\n'.repeat(MAX_CODE_LINES - 1)));
  assert.ok(!codeWithinLimits('a\n'.repeat(MAX_CODE_LINES)));
  assert.ok(codeWithinLimits('x'.repeat(MAX_CODE_CHARS)));
  assert.ok(!codeWithinLimits('x'.repeat(MAX_CODE_CHARS + 1)));
  const big = new FakeNode('code');
  colourCode(big, 'rust', 'x'.repeat(MAX_CODE_CHARS + 1));
  assert.equal(big.dataset.lang, undefined);
  const unknown = new FakeNode('code');
  colourCode(unknown, 'kotlin', 'fun main() {}');
  assert.equal(unknown.dataset.lang, undefined);
  const ok = new FakeNode('code');
  colourCode(ok, 'RS', 'fn main() {}');
  assert.equal(ok.dataset.lang, 'rust');
  const render = read('js/chat/render.js');
  assert.match(render, /if \(!block\.open\) colourCode\(code, block\.lang, block\.text\)/, 'a streaming block is never coloured');
});

test('Prism time grows linearly on large ordinary blocks', () => {
  const units = {
    javascript: 'function f(a, b) { const s = `x${a}y`; return /ab+c/g.test(s) ? a * 2 : "str"; } // c\n',
    rust: 'fn main() { let v: Vec<u32> = (1..10).map(|x| x * 2).collect(); println!("{v:?}"); } // c\n',
    python: 'def f(x):\n    """doc"""\n    return [i ** 2 for i in range(x) if i % 2]  # c\n',
    markup: '<div class="a" onclick="x()"><img src=x onerror=alert(1)><!-- c --></div>\n',
  };
  const slow = [];
  const time = (text, lang) => {
    let best = Infinity;
    for (let k = 0; k < 3; k++) {
      const t = performance.now();
      Prism.tokenize(text, Prism.languages[lang]);
      best = Math.min(best, performance.now() - t);
    }
    return best;
  };
  for (const [lang, unit] of Object.entries(units)) {
    const make = (n) => unit.repeat(Math.ceil(n / unit.length)).slice(0, n);
    const small = time(make(MAX_CODE_CHARS / 16), lang);
    const big = time(make(MAX_CODE_CHARS), lang);
    if (big >= 5 && big > 48 * Math.max(small, 0.5)) slow.push(`${lang}: ${small.toFixed(1)} -> ${big.toFixed(1)} ms`);
    if (big > 1000) slow.push(`${lang}: ${big.toFixed(0)} ms at the cap`);
  }
  assert.deepEqual(slow, []);
});

// Fake workers and timers for richtext.js's worker; `made` lists the workers in order.
function fakeWorkers() {
  const made = [];
  const timers = [];
  const realSetTimeout = globalThis.setTimeout;
  const realWorker = globalThis.Worker;
  globalThis.Worker = class {
    constructor(src) { this.src = src; this.terminated = false; made.push(this); }
    postMessage(d) { this.sent = d; }
    terminate() { this.terminated = true; }
  };
  globalThis.setTimeout = (fn, ms) => { timers.push({ fn, ms }); return timers.length; };
  return {
    made,
    timers,
    /** Leaves no worker behind (the module keeps one), then puts the real globals back. */
    async restore() {
      const left = tokenize('', 'rust');
      await ticks();
      timers.at(-1).fn(); // the start-up or block limit: either stops the worker
      await left;
      globalThis.setTimeout = realSetTimeout;
      globalThis.Worker = realWorker;
    },
  };
}
const ticks = async () => { for (let k = 0; k < 20; k++) await Promise.resolve(); };

test('a slow cold start has its own allowance and never uses up the first block\'s time', async () => {
  const fw = fakeWorkers();
  try {
    const first = tokenize('fn a() {}', 'rust');
    await ticks();
    assert.equal(fw.made.length, 1);
    assert.equal(fw.made[0].src, '/js/chat/prismworker.js');
    assert.equal(fw.made[0].sent, undefined, 'nothing is sent before the worker says it is ready');
    assert.equal(fw.timers.length, 1);
    assert.equal(fw.timers[0].ms, WORKER_START_MS);
    assert.ok(WORKER_START_MS > CODE_TIMEOUT_MS);
    fw.timers[0].fn(); // Prism never finished loading
    assert.equal(await first, null);
    assert.equal(fw.made[0].terminated, true);
    assert.equal(fw.made[0].sent, undefined);
  } finally {
    await fw.restore();
  }
});

test('a block that makes Prism run long is stopped at the time limit and stays plain', async () => {
  // Some inputs are super-linear in Prism (100 KB of `[` as Markdown took 41 s here), so the
  // work runs in a worker that is stopped CODE_TIMEOUT_MS after it got the block.
  const fw = fakeWorkers();
  const { made, timers } = fw;
  try {
    const first = tokenize('['.repeat(1000), 'markdown');
    await ticks();
    assert.equal(made.length, 1);
    made[0].onmessage({ data: { ready: true } });
    await ticks();
    assert.deepEqual(made[0].sent, { text: '['.repeat(1000), lang: 'markdown' });
    assert.equal(timers.at(-1).ms, CODE_TIMEOUT_MS, 'the block\'s limit starts once the worker is ready');
    timers.at(-1).fn();
    assert.equal(await first, null, 'too slow: no tokens');
    assert.equal(made[0].terminated, true, 'the busy worker is stopped');
    // The next block gets a fresh worker, and its answer is used.
    const second = tokenize('fn a() {}', 'rust');
    await ticks();
    assert.equal(made.length, 2);
    made[1].onmessage({ data: { ready: true } });
    await ticks();
    made[1].onmessage({ data: { tokens: ['fn a() {}'] } });
    assert.deepEqual(await second, ['fn a() {}']);
    // A ready worker is kept: the next block goes straight to it.
    const third = tokenize('x', 'rust');
    await ticks();
    assert.equal(made.length, 2);
    assert.deepEqual(made[1].sent, { text: 'x', lang: 'rust' });
    made[1].onmessage({ data: { tokens: ['x'] } });
    assert.deepEqual(await third, ['x']);
  } finally {
    await fw.restore();
  }
});

/** A fake element's text nodes, as find.js's walker gives them ({ data }). */
const textLeaves = (el) => el.childNodes.flatMap((c) => (c.tagName ? textLeaves(c) : [{ data: c.text }]));

test('colouring a block tells find to search again, and the block counts the same coloured or not', async () => {
  const fw = fakeWorkers();
  try {
    const text = 'fn main() {\n    let x = 1;\n    println!("{x}");\n}';
    const code = new FakeNode('code');
    code.textContent = text;
    code.isConnected = true;
    const events = [];
    code.dispatchEvent = (e) => events.push([e.type, e.bubbles]);
    colourCode(code, 'rust', text);
    const done = drawAllNow({ querySelector: () => null, querySelectorAll: () => [code] });
    await ticks();
    fw.made.at(-1).onmessage({ data: { ready: true } });
    await ticks();
    fw.made.at(-1).onmessage({ data: { tokens: tokens(text, 'rust') } });
    await done;
    assert.equal(code.dataset.coloured, 'yes');
    assert.deepEqual(events, [[RICHTEXT_CHANGED, true]], 'find hears that the block\'s children changed');
    assert.equal(code.textContent, text);

    // The coloured block is many text nodes; find joins them into the one piece it had before.
    const leaves = textLeaves(code);
    assert.ok(leaves.length > 5);
    const pieces = joinPieces(leaves, () => code);
    assert.equal(pieces.length, 1);
    assert.equal(pieces[0].text, text);
    const message = { role: 'assistant', content: `Here:\n\n\`\`\`rust\n${text}\n\`\`\`` };
    for (const q of ['fn main', 'x = 1', 'println!("{x}")', '{\n    let', 'main']) {
      const placeholder = countMatches(messagePieces(message), q);
      assert.equal(countMatches(pieces.map((p) => p.text), q), placeholder, q);
      assert.ok(placeholder >= 1, q);
    }
    // A match across token spans maps back to the nodes it starts and ends in.
    const [m] = findMatches(pieces[0].text, 'fn main');
    const from = pointIn(pieces[0], m.start);
    const to = pointIn(pieces[0], m.end, true);
    assert.equal(from.node.data.slice(from.offset).length > 0, true);
    assert.equal(from.node, leaves.find((l) => l.data === 'fn'));
    assert.equal(from.offset, 0);
    assert.equal(to.node.data.slice(0, to.offset), 'main');
  } finally {
    await fw.restore();
  }
});

test('find pieces: nodes outside code stay apart, and offsets map to the right node', () => {
  const a = { data: 'ab' };
  const b = { data: 'cd' };
  const c = { data: 'ef' };
  const code = {};
  const pieces = joinPieces([a, b, c], (n) => (n === a ? null : code));
  assert.deepEqual(pieces.map((p) => p.text), ['ab', 'cdef']);
  const [, joined] = pieces;
  assert.deepEqual(pointIn(joined, 0), { node: b, offset: 0 });
  assert.deepEqual(pointIn(joined, 2), { node: c, offset: 0 }, 'a start at a boundary is in the next node');
  assert.deepEqual(pointIn(joined, 2, true), { node: b, offset: 2 }, 'an end at a boundary stays in its node');
  assert.deepEqual(pointIn(joined, 4, true), { node: c, offset: 2 });
  // Two code blocks next to each other stay two pieces.
  const other = {};
  assert.equal(joinPieces([b, c], (n) => (n === b ? code : other)).length, 2);
  // find.js joins by code element and keeps blank token text inside code.
  const find = read('js/chat/find.js');
  assert.match(find, /joinPieces\(textNodes\(child, hideReasoning\), codeOf\)/);
  assert.match(find, /!n\.data\.trim\(\) && !p\.closest\('code'\)/);
  assert.match(find, /host\.addEventListener\(RICHTEXT_CHANGED, refind\)/);
});

test('the worker loads exactly the shipped grammars, makes no HTML and uses no plugins', () => {
  const src = read('js/chat/prismworker.js');
  const list = src.match(/const PRISM_FILES = \[([^\]]*)\]/)[1].match(/'([a-z-]+)'/g).map((s) => s.slice(1, -1));
  assert.deepEqual(list, PRISM_FILES);
  assert.match(src, /self\.Prism = \{ manual: true, disableWorkerMessageHandler: true \}/);
  assert.match(src, /Prism\.tokenize\(text, grammar\)/);
  assert.doesNotMatch(src, /Prism\.highlight|innerHTML|fetch\(|plugins\./);
  assert.doesNotMatch(read('js/chat/richtext.js'), /Prism\.highlight|highlightAll|highlightElement/);
});

// ---- the vendored files -------------------------------------------------------------------

/** `SOURCE.txt` lists each shipped file with its SHA-256; nothing else may be in the folder. */
function checkVendor(dir) {
  const manifest = read(`vendor/${dir}/SOURCE.txt`);
  const listed = new Map([...manifest.matchAll(/^([0-9a-f]{64})  (\S+)$/gm)].map((m) => [m[2], m[1]]));
  const files = [];
  const walk = (rel) => {
    for (const name of readdirSync(join(ui, 'vendor', dir, rel))) {
      const r = rel ? `${rel}/${name}` : name;
      if (statSync(join(ui, 'vendor', dir, r)).isDirectory()) walk(r);
      else if (r !== 'SOURCE.txt') files.push(r);
    }
  };
  walk('');
  assert.deepEqual(files.sort(), [...listed.keys()].sort(), `${dir}: files on disk vs SOURCE.txt`);
  for (const [file, sha] of listed) {
    const got = createHash('sha256').update(readFileSync(join(ui, 'vendor', dir, file))).digest('hex');
    assert.equal(got, sha, `${dir}/${file} changed`);
  }
  return { manifest, files };
}

test('KaTeX 0.19.1 is shipped as recorded: minified script, woff2 fonts only, trimmed stylesheet', () => {
  const { manifest, files } = checkVendor('katex');
  assert.match(manifest, /katex 0\.19\.1/);
  assert.match(manifest, /sha512-jG8uKntjSEcm2EpQOh0XturpPuuC9r3Sq5HLHdsFdWZT27E672SF19QEi\+of0\/YeOy15lDgRhKvr5614uRrEfA==/);
  assert.match(read('vendor/katex/katex.min.js'), /version:"0\.19\.1"/);
  assert.ok(files.every((f) => /^(LICENSE|katex\.min\.(js|css)|fonts\/KaTeX_[A-Za-z0-9-]+\.woff2)$/.test(f)), files.join(' '));
  const css = read('vendor/katex/katex.min.css');
  const fonts = [...css.matchAll(/url\(([^)]+)\)/g)].map((m) => m[1]);
  assert.equal(fonts.length, 20);
  for (const f of fonts) assert.ok(files.includes(f), `${f} is shipped`);
  assert.doesNotMatch(css, /\.woff\)|\.ttf|https?:/);
  // No eval: the app's CSP has no 'unsafe-eval' (fetch( is KaTeX's own parser method).
  assert.doesNotMatch(read('vendor/katex/katex.min.js'), /[^\w.]eval\(|new Function|innerHTML|import\(/);
});

test('Prism 1.30.0 is shipped as recorded: core and the listed grammars, no plugins or themes', () => {
  const { manifest, files } = checkVendor('prism');
  assert.match(manifest, /prismjs 1\.30\.0/);
  assert.match(manifest, /sha512-DEvV2ZF2r2\/63V\+tK8hQvrR2ZGn10srHbXviTlcv7Kpzw8jWiNTqbVgjO3IY8RxrrOUF8VPMQQFysYYYv0YZxw==/);
  assert.deepEqual(files.sort(), ['LICENSE', ...PRISM_FILES.map((f) => `prism-${f}.min.js`)].sort());
  for (const f of PRISM_FILES) assert.doesNotMatch(read(`vendor/prism/prism-${f}.min.js`), /new Function|[^\w.]eval\(/, f);
});
