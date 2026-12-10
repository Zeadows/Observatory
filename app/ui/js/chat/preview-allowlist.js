// What a code preview may contain. Ported unchanged from LOCAL (public/js/preview-allowlist.js,
// step 9c, Part 4). ONE list, used by both sides:
// - chat/preview-sanitize.js (the page) keeps only these elements, attributes and references;
// - the core (app/src-tauri/src/preview/check.rs, a Rust port of LOCAL's server/preview/check.js
//   and of this list) refuses any stored page with anything else. Both copies are checked against
//   app/ui/tests/fixtures/preview-allowlist.json, so a change here must be made there too.
// Rule of thumb: layout and look only. Nothing that can point the browser at an address, except
// data: pictures and fonts, and #id references inside a drawing (SVG). No scripts, frames, media,
// links that go anywhere, forms that send, or page-level instructions (base, refresh, preconnect...).

export const HTML_NS = 'http://www.w3.org/1999/xhtml';
export const SVG_NS = 'http://www.w3.org/2000/svg';

/** Page structure (exactly once, in this order). */
export const STRUCTURE = new Set(['html', 'head', 'body']);

/** HTML elements kept (with their allowed attributes on top of GLOBAL_ATTRS). */
// Both lists are lookup tables without a prototype, so names like "constructor" are not found in them.
export const HTML_ELEMENTS = Object.assign(Object.create(null), {
  title: [], style: [], meta: ['charset', 'name', 'content'],
  a: [], abbr: [], address: [], article: [], aside: [], b: [], bdi: [], bdo: [], blockquote: [], br: [],
  button: ['type', 'disabled', 'name', 'value'], caption: [], cite: [], code: [], col: ['span'], colgroup: ['span'],
  data: ['value'], dd: [], del: ['datetime'], details: ['open'], dfn: [], div: [], dl: [], dt: [], em: [],
  fieldset: ['disabled', 'name'], figcaption: [], figure: [], footer: [], h1: [], h2: [], h3: [], h4: [], h5: [], h6: [],
  header: [], hgroup: [], hr: [], i: [], img: ['src', 'alt', 'width', 'height', 'loading', 'decoding'],
  input: ['type', 'name', 'value', 'placeholder', 'checked', 'disabled', 'readonly', 'required', 'min', 'max', 'step',
    'maxlength', 'minlength', 'size', 'autocomplete', 'pattern', 'multiple'],
  ins: ['datetime'], kbd: [], label: ['for'], legend: [], li: ['value'], main: [], mark: [], menu: [],
  meter: ['value', 'min', 'max', 'low', 'high', 'optimum'], nav: [], ol: ['start', 'reversed', 'type'],
  optgroup: ['label', 'disabled'], option: ['value', 'selected', 'disabled', 'label'], output: ['for', 'name'],
  p: [], pre: [], progress: ['value', 'max'], q: [], rp: [], rt: [], ruby: [], s: [], samp: [], section: [],
  select: ['name', 'multiple', 'disabled', 'size', 'required'], small: [], span: [], strong: [], sub: [], summary: [],
  sup: [], table: [], tbody: [], td: ['colspan', 'rowspan', 'headers'], textarea: ['name', 'rows', 'cols', 'placeholder',
    'disabled', 'readonly', 'required', 'maxlength', 'wrap'], tfoot: [], th: ['colspan', 'rowspan', 'headers', 'scope', 'abbr'],
  thead: [], time: ['datetime'], tr: [], u: [], ul: [], var: [], wbr: [],
  svg: ['viewBox', 'preserveAspectRatio', 'width', 'height', 'x', 'y', 'fill', 'stroke', 'stroke-width', 'focusable'],
});
export const HTML_VOID = new Set(['br', 'col', 'hr', 'img', 'input', 'meta', 'wbr']);
/** Kept only as text, never as markup (RCDATA). */
export const TEXT_ONLY = new Set(['title', 'textarea']);

const SVG_SHAPE = ['fill', 'fill-opacity', 'fill-rule', 'stroke', 'stroke-width', 'stroke-linecap', 'stroke-linejoin',
  'stroke-dasharray', 'stroke-dashoffset', 'stroke-opacity', 'stroke-miterlimit', 'opacity', 'transform', 'clip-path',
  'clip-rule', 'mask', 'visibility', 'display', 'vector-effect', 'color'];
/** SVG elements kept (case as in the DOM), with their allowed attributes. */
export const SVG_ELEMENTS = Object.assign(Object.create(null), {
  g: SVG_SHAPE, defs: [], title: [], desc: [], symbol: ['viewBox', 'preserveAspectRatio', ...SVG_SHAPE],
  path: ['d', 'pathLength', ...SVG_SHAPE], circle: ['cx', 'cy', 'r', ...SVG_SHAPE], ellipse: ['cx', 'cy', 'rx', 'ry', ...SVG_SHAPE],
  line: ['x1', 'y1', 'x2', 'y2', ...SVG_SHAPE], polyline: ['points', ...SVG_SHAPE], polygon: ['points', ...SVG_SHAPE],
  rect: ['x', 'y', 'width', 'height', 'rx', 'ry', ...SVG_SHAPE],
  text: ['x', 'y', 'dx', 'dy', 'text-anchor', 'dominant-baseline', 'font-size', 'font-family', 'font-weight', 'letter-spacing', ...SVG_SHAPE],
  tspan: ['x', 'y', 'dx', 'dy', 'text-anchor', 'dominant-baseline', 'font-size', 'font-family', 'font-weight', ...SVG_SHAPE],
  linearGradient: ['x1', 'y1', 'x2', 'y2', 'gradientUnits', 'gradientTransform', 'spreadMethod'],
  radialGradient: ['cx', 'cy', 'r', 'fx', 'fy', 'gradientUnits', 'gradientTransform', 'spreadMethod'],
  stop: ['offset', 'stop-color', 'stop-opacity'], clipPath: ['clipPathUnits'], mask: ['x', 'y', 'width', 'height', 'maskUnits'],
  use: ['href', 'x', 'y', 'width', 'height', ...SVG_SHAPE],
});
const SVG_BY_LOWER = new Map(Object.keys(SVG_ELEMENTS).map((k) => [k.toLowerCase(), k]));
/** The real (case-correct) SVG tag name, or null. */
export const svgName = (name) => SVG_BY_LOWER.get(String(name).toLowerCase()) ?? null;

/** On every kept element. Plus aria-* and data-* (checked by name pattern). */
export const GLOBAL_ATTRS = ['id', 'class', 'title', 'lang', 'dir', 'hidden', 'role', 'tabindex', 'style', 'translate'];
const ARIA_DATA = /^(aria|data)-[a-z0-9_.-]{1,60}$/;
const INPUT_TYPES = new Set(['text', 'email', 'password', 'search', 'tel', 'url', 'number', 'range', 'date', 'time',
  'datetime-local', 'month', 'week', 'color', 'checkbox', 'radio', 'submit', 'reset', 'button', 'hidden']);
export const DATA_IMAGE = /^data:image\/(png|gif|jpeg|webp|avif|bmp|svg\+xml)[;,]/i;

/**
 * May this attribute stay? `tag` is the kept element name, `svg` says which list. Values are checked too:
 * the only addresses allowed anywhere are data: pictures (img src) and #id references (SVG).
 */
export function attrAllowed(tag, name, value, svg = false) {
  const list = svg ? SVG_ELEMENTS[tag] : (HTML_ELEMENTS[tag] ?? (STRUCTURE.has(tag) ? [] : null));
  if (!list) return false;
  if (!(GLOBAL_ATTRS.includes(name) || list.includes(name) || ARIA_DATA.test(name))) return false;
  if (typeof value !== 'string' || value.length > 100_000) return false;
  if (name === 'style') return cssTextLooksSafe(value);
  // Trim only what the browser's address reader trims (control characters and spaces), not &nbsp; etc.
  // By hand: `/[\u0000- ]+$/g` restarted at every space of a long inner run (quadratic).
  if (!svg && tag === 'img' && name === 'src') return DATA_IMAGE.test(trimControlsAndSpaces(value));
  if (!svg && tag === 'input' && name === 'type') return INPUT_TYPES.has(value.trim().toLowerCase());
  if (!svg && tag === 'meta') {
    if (name === 'charset') return /^utf-8$/i.test(value);
    if (name === 'name') return value === 'viewport';
    if (name === 'content') return /^[\w\s=,.-]{0,200}$/.test(value);
  }
  if (svg && name === 'href') return /^#[A-Za-z_][\w.-]{0,100}$/.test(value);
  // Drawing attributes such as fill and stroke are read as CSS: no escapes or comments (they could
  // hide "url(" from the check below) and none of the functions that take an address.
  if ((svg || tag === 'svg') && (/\\|\/\*/.test(value) || BLOCKED_FUNCTIONS.test(value))) return false;
  // Anything else must not reference an address: url(...) only as url(#id) (SVG paint and clip references).
  // (`\)[\w\s]*$`, not `\)\s*[\w\s]*$`: the two overlapping runs were quadratic; same matches.)
  if (/url\s*\(/i.test(value)) return svg && /^\s*url\(\s*(["']?)#[A-Za-z_][\w.-]{0,100}\1\s*\)[\w\s]*$/.test(value);
  return true;
}

/** `value` without leading and trailing control characters and spaces (U+0000–U+0020). */
function trimControlsAndSpaces(value) {
  let s = 0;
  let e = value.length;
  while (s < e && value.charCodeAt(s) <= 32) s++;
  while (e > s && value.charCodeAt(e - 1) <= 32) e--;
  return value.slice(s, e);
}

/**
 * The CSS that is not inside a string or a comment, read left to right the way the browser reads it
 * (so a quote inside a comment, or a comment marker inside a string, can't confuse the check).
 * Each string becomes "" and each comment a space. null if a string or comment is never closed.
 */
export function cssOutsideStrings(css) {
  let out = '';
  for (let i = 0; i < css.length; ) {
    const c = css[i];
    if (c === '/' && css[i + 1] === '*') {
      const end = css.indexOf('*/', i + 2);
      if (end < 0) return null;
      out += ' ';
      i = end + 2;
    } else if (c === '"' || c === "'") {
      let j = i + 1;
      for (; j < css.length && css[j] !== c; j++) {
        if (css[j] === '\n' || css[j] === '\r' || css[j] === '\f') return null; // a broken string
        if (css[j] === '\\') j++;
      }
      if (j >= css.length) return null;
      out += '""';
      i = j + 1;
    } else {
      out += c;
      i++;
    }
  }
  return out;
}

const BLOCKED_FUNCTIONS =/(^|[^a-z0-9_-])(-webkit-|-moz-)?(image-set|image|cross-fade|element|src|paint)\s*\(/i;

/**
 * A conservative check of CSS text (a whole <style> or one style="" value), as the sanitiser writes it.
 * Allowed addresses: url("data:...") only. No @import/@namespace, no functions that take an address as
 * a string, no backslash escapes outside quoted strings (they can hide "url(" from simple checks),
 * and never "</" (could end a <style> early).
 */
export function cssTextLooksSafe(css) {
  if (typeof css !== 'string') return false;
  if (css.includes('</') || /@(import|namespace)\b/i.test(css)) return false;
  const outside = cssOutsideStrings(css);
  if (outside === null || outside.includes('\\')) return false;
  if (BLOCKED_FUNCTIONS.test(outside)) return false;
  // Every url( must be url("data:...").
  const re = /url\s*\(/gi;
  let m;
  while ((m = re.exec(css))) {
    if (!/^url\s*\(\s*["']data:/i.test(css.slice(m.index, m.index + 40))) return false;
  }
  return true;
}
