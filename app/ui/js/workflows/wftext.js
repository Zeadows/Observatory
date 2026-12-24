// Text for the canvas: wrapped into lines that fit, and Markdown reduced to plain styled lines
// for the Show box (the whole text, properly formatted, is a click away). Pure: no DOM.

/** The longest start of `text` that fits `width`; at least one character. */
function fitCount(text, width, measure) {
  if (measure(text) <= width) return text.length;
  let low = 1;
  let high = text.length;
  while (low < high) {
    const mid = Math.ceil((low + high) / 2);
    if (measure(text.slice(0, mid)) <= width) low = mid;
    else high = mid - 1;
  }
  // Never between the halves of one character.
  const code = text.charCodeAt(low - 1);
  return code >= 0xd800 && code <= 0xdbff ? low + 1 : low;
}

/**
 * `text` in lines no wider than `width` (`measure(s)` gives a width), at most `most` of them:
 * { lines, cut }. Lines break at spaces, and inside a word only when it is wider than a line.
 */
export function wrapLines(text, width, measure, most = Infinity) {
  const lines = [];
  // A paragraph is measured in pieces, so a huge one costs no more than what is shown of it.
  const piece = 400;
  for (const raw of String(text).split(/\r?\n/)) {
    let rest = raw.replace(/\t/g, '  ');
    do {
      if (lines.length >= most) return { lines, cut: true };
      const part = rest.length > piece ? rest.slice(0, piece) : rest;
      const n = fitCount(part, width, measure);
      if (n >= rest.length) {
        lines.push(rest);
        rest = '';
      } else {
        const space = rest[n] === ' ' ? n : rest.lastIndexOf(' ', n - 1);
        const at = space > 0 ? space : n;
        lines.push(rest.slice(0, at));
        rest = rest.slice(at).replace(/^ /, '');
      }
    } while (rest);
  }
  return { lines, cut: false };
}

/** `text` cut to fit `width` with "…" at its end. */
export function clipLine(text, width, measure) {
  const s = String(text);
  if (measure(s) <= width) return s;
  const room = width - measure('…');
  if (room <= 0) return '…';
  const part = s.length > 400 ? s.slice(0, 400) : s;
  return `${part.slice(0, fitCount(part, room, measure)).trimEnd()}…`;
}

/**
 * The end of a text that is still being written: at least `least` characters. It starts at a line
 * or at a fixed place that moves on rarely, so its lines don't break anew with every word.
 */
export function steadyTail(text, least) {
  const at = text.length - least;
  if (at <= 0) return text;
  return text.slice(Math.max(text.lastIndexOf('\n', at - 1) + 1, Math.floor(at / 1000) * 1000));
}

const plainWords = (s) => s
  .replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1')
  .replace(/(\*\*|__)(?=\S)(.*?\S)\1/g, '$2')
  .replace(/(^|[^\w*])\*(?=\S)([^*]*\S)\*(?!\w)/g, '$1$2')
  .replace(/`([^`]+)`/g, '$1');

/** Markdown as styled lines: [{ text, style: 'plain'|'head'|'code'|'item'|'quote', indent }]. */
export function lightMarkdown(text, most = 400) {
  const out = [];
  let code = false;
  for (const line of String(text).split(/\r?\n/)) {
    if (out.length >= most) break;
    if (/^\s*(```|~~~)/.test(line)) {
      code = !code;
      continue;
    }
    if (code) {
      out.push({ text: line, style: 'code', indent: 0 });
      continue;
    }
    const head = /^#{1,6}\s+(.*?)\s*#*$/.exec(line);
    const item = /^(\s*)([-*+]|\d{1,4}[.)])\s+(.*)$/.exec(line);
    const quote = /^\s*>\s?(.*)$/.exec(line);
    if (head) out.push({ text: plainWords(head[1]), style: 'head', indent: 0 });
    else if (item) out.push({ text: `${/\d/.test(item[2]) ? item[2] : '•'} ${plainWords(item[3])}`, style: 'item', indent: Math.min(3, Math.floor(item[1].length / 2)) });
    else if (quote) out.push({ text: plainWords(quote[1]), style: 'quote', indent: 1 });
    else out.push({ text: plainWords(line), style: 'plain', indent: 0 });
  }
  return out;
}
