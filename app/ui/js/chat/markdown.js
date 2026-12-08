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
//
// Differences from LOCAL: only http(s) links (no mailto), since a link can only ever be handed
// to the system browser.

const SAFE_PROTOCOLS = new Set(['http:', 'https:']);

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
const HOSTLIKE = /^(?:www\.)?((?:[a-z0-9-]+\.)+([a-z]{2,}))(?::\d+)?(?:[/?#]\S*)?$/i;

const bareHost = (h) => String(h ?? '').toLowerCase().replace(/^www\./, '').replace(/\.$/, '');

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
  return /^www\./i.test(t) || COMMON_TLDS.has(m[2].toLowerCase()) ? bareHost(m[1]) : null;
}

/**
 * Compares a link's words with where it really goes. `mismatch`: the words don't name the real
 * host, so the page shows the host beside the link. `deceptive`: the words read as a different
 * address, so the page asks before opening. `host`: the real host.
 */
export function linkCheck(words, href) {
  let host;
  try {
    host = bareHost(new URL(href).hostname);
  } catch {
    return {};
  }
  const claimed = claimedHost(words);
  const deceptive = Boolean(claimed) && claimed !== host;
  const mismatch = deceptive || !String(words ?? '').toLowerCase().includes(host);
  return mismatch ? { mismatch, deceptive, host } : {};
}

// ---------- inline ----------

const PUNCT = /[!"#$%&'()*+,\-./:;<=>?@[\\\]^_`{|}~]/;

function findClosing(src, from, delim) {
  let i = from;
  while (i < src.length) {
    if (src[i] === '\\') {
      i += 2;
      continue;
    }
    if (src[i] === '`') {
      // skip code spans so delimiters inside code don't count
      let run = 0;
      while (src[i + run] === '`') run++;
      const end = src.indexOf('`'.repeat(run), i + run);
      if (end === -1) {
        i += run;
        continue;
      }
      i = end + run;
      continue;
    }
    if (src.startsWith(delim, i) && i > from && !/\s/.test(src[i - 1])) return i;
    i++;
  }
  return -1;
}

function parseLinkTarget(src, i) {
  // src[i] === '(' ; returns { href, end } or null. Allows one level of nested parens.
  let depth = 0;
  for (let j = i; j < src.length; j++) {
    const c = src[j];
    if (c === '\\') {
      j++;
      continue;
    }
    if (c === '(') depth++;
    else if (c === ')') {
      depth--;
      if (depth === 0) {
        let inner = src.slice(i + 1, j).trim();
        // drop an optional "title"
        const t = inner.match(/^(\S+)\s+["'(].*["')]$/);
        if (t) inner = t[1];
        if (inner.startsWith('<') && inner.endsWith('>')) inner = inner.slice(1, -1);
        return { href: inner, end: j + 1 };
      }
    } else if (c === '\n') return null;
  }
  return null;
}

function findBracketEnd(src, i) {
  // src[i] === '[' ; returns index of matching ']'
  let depth = 0;
  for (let j = i; j < src.length; j++) {
    const c = src[j];
    if (c === '\\') {
      j++;
      continue;
    }
    if (c === '[') depth++;
    else if (c === ']') {
      depth--;
      if (depth === 0) return j;
    }
  }
  return -1;
}

const BARE_URL = /^https?:\/\/[^\s<>"'`]+/i;

export function parseInline(src, depth = 0) {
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

  let i = 0;
  while (i < src.length) {
    const c = src[i];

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
      if (buf.endsWith('  ')) buf = buf.replace(/ +$/, '');
      push({ type: 'br' });
      i++;
      continue;
    }

    if (c === '`') {
      let run = 0;
      while (src[i + run] === '`') run++;
      const fence = '`'.repeat(run);
      const end = src.indexOf(fence, i + run);
      if (end !== -1 && src[end + run] !== '`') {
        let code = src.slice(i + run, end).replace(/\n/g, ' ');
        if (code.length > 2 && code.startsWith(' ') && code.endsWith(' ')) code = code.slice(1, -1);
        push({ type: 'code', text: code });
        i = end + run;
        continue;
      }
      buf += fence;
      i += run;
      continue;
    }

    if (c === '!' && src[i + 1] === '[') {
      const close = findBracketEnd(src, i + 1);
      if (close !== -1 && src[close + 1] === '(') {
        const target = parseLinkTarget(src, close + 1);
        if (target) {
          // Images are NEVER loaded. They become a plain, clickable reference.
          push({ type: 'image', alt: src.slice(i + 2, close), href: safeHref(target.href) });
          i = target.end;
          continue;
        }
      }
    }

    if (c === '[') {
      const close = findBracketEnd(src, i);
      if (close !== -1 && src[close + 1] === '(') {
        const target = parseLinkTarget(src, close + 1);
        if (target) {
          const children = parseInline(src.slice(i + 1, close), depth + 1);
          const href = safeHref(target.href);
          if (href) push({ type: 'link', href, children, ...linkCheck(plainText(children), href) });
          else {
            // Unsafe or relative target: keep the words, drop the link.
            flush();
            out.push(...children);
          }
          i = target.end;
          continue;
        }
      }
    }

    if (c === '<') {
      const m = src.slice(i).match(/^<(https?:[^\s<>]+)>/i);
      if (m) {
        const href = safeHref(m[1]);
        if (href) {
          push({ type: 'link', href, children: [{ type: 'text', text: m[1] }] });
          i += m[0].length;
          continue;
        }
      }
    }

    if ((c === 'h' || c === 'H') && (i === 0 || /[\s(]/.test(src[i - 1]))) {
      const m = src.slice(i).match(BARE_URL);
      if (m) {
        let url = m[0].replace(/[.,;:!?)\]]+$/, '');
        const href = safeHref(url);
        if (href) {
          push({ type: 'link', href, children: [{ type: 'text', text: url }] });
          i += url.length;
          continue;
        }
      }
    }

    if (c === '~' && src[i + 1] === '~') {
      const end = findClosing(src, i + 2, '~~');
      if (end !== -1) {
        push({ type: 'del', children: parseInline(src.slice(i + 2, end), depth + 1) });
        i = end + 2;
        continue;
      }
    }

    if ((c === '*' || c === '_') && src[i + 1] === c && src[i + 2] && !/\s/.test(src[i + 2])) {
      const delim = c + c;
      const end = findClosing(src, i + 2, delim);
      if (end !== -1) {
        push({ type: 'strong', children: parseInline(src.slice(i + 2, end), depth + 1) });
        i = end + 2;
        continue;
      }
    }

    if ((c === '*' || c === '_') && src[i + 1] && !/\s/.test(src[i + 1]) && src[i + 1] !== c) {
      const wordBefore = i > 0 && /\w/.test(src[i - 1]);
      if (!(c === '_' && wordBefore)) {
        let end = findClosing(src, i + 1, c);
        // `_` must close at a word boundary (snake_case stays as text)
        while (end !== -1 && c === '_' && /\w/.test(src[end + 1] || '')) end = findClosing(src, end + 1, c);
        // `*` must not be the start of `**`
        if (end !== -1 && src[end + 1] !== c) {
          push({ type: 'em', children: parseInline(src.slice(i + 1, end), depth + 1) });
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

const FENCE = /^ {0,3}(`{3,}|~{3,})\s*([^`\s]*)[^`]*$/;
const HEADING = /^ {0,3}(#{1,6})(?:\s+(.*?))?\s*#*\s*$/;
const HR = /^ {0,3}([-*_])(?:\s*\1){2,}\s*$/;
const LIST_ITEM = /^(\s*)([-*+]|\d{1,9}[.)])\s+(.*)$/;
const QUOTE = /^ {0,3}>\s?(.*)$/;
const TABLE_SEP = /^\s*\|?\s*:?-{1,}:?\s*(\|\s*:?-{1,}:?\s*)*\|?\s*$/;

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
    FENCE.test(line) ||
    HEADING.test(line) ||
    HR.test(line) ||
    LIST_ITEM.test(line) ||
    QUOTE.test(line) ||
    (line.includes('|') && next !== undefined && TABLE_SEP.test(next) && next.includes('-'))
  );
}

export function parseMarkdown(text, depth = 0) {
  const src = String(text ?? '').replace(/\r\n?/g, '\n');
  const lines = src.split('\n');
  const blocks = [];
  let i = 0;

  while (i < lines.length) {
    const line = lines[i];

    if (!line.trim()) {
      i++;
      continue;
    }

    const fence = line.match(FENCE);
    if (fence) {
      const marker = fence[1];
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
      blocks.push({ type: 'code', lang: fence[2].slice(0, 30), text: body.join('\n'), open: !closed });
      continue;
    }

    const heading = line.match(HEADING);
    if (heading) {
      blocks.push({ type: 'heading', level: heading[1].length, children: parseInline(heading[2] || '') });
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
      blocks.push({ type: 'quote', children: parseMarkdown(inner.join('\n'), depth + 1) });
      continue;
    }

    if (line.includes('|') && i + 1 < lines.length && TABLE_SEP.test(lines[i + 1]) && lines[i + 1].includes('-')) {
      const head = splitRow(line);
      const align = splitRow(lines[i + 1]).map((c) =>
        c.startsWith(':') && c.endsWith(':') ? 'center' : c.endsWith(':') ? 'right' : c.startsWith(':') ? 'left' : null,
      );
      i += 2;
      const rows = [];
      while (i < lines.length && lines[i].trim() && lines[i].includes('|')) {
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
    while (i < lines.length && lines[i].trim() && !isBlockStart(lines[i], lines[i + 1])) {
      para.push(lines[i]);
      i++;
    }
    blocks.push({ type: 'paragraph', children: parseInline(para.join('\n').trim()) });
  }
  return blocks;
}
