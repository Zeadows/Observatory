// Makes a model-written page safe to preview. JavaScript stays OFF. Ported unchanged from LOCAL
// (public/js/preview-sanitize.js, step 9c, Part 4); in Observatory the core re-checks the result
// (app/src-tauri/src/preview/check.rs) before it is shown.
//
// How:
// 1. The browser's own HTML parser (DOMParser) reads the code into a DETACHED document. Such a
//    document has no window: nothing in it runs, loads or connects, and nothing from it is ever put
//    into this page.
// 2. We walk that tree and keep only what preview-allowlist.js allows (elements, attributes,
//    references). CSS is read by the browser's own CSS parser (a stylesheet that is never attached)
//    and kept declaration by declaration, only if it references no address except data:.
// 3. We write a brand-new page from the kept parts, escaping every text and attribute value, so the
//    output can only contain allowed tags and attributes. The core checks it again (preview/check.rs).
// The original code is never changed: it stays in the chat, and "Copy code" copies the original.
import {
  HTML_NS, SVG_NS, HTML_ELEMENTS, HTML_VOID, TEXT_ONLY, SVG_ELEMENTS, svgName, attrAllowed, cssTextLooksSafe,
} from './preview-allowlist.js';

/** Left out together with everything inside them. Other unknown elements are unwrapped (content kept). */
const DROP_WITH_CONTENT = new Set([
  'script', 'template', 'iframe', 'frame', 'frameset', 'object', 'embed', 'applet', 'link', 'base', 'noembed',
  'noframes', 'audio', 'video', 'source', 'track', 'portal', 'fencedframe', 'math', 'canvas', 'map', 'area',
  'dialog', 'slot', 'head', 'xmp', 'plaintext', 'selectedcontent',
]);

const esc = (s) => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;').replace(/ /g, '&nbsp;');

function makeReport() {
  const counts = new Map();
  return {
    note(what) {
      counts.set(what, (counts.get(what) ?? 0) + 1);
    },
    list: () => [...counts].map(([what, count]) => ({ what, count })),
  };
}

// ---------------------------------------------------------------- CSS

function safeDecl(name, value) {
  if (!/^(--[A-Za-z_][\w-]*|-?[a-z][a-z0-9-]*)$/.test(name)) return false;
  if (value.includes('</')) return false;
  if (name.startsWith('--') && value.includes('\\')) return false; // custom properties keep raw text
  return cssTextLooksSafe(value);
}

// Shorthands whose name is not a prefix of their parts.
const SHORTHAND_OF = {
  top: 'inset', right: 'inset', bottom: 'inset', left: 'inset',
  'align-items': 'place-items', 'justify-items': 'place-items',
  'align-content': 'place-content', 'justify-content': 'place-content',
  'align-self': 'place-self', 'justify-self': 'place-self',
  'row-gap': 'gap', 'column-gap': 'gap',
};

/**
 * When a shorthand uses var() (e.g. background: linear-gradient(var(--brand), #fff)), the browser
 * reports each part as "" until the page is shown, and only the shorthand holds the text. Find it.
 */
function shorthandFor(style, name) {
  const candidates = SHORTHAND_OF[name] ? [SHORTHAND_OF[name]] : [];
  const parts = name.split('-');
  for (let n = parts.length - 1; n >= 1; n--) {
    const c = parts.slice(0, n).join('-');
    if (c && c !== '-' && !c.endsWith('-')) candidates.push(c);
  }
  for (const c of candidates) {
    const v = style.getPropertyValue(c);
    if (v) return [c, v];
  }
  return null;
}

function cleanDecls(style, r) {
  let out = '';
  const done = new Set();
  for (let i = 0; i < style.length; i++) {
    let prop = style[i];
    let value = style.getPropertyValue(prop);
    if (!value) {
      const sh = shorthandFor(style, prop);
      if (!sh) {
        r.note('CSS that could not be read');
        continue;
      }
      [prop, value] = sh;
    }
    if (done.has(prop)) continue;
    done.add(prop);
    if (safeDecl(prop, value)) out += `${prop}:${value}${style.getPropertyPriority(prop) ? ' !important' : ''};`;
    else r.note('CSS with a web address');
  }
  return out;
}

/** A style="" value, read by the same CSS parser as <style> (a detached element has no parsed style). */
function cleanStyleAttr(text, r) {
  let sheet;
  try {
    sheet = new CSSStyleSheet(); // never attached to any page
    sheet.replaceSync(`x{${text}}`);
  } catch {
    r.note('CSS that could not be read');
    return '';
  }
  const rule = sheet.cssRules[0];
  if (!(rule instanceof CSSStyleRule) || rule.selectorText !== 'x') {
    r.note('CSS that could not be read');
    return '';
  }
  return cleanDecls(rule.style, r); // only this rule's own declarations; anything after a "}" is ignored
}

const header = (rule) => rule.cssText.slice(0, rule.cssText.indexOf('{')).trim();
const has = (name) => typeof globalThis[name] === 'function';

function cleanRules(list, r) {
  let out = '';
  for (const rule of list) {
    if (has('CSSStyleRule') && rule instanceof CSSStyleRule) {
      if (rule.selectorText.includes('</') || !cssTextLooksSafe(rule.selectorText)) {
        r.note('CSS rule');
        continue;
      }
      out += `${rule.selectorText}{${cleanDecls(rule.style, r)}${rule.cssRules?.length ? cleanRules(rule.cssRules, r) : ''}}`;
    } else if (has('CSSNestedDeclarations') && rule instanceof CSSNestedDeclarations) {
      out += cleanDecls(rule.style, r);
    } else if (has('CSSKeyframesRule') && rule instanceof CSSKeyframesRule) {
      const h = header(rule);
      if (!cssTextLooksSafe(h)) {
        r.note('CSS rule');
        continue;
      }
      let frames = '';
      for (const kf of rule.cssRules) frames += `${kf.keyText}{${cleanDecls(kf.style, r)}}`;
      out += `${h}{${frames}}`;
    } else if (has('CSSFontFaceRule') && rule instanceof CSSFontFaceRule) {
      out += `@font-face{${cleanDecls(rule.style, r)}}`;
    } else if (has('CSSLayerStatementRule') && rule instanceof CSSLayerStatementRule) {
      if (cssTextLooksSafe(rule.cssText)) out += rule.cssText;
    } else if (has('CSSPageRule') && rule instanceof CSSPageRule) {
      r.note('@page');
    } else if (has('CSSGroupingRule') && rule instanceof CSSGroupingRule) {
      // @media, @supports, @container, @layer {...}, @scope, @starting-style
      const h = header(rule);
      if (!h.startsWith('@') || h.includes('</') || !cssTextLooksSafe(h)) {
        r.note('CSS rule');
        continue;
      }
      out += `${h}{${cleanRules(rule.cssRules, r)}}`;
    } else {
      r.note(rule.cssText.trim().startsWith('@import') ? '@import' : 'CSS rule');
    }
  }
  return out;
}

function cleanCss(text, r) {
  let sheet;
  try {
    sheet = new CSSStyleSheet(); // never attached to any page
    sheet.replaceSync(text); // @import is ignored here by the browser, and is never kept by us
  } catch {
    r.note('CSS that could not be read');
    return '';
  }
  if (/@import/i.test(text)) r.note('@import');
  const css = cleanRules(sheet.cssRules, r);
  return cssTextLooksSafe(css) ? css : (r.note('CSS'), '');
}

// ---------------------------------------------------------------- HTML

function attrs(el, tag, svg, r) {
  let out = '';
  for (const a of el.attributes) {
    let value = a.value;
    if (a.name === 'style') {
      value = cleanStyleAttr(a.value, r);
      if (!value) continue;
    }
    if (attrAllowed(tag, a.name, value, svg)) out += ` ${a.name}="${esc(value)}"`;
    else r.note(`${a.name}=`);
  }
  return out;
}

function kids(node, inSvg, r) {
  let out = '';
  for (const ch of node.childNodes) out += one(ch, inSvg, r);
  return out;
}

function one(n, inSvg, r) {
  if (n.nodeType === 3) return esc(n.data); // text
  if (n.nodeType !== 1) return ''; // comments and the like are left out
  const local = n.localName;

  if (n.namespaceURI === SVG_NS) {
    if (local === 'svg' && !inSvg) return `<svg${attrs(n, 'svg', false, r)}>${kids(n, true, r)}</svg>`;
    const name = inSvg ? svgName(local) : null;
    if (local === 'svg') return kids(n, true, r); // a drawing inside a drawing: keep its parts
    if (!name || !SVG_ELEMENTS[name]) {
      r.note(`<${local}>`);
      return ''; // unknown drawing parts (filters, images, foreignObject, animation...) go with their content
    }
    return `<${name}${attrs(n, name, true, r)}>${kids(n, true, r)}</${name}>`;
  }
  if (n.namespaceURI !== HTML_NS || inSvg) {
    r.note(`<${local}>`);
    return '';
  }

  if (local === 'style') return `<style>${cleanCss(n.textContent, r)}</style>`;
  if (local === 'meta') {
    if (n.getAttribute('name') === 'viewport' && attrAllowed('meta', 'content', n.getAttribute('content') ?? '')) {
      return `<meta name="viewport" content="${esc(n.getAttribute('content') ?? '')}">`;
    }
    if (!n.hasAttribute('charset')) r.note('<meta>');
    return '';
  }
  if (DROP_WITH_CONTENT.has(local)) {
    r.note(`<${local}>`);
    return '';
  }
  if (!HTML_ELEMENTS[local] || local === 'svg') {
    r.note(`<${local}>`);
    return kids(n, false, r); // unknown or not allowed (form, noscript, picture, custom tags...): keep the content
  }
  const open = `<${local}${attrs(n, local, false, r)}>`;
  if (HTML_VOID.has(local)) return open;
  let inner = TEXT_ONLY.has(local) ? esc(n.textContent) : kids(n, false, r);
  if ((local === 'pre' || local === 'textarea') && inner.startsWith('\n')) inner = `\n${inner}`; // keep a leading newline
  return `${open}${inner}</${local}>`;
}

function headPart(n, r) {
  if (n.nodeType !== 1) return '';
  const local = n.localName;
  if (local === 'title') return `<title>${esc(n.textContent)}</title>`;
  if (local === 'style' || local === 'meta') return one(n, false, r);
  if (local === 'noscript') {
    let out = '';
    for (const ch of n.childNodes) out += headPart(ch, r);
    return out;
  }
  r.note(`<${local}>`);
  return '';
}

function structAttrs(el, tag, r) {
  return el ? attrs(el, tag, false, r) : '';
}

/**
 * @param {string} source the code the model wrote
 * @returns {{html: string, removed: {what: string, count: number}[]}}
 */
export function sanitizePreview(source) {
  const r = makeReport();
  const doc = new DOMParser().parseFromString(String(source), 'text/html'); // detached: no window, nothing runs or loads
  let head = '<meta charset="utf-8">';
  for (const n of doc.head?.childNodes ?? []) head += headPart(n, r);
  const body = doc.body ? kids(doc.body, false, r) : '';
  const bodyAttrs = doc.body?.localName === 'body' ? structAttrs(doc.body, 'body', r) : '';
  const html = `<!doctype html><html${structAttrs(doc.documentElement, 'html', r)}><head>${head}</head><body${bodyAttrs}>${body}</body></html>`;
  return { html, removed: r.list() };
}

/** Plain words for the panel: "script ×2, href= ×3". */
export function removedSummary(removed) {
  return removed.map(({ what, count }) => `${what.replace(/^<(.*)>$/, '$1')}${count > 1 ? ` ×${count}` : ''}`).join(', ');
}
