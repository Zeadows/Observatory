// S11: colouring code blocks with Prism (prismjs 1.30.0, MIT, vendored in app/ui/vendor/prism).
// The pure half: which Prism grammar a fence label names, the size limits, and Prism's token
// tree turned into a plain tree of allowed class names and text. Prism's HTML output is never
// used: richtext.js builds the DOM from this tree with text nodes only. DOM-free, so it runs
// under `node --test` (with the real Prism loaded into a sandbox).

/**
 * The grammars shipped, in the order their files must load (each after what it extends:
 * markup-templating before php, clike before the C family, javascript before typescript).
 */
export const PRISM_FILES = [
  'core', 'markup', 'css', 'clike', 'javascript', 'typescript', 'json', 'bash', 'powershell',
  'python', 'rust', 'c', 'cpp', 'csharp', 'java', 'go', 'sql', 'yaml', 'toml', 'markdown',
  'diff', 'ini', 'lua', 'markup-templating', 'php', 'ruby',
];

/** Fence label (lower case) → the Prism grammar. Only the label decides: no guessing. */
const LANGUAGES = new Map(Object.entries({
  markup: 'markup', html: 'markup', htm: 'markup', xhtml: 'markup', xml: 'markup', svg: 'markup',
  css: 'css',
  javascript: 'javascript', js: 'javascript', mjs: 'javascript', cjs: 'javascript',
  typescript: 'typescript', ts: 'typescript', mts: 'typescript', cts: 'typescript',
  json: 'json',
  bash: 'bash', sh: 'bash', shell: 'bash', zsh: 'bash',
  powershell: 'powershell', ps1: 'powershell', pwsh: 'powershell', ps: 'powershell',
  python: 'python', py: 'python', python3: 'python', py3: 'python',
  rust: 'rust', rs: 'rust',
  c: 'c', h: 'c',
  cpp: 'cpp', 'c++': 'cpp', cc: 'cpp', cxx: 'cpp', hpp: 'cpp',
  csharp: 'csharp', cs: 'csharp', 'c#': 'csharp',
  java: 'java',
  go: 'go', golang: 'go',
  sql: 'sql',
  yaml: 'yaml', yml: 'yaml',
  toml: 'toml',
  markdown: 'markdown', md: 'markdown',
  diff: 'diff', patch: 'diff',
  ini: 'ini',
  lua: 'lua',
  php: 'php',
  ruby: 'ruby', rb: 'ruby',
}));

/** The Prism grammar for a code fence's label, or null (shown as plain text). */
export function codeLanguage(label) {
  const key = String(label ?? '').trim().toLowerCase();
  return LANGUAGES.get(key) ?? null;
}

/** Blocks bigger than this stay plain text (colouring is one uninterrupted pass). */
export const MAX_CODE_CHARS = 100_000;
export const MAX_CODE_LINES = 5000;

/** Whether a block of `text` is small enough to colour. */
export function codeWithinLimits(text) {
  const s = String(text ?? '');
  if (s.length > MAX_CODE_CHARS) return false;
  let lines = 1;
  for (let i = s.indexOf('\n'); i !== -1; i = s.indexOf('\n', i + 1)) if (++lines > MAX_CODE_LINES) return false;
  return true;
}

/**
 * Prism token types the page colours (css/app.css, `.tok-*`). Any other type or alias is
 * dropped: its text is kept, uncoloured. The page's classes are `tok-<type>`, never Prism's
 * bare names, so a token can't pick up an app style such as `.tag`.
 */
export const TOKEN_CLASSES = new Set([
  'comment', 'prolog', 'doctype', 'cdata', 'shebang',
  'keyword', 'boolean', 'important', 'atrule', 'rule',
  'string', 'char', 'template-string', 'url', 'regex', 'attr-value',
  'number', 'constant', 'symbol', 'unit',
  'function', 'function-name', 'method', 'macro', 'builtin',
  'class-name', 'namespace', 'property', 'key', 'attr-name', 'selector', 'parameter',
  'variable', 'lifetime-annotation', 'annotation', 'decorator', 'attribute',
  'tag', 'entity', 'operator', 'punctuation', 'interpolation-punctuation',
  'inserted', 'deleted', 'coord', 'title', 'bold', 'italic', 'table', 'section',
]);

const MAX_DEPTH = 24;

/** `tok-…` classes for a token's type and aliases, only from TOKEN_CLASSES. */
function classesOf(token) {
  const names = [token.type, ...(Array.isArray(token.alias) ? token.alias : [token.alias])];
  const out = [];
  for (const name of names) {
    if (typeof name === 'string' && TOKEN_CLASSES.has(name) && !out.includes(`tok-${name}`)) out.push(`tok-${name}`);
  }
  return out;
}

/** The text of a token tree. */
export function tokenText(stream) {
  if (typeof stream === 'string') return stream;
  if (Array.isArray(stream)) return stream.map(tokenText).join('');
  return stream && typeof stream === 'object' ? tokenText(stream.content) : '';
}

/** The text of a tokenTree (always the input it was made from). */
export function treeText(tree) {
  return tree.map((t) => (typeof t === 'string' ? t : treeText(t.children))).join('');
}

/**
 * Prism's token stream as [string | { classes: [...], children: [...] }]. A token with no
 * allowed class becomes its text; nesting deeper than MAX_DEPTH becomes text too. The tree's
 * text is exactly the input's, so Copy and Preview see the same code.
 */
export function tokenTree(stream, depth = 0) {
  const list = Array.isArray(stream) ? stream : [stream];
  const out = [];
  const text = (s) => {
    if (!s) return;
    if (typeof out[out.length - 1] === 'string') out[out.length - 1] += s;
    else out.push(s);
  };
  for (const t of list) {
    if (typeof t === 'string') {
      text(t);
      continue;
    }
    if (!t || typeof t !== 'object') continue;
    const classes = classesOf(t);
    if (depth >= MAX_DEPTH) {
      text(tokenText(t));
      continue;
    }
    const children = tokenTree(t.content, depth + 1);
    if (!classes.length) {
      for (const c of children) (typeof c === 'string' ? text(c) : out.push(c));
    } else {
      out.push({ classes, children });
    }
  }
  return out;
}
