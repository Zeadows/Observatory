// Safe Markdown parser, ported from LOCAL (public/js/markdown.js). Turns model text into a plain
// data tree; it never produces HTML strings. Raw HTML in the text stays literal text, and
// chat/render.js builds the page from this tree with text nodes only. DOM-free: tested with
// `node --test`.
//
// Block nodes:  paragraph{children} heading{level,children} code{lang,text,open}
//               list{ordered,start,items:[{children,level,task}]} quote{children}
//               hr  table{head:[cells],align:[],rows:[[cells]]}
// Inline nodes: text{text} code{text} strong{children} em{children} del{children}
//               link{href,children} image{alt,href} br
// Maths (S11), inline or as a block: math{tex,display,raw,over?}. `raw` is the source with its
//               delimiters, shown whenever maths is not drawn; `over` ('length' | 'count')
//               marks one past the limits below, which always stays source.
//
// Differences from LOCAL: only http(s) links (no mailto), since a link can only ever be handed
// to the system browser.

const SAFE_PROTOCOLS = new Set(['http:', 'https:']);

/** S11: one expression longer than this, or past this many in one message, stays source. */
export const MAX_TEX_LENGTH = 4000;
export const MAX_MATH_PER_MESSAGE = 400;

// The maths count of the message being parsed: set by parseMarkdown for its whole call, so
// nested blocks (quotes, lists, tables) share one count. parseInline on its own counts alone.
let mathCount = null;

/** A math node for `tex`, counted, and marked when it is over a limit. */
function mathNode(tex, display, raw) {
  const counter = mathCount ?? { n: 0 };
  counter.n++;
  const node = { type: 'math', tex, display, raw };
  if (tex.length > MAX_TEX_LENGTH) node.over = 'length';
  else if (counter.n > MAX_MATH_PER_MESSAGE) node.over = 'count';
  return node;
}

/** Returns a normalised URL string if it is safe to link to, otherwise null. */
export function safeHref(raw) {
  if (typeof raw !== 'string') return null;
  const s = raw.trim();
  // Control characters and whitespace inside a URL are a classic way to sneak "javascript:" through.
  if (!s || /[\u0000- \u007f-\u009f]/.test(s)) return null;
  let url;
  try {
    url = new URL(s);
  } catch {
    return null; // relative links would point at this app; not allowed
  }
  if (!SAFE_PROTOCOLS.has(url.protocol)) return null;
  return url.href;
}

// ---------- link words against the real address (security review 2026-12-09) ----------

// Endings common enough that link words like "paypal.com" are read as an address.
const COMMON_TLDS = new Set([
  'com', 'org', 'net', 'io', 'dev', 'app', 'ai', 'co', 'gov', 'edu', 'info', 'biz', 'me',
  'uk', 'au', 'nz', 'ca', 'us', 'de', 'fr', 'nl', 'eu', 'jp', 'cn', 'ru', 'in', 'br', 'it', 'es',
]);
// Letters of any script, so words like "pаypal.com" (Cyrillic а) still read as an address.
const HOSTLIKE = /^(?:www\.)?((?:[\p{L}\p{N}-]+\.)+(\p{L}{2,}))(?::\d+)?(?:[/?#]\S*)?$/iu;

const bareHost = (h) => String(h ?? '').toLowerCase().replace(/^www\./, '').replace(/\.$/, '');

/** A host as the browser will see it (punycode for non-ASCII names), or null. */
function asciiHost(name) {
  try {
    return bareHost(new URL(`http://${name}/`).hostname) || null;
  } catch {
    return null;
  }
}

/** True when a host has a punycode (internationalised) label, the usual look-alike trick. */
const isIdnHost = (host) => host.split('.').some((label) => label.startsWith('xn--'));

/** The plain text of inline nodes (what the reader sees). */
export function plainText(nodes) {
  return (nodes ?? []).map((n) => n.text ?? plainText(n.children)).join('');
}

/** The host the link words claim, when the words themselves read as an address; else null. */
function claimedHost(words) {
  const t = String(words ?? '').trim();
  if (!t || /\s/.test(t)) return null;
  if (/^[a-z][a-z0-9+.-]*:\/\//i.test(t)) {
    try {
      return bareHost(new URL(t).hostname) || null;
    } catch {
      return null;
    }
  }
  const m = t.match(HOSTLIKE);
  if (!m) return null;
  return /^www\./i.test(t) || COMMON_TLDS.has(m[2].toLowerCase()) ? asciiHost(m[1]) : null;
}

/**
 * Compares a link's words with where it really goes; used for every link, including bare and
 * `<…>` ones (review 07 G5). `mismatch`: the words don't name the real host, so the page shows
 * the host beside the link. `deceptive`: the words read as a different address, or the real host
 * is an internationalised (punycode) name the words don't spell out, so the page asks before
 * opening. `host`: the real host, as the browser will see it.
 */
export function linkCheck(words, href) {
  let host;
  try {
    host = bareHost(new URL(href).hostname);
  } catch {
    return {};
  }
  const shown = String(words ?? '').toLowerCase();
  const claimed = claimedHost(words);
  const lookalike = isIdnHost(host) && !shown.includes(host);
  const deceptive = lookalike || (Boolean(claimed) && claimed !== host);
  const mismatch = deceptive || !shown.includes(host);
  return mismatch ? { mismatch, deceptive, host } : {};
}

/**
 * `linkCheck` for a bare or `<…>` link, whose words are the address itself. If the words don't
 * contain the host the browser will see (a non-ASCII look-alike such as `https://pаypal.com`,
 * or a numeric trick such as `http://2130706433/`), the link is deceptive.
 */
function autoLinkCheck(words, href) {
  let host;
  try {
    host = bareHost(new URL(href).hostname);
  } catch {
    return {};
  }
  return String(words).toLowerCase().includes(host) ? {} : { mismatch: true, deceptive: true, host };
}

// ---------- inline ----------
//
// Linear time (review 07 G1). The old parser searched forward from every `[`, `(`, `*`, `_`
// and `~~` for its partner, so `[[[[…` or `_a _a _a …` took quadratic time, and the live
// renderer repeated that on every frame. Now one pass per parseInline call (`scan`) pairs the
// brackets and parentheses with stacks, lists every possible closing delimiter, and indexes the
// backtick runs; every later lookup is a table read or a binary search. Recursion (link words,
// emphasis) re-scans only the inner text and stops at depth 8, so each character is scanned a
// bounded number of times.

const PUNCT = /[!"#$%&'()*+,\-./:;<=>?@[\\\]^_`{|}~]/;
const SPACE = /\s/;
const WORD = /\w/;
const isSpace = (c) => c !== undefined && SPACE.test(c);
const isWord = (c) => c !== undefined && WORD.test(c);

/** First index in the sorted array `list` whose value is >= `min`. */
function lowerBound(list, min) {
  let lo = 0;
  let hi = list.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (list[mid] < min) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

/** The first value in `list` greater than `from`, or -1. */
function after(list, from) {
  const k = lowerBound(list, from + 1);
  return k < list.length ? list[k] : -1;
}

/**
 * One pass over `src`. A backslash always takes the next character (as the old helper scans
 * did). Brackets and parentheses ignore code spans (as before); closing delimiters don't count
 * inside code spans.
 */
function scan(src) {
  const n = src.length;
  const escaped = new Uint8Array(n);
  const bracket = new Int32Array(n).fill(-1); // '[' → its ']'
  const paren = new Int32Array(n).fill(-1); // '(' → its ')' on the same line
  const runOf = new Int32Array(n).fill(-1); // a backtick → the index of its run
  const runStart = [];
  const runLen = [];
  const brackets = [];
  const parens = [];
  for (let i = 0; i < n; i++) {
    const c = src[i];
    if (c === '\\') {
      if (i + 1 < n) escaped[i + 1] = 1;
      i++;
    } else if (c === '[') brackets.push(i);
    else if (c === ']') {
      if (brackets.length) bracket[brackets.pop()] = i;
    } else if (c === '(') parens.push(i);
    else if (c === ')') {
      if (parens.length) paren[parens.pop()] = i;
    } else if (c === '\n') parens.length = 0; // a link target never spans lines
  }
  for (let i = 0; i < n; ) {
    if (src[i] !== '`') {
      i++;
      continue;
    }
    let j = i;
    while (src[j] === '`') runOf[j++] = runStart.length;
    runStart.push(i);
    runLen.push(j - i);
    i = j;
  }
  // nextLonger[r]: the first later run strictly longer than run r (a monotonic stack).
  const runs = runStart.length;
  const nextLonger = new Int32Array(runs).fill(runs);
  const stack = [];
  for (let r = runs - 1; r >= 0; r--) {
    while (stack.length && runLen[stack[stack.length - 1]] <= runLen[r]) stack.pop();
    if (stack.length) nextLonger[r] = stack[stack.length - 1];
    stack.push(r);
  }
  const ctx = { src, escaped, bracket, paren, runOf, runStart, runLen, nextLonger, runs };

  // S11: maths delimiters outside code spans and not escaped: every `$`, every `$$`, and each
  // closing `\)` and `\]` whose backslash is not itself escaped.
  const dollar = [];
  const dollar2 = [];
  const closeParen = [];
  const closeBracket = [];
  for (let i = 0; i < n; ) {
    if (escaped[i]) {
      i++;
      continue;
    }
    const c = src[i];
    if (c === '`') {
      const span = codeSpan(ctx, i);
      i = span ? span.end : i + span0(ctx, i);
      continue;
    }
    if (c === '$') {
      dollar.push(i);
      if (src[i + 1] === '$') dollar2.push(i);
    } else if (c === '\\') {
      if (src[i + 1] === ')') closeParen.push(i);
      else if (src[i + 1] === ']') closeBracket.push(i);
    }
    i++;
  }
  Object.assign(ctx, { dollar, dollar2, closeParen, closeBracket });

  // Closing delimiters: not escaped, outside code spans and maths, not after whitespace.
  const tilde2 = [];
  const star2 = [];
  const under2 = [];
  const star = [];
  const under = [];
  for (let i = 0; i < n; ) {
    if (escaped[i]) {
      i++;
      continue;
    }
    const c = src[i];
    if (c === '`') {
      const span = codeSpan(ctx, i);
      i = span ? span.end : i + span0(ctx, i);
      continue;
    }
    if (c === '$' || c === '\\') {
      const span = mathSpan(ctx, i);
      if (span) {
        i = span.end;
        continue;
      }
    }
    if (i > 0 && !isSpace(src[i - 1])) {
      if (c === '~' && src[i + 1] === '~') tilde2.push(i);
      else if (c === '*') {
        star.push(i);
        if (src[i + 1] === '*') star2.push(i);
      } else if (c === '_') {
        under.push(i);
        if (src[i + 1] === '_') under2.push(i);
      }
    }
    i++;
  }
  // `_` closes emphasis only at a word boundary; a closer followed by a word character is
  // skipped and the search goes on two characters later (the old rule, now precomputed).
  const underEm = new Int32Array(under.length);
  for (let k = under.length - 1; k >= 0; k--) {
    const p = under[k];
    if (!isWord(src[p + 1])) underEm[k] = p;
    else {
      const next = lowerBound(under, p + 2);
      underEm[k] = next < under.length ? underEm[next] : -1;
    }
  }
  return Object.assign(ctx, { tilde2, star2, under2, star, under, underEm });
}

/** The length of the backtick run that starts at `i` (to its end). */
function span0(ctx, i) {
  const r = ctx.runOf[i];
  return ctx.runStart[r] + ctx.runLen[r] - i;
}

/**
 * A code span opening at `i`: closed by the next backtick run of exactly the same length (the
 * first later run at least that long must be exactly that long). Returns { codeStart, codeEnd,
 * end } or null.
 */
function codeSpan(ctx, i) {
  const len = span0(ctx, i);
  let r = ctx.runOf[i] + 1;
  while (r < ctx.runs && ctx.runLen[r] < len) r = ctx.nextLonger[r];
  if (r >= ctx.runs || ctx.runLen[r] !== len) return null;
  const close = ctx.runStart[r];
  return { codeStart: i + len, codeEnd: close, end: close + len };
}

const DIGIT = /[0-9]/;

/**
 * S11: a maths span opening at `i` (an unescaped `$`, `$$`, `\(` or `\[`): { tex, display, raw,
 * end } or null. Pandoc's rules for `$`, made stricter so prices stay text: the opening `$` has
 * a non-space character right after it, the very next `$` must close it, the closing `$` has a
 * non-space character right before it and no digit (or `$`) right after it, and the maths stays
 * on one line. So "$5 and $10" is text (the next `$` follows a space), and so is "$5-$10" (a
 * digit follows it). `$$…$$` and `\[…\]` are display maths, `\(…\)` inline; each closes at the
 * next closer and must not be blank. One table lookup each, so the inline parser stays linear.
 */
function mathSpan(ctx, i) {
  const { src } = ctx;
  let display;
  let close;
  let width;
  if (src[i] === '$' && src[i + 1] === '$') {
    close = after(ctx.dollar2, i + 1);
    display = true;
    width = 2;
  } else if (src[i] === '$') {
    if (src[i + 1] === undefined || isSpace(src[i + 1])) return null;
    close = after(ctx.dollar, i);
    if (close === -1 || isSpace(src[close - 1]) || src[close + 1] === '$') return null;
    if (DIGIT.test(src[close + 1] ?? '')) return null;
    display = false;
    width = 1;
  } else if (src[i] === '\\' && (src[i + 1] === '(' || src[i + 1] === '[')) {
    display = src[i + 1] === '[';
    close = after(display ? ctx.closeBracket : ctx.closeParen, i + 1);
    width = 2;
  } else {
    return null;
  }
  if (close === -1) return null;
  const tex = src.slice(i + width, close);
  if (!tex.trim()) return null;
  if (width === 1 && tex.includes('\n')) return null;
  return { tex, display, raw: src.slice(i, close + width), end: close + width };
}

/** The target of a link whose `(` is at `i`: { href, end } or null. */
function linkTarget(ctx, i) {
  const j = ctx.paren[i];
  if (j === -1) return null;
  let inner = ctx.src.slice(i + 1, j).trim();
  // drop an optional "title"
  const t = inner.match(/^(\S+)\s+["'(].*["')]$/);
  if (t) inner = t[1];
  if (inner.startsWith('<') && inner.endsWith('>')) inner = inner.slice(1, -1);
  return { href: inner, end: j + 1 };
}

const BARE_URL = /https?:\/\/[^\s<>"'`]+/iy;
const ANGLE_URL = /<(https?:[^\s<>]+)>/iy;
const URL_TRAIL = '.,;:!?)]';

/**
 * Inline nodes for `src`. `inLink`: the text is a link's words, so links inside it stay text
 * (no link inside a link).
 */
export function parseInline(src, depth = 0, inLink = false) {
  const out = [];
  let buf = '';
  const flush = () => {
    if (buf) {
      const last = out[out.length - 1];
      if (last && last.type === 'text') last.text += buf;
      else out.push({ type: 'text', text: buf });
      buf = '';
    }
  };
  const push = (node) => {
    flush();
    out.push(node);
  };
  if (depth > 8) return [{ type: 'text', text: src }];
  if (!src) return out;

  const ctx = scan(src);
  let urlTriedTo = -1; // a bare URL that failed ran to here; its suffixes fail too
  let i = 0;
  while (i < src.length) {
    const c = src[i];

    // S11: maths first, so `\(` and `\[` open maths instead of escaping the bracket.
    if (c === '$' || (c === '\\' && (src[i + 1] === '(' || src[i + 1] === '['))) {
      const span = mathSpan(ctx, i);
      if (span) {
        push(mathNode(span.tex, span.display, span.raw));
        i = span.end;
        continue;
      }
    }

    if (c === '\\' && i + 1 < src.length) {
      if (src[i + 1] === '\n') {
        push({ type: 'br' });
        i += 2;
        continue;
      }
      if (PUNCT.test(src[i + 1])) {
        buf += src[i + 1];
        i += 2;
        continue;
      }
    }

    if (c === '\n') {
      if (buf.endsWith('  ')) {
        // A hard break: drop the trailing spaces. By hand: `/ +$/` restarts at every space of
        // a long inner run and was quadratic (`x` + 100,000 spaces + `x  ` took 6 s).
        let e = buf.length;
        while (e > 0 && buf.charCodeAt(e - 1) === 32) e--;
        buf = buf.slice(0, e);
      }
      push({ type: 'br' });
      i++;
      continue;
    }

    if (c === '`') {
      const run = span0(ctx, i);
      const span = codeSpan(ctx, i);
      if (span) {
        let code = src.slice(span.codeStart, span.codeEnd).replace(/\n/g, ' ');
        if (code.length > 2 && code.startsWith(' ') && code.endsWith(' ')) code = code.slice(1, -1);
        push({ type: 'code', text: code });
        i = span.end;
        continue;
      }
      buf += '`'.repeat(run);
      i += run;
      continue;
    }

    if (c === '!' && src[i + 1] === '[') {
      const close = ctx.bracket[i + 1];
      if (close !== -1 && src[close + 1] === '(') {
        const target = linkTarget(ctx, close + 1);
        if (target) {
          // Images are NEVER loaded. They become a plain reference, clickable only outside a link.
          push({ type: 'image', alt: src.slice(i + 2, close), href: inLink ? null : safeHref(target.href) });
          i = target.end;
          continue;
        }
      }
    }

    if (c === '[') {
      const close = ctx.bracket[i];
      if (close !== -1 && src[close + 1] === '(') {
        const target = linkTarget(ctx, close + 1);
        if (target) {
          const children = parseInline(src.slice(i + 1, close), depth + 1, true);
          const href = inLink ? null : safeHref(target.href);
          if (href) push({ type: 'link', href, children, ...linkCheck(plainText(children), href) });
          else {
            // Unsafe or relative target, or a link inside a link: keep the words, drop the link.
            flush();
            for (const node of children) {
              const last = out[out.length - 1];
              if (node.type === 'text' && last?.type === 'text') last.text += node.text;
              else out.push(node);
            }
          }
          i = target.end;
          continue;
        }
      }
    }

    if (c === '<' && !inLink) {
      ANGLE_URL.lastIndex = i;
      const m = ANGLE_URL.exec(src);
      if (m) {
        const href = safeHref(m[1]);
        if (href) {
          push({ type: 'link', href, children: [{ type: 'text', text: m[1] }], ...autoLinkCheck(m[1], href) });
          i += m[0].length;
          continue;
        }
      }
    }

    if ((c === 'h' || c === 'H') && !inLink && i >= urlTriedTo && (i === 0 || /[\s(]/.test(src[i - 1]))) {
      BARE_URL.lastIndex = i;
      const m = BARE_URL.exec(src);
      if (m) {
        let len = m[0].length;
        while (len > 0 && URL_TRAIL.includes(m[0][len - 1])) len--;
        const url = m[0].slice(0, len);
        const href = safeHref(url);
        if (href) {
          push({ type: 'link', href, children: [{ type: 'text', text: url }], ...autoLinkCheck(url, href) });
          i += url.length;
          continue;
        }
        urlTriedTo = i + m[0].length;
      }
    }

    if (c === '~' && src[i + 1] === '~') {
      const end = after(ctx.tilde2, i + 2);
      if (end !== -1) {
        push({ type: 'del', children: parseInline(src.slice(i + 2, end), depth + 1, inLink) });
        i = end + 2;
        continue;
      }
    }

    if ((c === '*' || c === '_') && src[i + 1] === c && src[i + 2] && !isSpace(src[i + 2])) {
      const end = after(c === '*' ? ctx.star2 : ctx.under2, i + 2);
      if (end !== -1) {
        push({ type: 'strong', children: parseInline(src.slice(i + 2, end), depth + 1, inLink) });
        i = end + 2;
        continue;
      }
    }

    if ((c === '*' || c === '_') && src[i + 1] && !isSpace(src[i + 1]) && src[i + 1] !== c) {
      const wordBefore = i > 0 && isWord(src[i - 1]);
      if (!(c === '_' && wordBefore)) {
        let end;
        if (c === '*') end = after(ctx.star, i + 1);
        else {
          // `_` must close at a word boundary (snake_case stays as text)
          const k = lowerBound(ctx.under, i + 2);
          end = k < ctx.under.length ? ctx.underEm[k] : -1;
        }
        // `*` must not be the start of `**`
        if (end !== -1 && src[end + 1] !== c) {
          push({ type: 'em', children: parseInline(src.slice(i + 1, end), depth + 1, inLink) });
          i = end + 1;
          continue;
        }
      }
    }

    buf += c;
    i++;
  }
  flush();
  return out;
}

// ---------- blocks ----------

// Fences, table separators and headings are matched by hand: the old FENCE, TABLE_SEP and
// HEADING regexes had overlapping `\s*` / `[^`]*` / `.*?` parts that backtracked quadratically
// or worse on long lines (review 07 G1; HEADING was cubic: `# a` + 3,200 spaces + `b` took 8 s).
// The regexes left here are anchored at the start and have no overlapping quantifiers; their
// worst cases are in the adversarial corpus of tests/markdown.test.js.
const HR = /^ {0,3}([-*_])(?:\s*\1){2,}\s*$/;
const LIST_ITEM = /^(\s*)([-*+]|\d{1,9}[.)])\s+(.*)$/;
const QUOTE = /^ {0,3}>\s?(.*)$/;
const SEP_CELL = /^:?-+:?$/;

/** Tables wider or bigger than this stay text (every row is padded to the header's width). */
const MAX_TABLE_COLUMNS = 64;
const MAX_TABLE_CELLS = 20000;

/** A code fence line (up to 3 spaces, then ``` or ~~~ or longer): { marker, lang } or null. */
function matchFence(line) {
  let i = 0;
  while (i < 3 && line[i] === ' ') i++;
  const ch = line[i];
  if (ch !== '`' && ch !== '~') return null;
  let j = i;
  while (line[j] === ch) j++;
  if (j - i < 3) return null;
  const rest = line.slice(j);
  if (rest.includes('`')) return null;
  return { marker: line.slice(i, j), lang: /^\S*/.exec(rest.trimStart())[0] };
}

/** Characters JS's `\s` matches. */
const isWs = (c) => c !== undefined && SPACE.test(c);

/**
 * An ATX heading: { level, text } or null. Exactly what the old regex
 * `/^ {0,3}(#{1,6})(?:\s+(.*?))?\s*#*\s*$/` matched (tests/markdown.test.js compares them), in
 * one pass: up to 3 spaces, a run of `#`, then either nothing but a closing sequence
 * (`\s*#*\s*`), or whitespace, the text, and an optional closing sequence. A run of more than
 * six `#` is a heading (level 6, no text) only when everything after the sixth is one closing
 * sequence: `####### ` is, `####### #` is not.
 */
export function matchHeading(line) {
  let i = 0;
  while (i < 3 && line[i] === ' ') i++;
  let j = i;
  while (line[j] === '#') j++;
  const run = j - i;
  if (run === 0) return null;
  // The level's hashes end at k; extra hashes (a run over six) belong to the closing sequence.
  const k = i + Math.min(run, 6);
  // The longest tail of the form \s* #* \s*, scanned from the end (never past k).
  let e = line.length;
  while (e > k && isWs(line[e - 1])) e--;
  while (e > k && line[e - 1] === '#') e--;
  while (e > k && isWs(line[e - 1])) e--;
  if (e === k) return { level: k - i, text: '' };
  if (run > 6 || !isWs(line[j])) return null;
  let s = j;
  while (isWs(line[s])) s++;
  const text = line.slice(s, e);
  // `.` never matched a line terminator.
  if (/[\n\r\u2028\u2029]/.test(text)) return null;
  return { level: run, text };
}

/** A table separator row such as `|---|:--:|`. */
function isTableSep(line) {
  let s = line.trim();
  if (s.startsWith('|')) s = s.slice(1);
  if (s.endsWith('|')) s = s.slice(0, -1);
  return s.split('|').every((cell) => SEP_CELL.test(cell.trim()));
}

/** Whether `line`, with `next` below it, starts a table. */
function isTableStart(line, next) {
  return line.includes('|') && next !== undefined && next.includes('-') && isTableSep(next)
    && splitRow(line).length <= MAX_TABLE_COLUMNS;
}

function splitRow(line) {
  let s = line.trim();
  if (s.startsWith('|')) s = s.slice(1);
  if (s.endsWith('|') && !s.endsWith('\\|')) s = s.slice(0, -1);
  const cells = [];
  let cur = '';
  for (let i = 0; i < s.length; i++) {
    if (s[i] === '\\' && s[i + 1] === '|') {
      cur += '|';
      i++;
    } else if (s[i] === '|') {
      cells.push(cur.trim());
      cur = '';
    } else cur += s[i];
  }
  cells.push(cur.trim());
  return cells;
}

function isBlockStart(line, next) {
  return (
    matchFence(line) !== null ||
    matchHeading(line) !== null ||
    HR.test(line) ||
    LIST_ITEM.test(line) ||
    QUOTE.test(line) ||
    isTableStart(line, next)
  );
}

/**
 * S11: display maths as a block of its own: a line starting (after up to three spaces) with
 * `$$` or `\[`, closed by `$$` or `\]` at the end of the same or a later line, with no blank
 * line or code fence in between. `lines` is the block's lines; `index` (built on first use)
 * holds, for each line, the next line that has each closer and the next blank or fence line,
 * so finding a closer is one lookup and a text of many unclosed openers stays linear.
 * Returns { tex, raw, end } (end: the line after the block) or null.
 */
function mathBlockAt(lines, i, index) {
  const line = lines[i];
  let s = 0;
  while (s < 3 && line[s] === ' ') s++;
  const open = line.startsWith('$$', s) ? '$$' : line.startsWith('\\[', s) ? '\\[' : null;
  if (!open) return null;
  const close = open === '$$' ? '$$' : '\\]';
  // Where the closer starts when it ends the line (trailing spaces aside), else -1.
  const endsWithClose = (l, from) => {
    const t = l.trimEnd();
    const at = t.length - close.length;
    return at >= from && t.endsWith(close) ? at : -1;
  };
  const first = line.indexOf(close, s + 2);
  if (first !== -1) {
    // Closed on the same line: a block only when nothing follows the closer.
    const at = endsWithClose(line, s + 2);
    if (at !== first) return null;
    const tex = line.slice(s + 2, at);
    return tex.trim() ? { tex, raw: line.slice(s, at + close.length), end: i + 1 } : null;
  }
  const idx = index();
  const next = open === '$$' ? idx.nextDollar : idx.nextBracket;
  const m = next[i + 1];
  if (m >= lines.length || m >= idx.nextStop[i + 1]) return null;
  const at = endsWithClose(lines[m], 0);
  if (at === -1 || lines[m].indexOf(close) !== at) return null;
  const body = [line.slice(s + 2), ...lines.slice(i + 1, m), lines[m].slice(0, at)].join('\n');
  if (!body.trim()) return null;
  return { tex: body, raw: [line.slice(s), ...lines.slice(i + 1, m), lines[m].slice(0, at + close.length)].join('\n'), end: m + 1 };
}

/** For mathBlockAt: the next line (at or after each) with `$$`, with `\]`, and blank or a fence. */
function mathLineIndex(lines) {
  const n = lines.length;
  const nextDollar = new Int32Array(n + 1).fill(n);
  const nextBracket = new Int32Array(n + 1).fill(n);
  const nextStop = new Int32Array(n + 1).fill(n);
  for (let k = n - 1; k >= 0; k--) {
    const l = lines[k];
    nextDollar[k] = l.includes('$$') ? k : nextDollar[k + 1];
    nextBracket[k] = l.includes('\\]') ? k : nextBracket[k + 1];
    nextStop[k] = !l.trim() || matchFence(l) ? k : nextStop[k + 1];
  }
  return { nextDollar, nextBracket, nextStop };
}

/**
 * The block tree of model text. Maths is counted across the whole text (MAX_MATH_PER_MESSAGE),
 * so call this once per message.
 */
export function parseMarkdown(text, depth = 0) {
  if (mathCount) return parseBlocks(text, depth);
  mathCount = { n: 0 };
  try {
    return parseBlocks(text, depth);
  } finally {
    mathCount = null;
  }
}

function parseBlocks(text, depth) {
  const src = String(text ?? '').replace(/\r\n?/g, '\n');
  const lines = src.split('\n');
  const blocks = [];
  let built = null;
  const index = () => (built ??= mathLineIndex(lines));
  let i = 0;

  while (i < lines.length) {
    const line = lines[i];

    if (!line.trim()) {
      i++;
      continue;
    }

    const math = mathBlockAt(lines, i, index);
    if (math) {
      blocks.push(mathNode(math.tex, true, math.raw));
      i = math.end;
      continue;
    }

    const fence = matchFence(line);
    if (fence) {
      const { marker } = fence;
      const body = [];
      i++;
      let closed = false;
      while (i < lines.length) {
        const l = lines[i];
        const trimmed = l.trim();
        if (trimmed.startsWith(marker[0].repeat(marker.length)) && /^[`~]+$/.test(trimmed)) {
          closed = true;
          i++;
          break;
        }
        body.push(l);
        i++;
      }
      // An unclosed fence (still streaming) shows the rest as code.
      blocks.push({ type: 'code', lang: fence.lang.slice(0, 30), text: body.join('\n'), open: !closed });
      continue;
    }

    const heading = matchHeading(line);
    if (heading) {
      blocks.push({ type: 'heading', level: heading.level, children: parseInline(heading.text) });
      i++;
      continue;
    }

    if (HR.test(line)) {
      blocks.push({ type: 'hr' });
      i++;
      continue;
    }

    if (QUOTE.test(line) && depth < 6) {
      const inner = [];
      while (i < lines.length && lines[i].trim() && QUOTE.test(lines[i])) {
        inner.push(lines[i].match(QUOTE)[1]);
        i++;
      }
      blocks.push({ type: 'quote', children: parseBlocks(inner.join('\n'), depth + 1) });
      continue;
    }

    if (isTableStart(line, lines[i + 1])) {
      const head = splitRow(line);
      const align = splitRow(lines[i + 1]).map((c) =>
        c.startsWith(':') && c.endsWith(':') ? 'center' : c.endsWith(':') ? 'right' : c.startsWith(':') ? 'left' : null,
      );
      i += 2;
      const rows = [];
      const maxRows = Math.floor(MAX_TABLE_CELLS / head.length) - 1;
      while (i < lines.length && rows.length < maxRows && lines[i].trim() && lines[i].includes('|')) {
        rows.push(splitRow(lines[i]));
        i++;
      }
      const width = head.length;
      blocks.push({
        type: 'table',
        head: head.map((c) => parseInline(c)),
        align: align.slice(0, width),
        rows: rows.map((r) => Array.from({ length: width }, (_, k) => parseInline(r[k] ?? ''))),
      });
      continue;
    }

    const li = line.match(LIST_ITEM);
    if (li) {
      const ordered = /\d/.test(li[2]);
      const start = ordered ? parseInt(li[2], 10) : 1;
      const baseIndent = li[1].replace(/\t/g, '    ').length;
      const items = [];
      while (i < lines.length) {
        const l = lines[i];
        const m = l.match(LIST_ITEM);
        if (m) {
          const indent = m[1].replace(/\t/g, '    ').length;
          const isOrdered = /\d/.test(m[2]);
          if (indent <= baseIndent && isOrdered !== ordered) break;
          let body = m[3];
          let task = null;
          const t = body.match(/^\[([ xX])\]\s+(.*)$/);
          if (t) {
            task = t[1] !== ' ';
            body = t[2];
          }
          items.push({
            level: Math.min(4, Math.max(0, Math.floor((indent - baseIndent) / 2))),
            ordered: isOrdered,
            start: isOrdered ? parseInt(m[2], 10) : 1,
            task,
            text: body,
          });
          i++;
        } else if (l.trim() && /^\s{2,}/.test(l) && items.length) {
          items[items.length - 1].text += '\n' + l.trim(); // continuation line
          i++;
        } else if (!l.trim() && i + 1 < lines.length && LIST_ITEM.test(lines[i + 1])) {
          i++; // blank line between items
        } else break;
      }
      blocks.push({
        type: 'list',
        ordered,
        start,
        items: items.map((it) => ({
          level: it.level,
          ordered: it.ordered,
          start: it.start,
          task: it.task,
          children: parseInline(it.text),
        })),
      });
      continue;
    }

    // paragraph
    const para = [line];
    i++;
    while (i < lines.length && lines[i].trim() && !isBlockStart(lines[i], lines[i + 1]) && !mathBlockAt(lines, i, index)) {
      para.push(lines[i]);
      i++;
    }
    blocks.push({ type: 'paragraph', children: parseInline(para.join('\n').trim()) });
  }
  return blocks;
}
