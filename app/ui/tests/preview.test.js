// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// The HTML preview's page side (2d-5). Ported from LOCAL's tests/preview.test.js: the allowlist
// cases, "Preview is offered only for finished HTML blocks" and the static checks on the page's
// own code. The sanitiser itself needs a browser (DOMParser, CSSStyleSheet), so LOCAL's attack
// corpus runs in the real WebView2 during the chat self-test (js/selftest-preview.js); the
// core's check (LOCAL's checkPreviewHtml cases) is tested in Rust (preview/check_tests.rs).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync, statSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { attrAllowed, cssTextLooksSafe } from '../js/chat/preview-allowlist.js';
import { removedSummary } from '../js/chat/preview-sanitize.js';
import { isPreviewable } from '../js/chat/render.js';
import { removedNote } from '../js/chat/preview.js';
import { allowlistData } from './fixtures/allowlist-dump.js';

const ui = fileURLToPath(new URL('..', import.meta.url));
const read = (p) => readFileSync(join(ui, p), 'utf8');

function walk(dir, out = []) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) walk(p, out);
    else if (p.endsWith('.js')) out.push(p);
  }
  return out;
}

// ---- the lists the page and the core share -------------------------------------------------

test('the allowlist matches the shared fixture the Rust check also compares against', () => {
  const fixture = JSON.parse(read('tests/fixtures/preview-allowlist.json'));
  assert.deepEqual(allowlistData(), fixture,
    'preview-allowlist.js changed: regenerate the fixture and update preview/check.rs to match');
});

// ---- LOCAL: allowlist ---------------------------------------------------------------------

test('allowlist: only data: pictures and #id drawing references; CSS addresses only data:', () => {
  assert.equal(attrAllowed('img', 'src', 'data:image/png;base64,AA'), true);
  for (const v of ['http://x/a.png', '//x/a.png', 'data:text/html,<p>', 'javascript:x', ' x.png']) assert.equal(attrAllowed('img', 'src', v), false, v);
  for (const [tag, name] of [['a', 'href'], ['a', 'ping'], ['img', 'srcset'], ['button', 'formaction'], ['p', 'onclick'], ['div', 'background'], ['q', 'cite'], ['img', 'usemap']]) {
    assert.equal(attrAllowed(tag, name, 'x'), false, `${tag} ${name}`);
  }
  assert.equal(attrAllowed('p', 'data-x', 'http://x'), true); // inert text
  assert.equal(attrAllowed('p', 'title', 'url(http://x)'), false);
  assert.equal(attrAllowed('use', 'href', '#icon', true), true);
  assert.equal(attrAllowed('use', 'href', 'sprite.svg#icon', true), false);
  assert.equal(attrAllowed('rect', 'fill', 'url(#g)', true), true);
  assert.equal(attrAllowed('rect', 'fill', 'url(http://x/#g)', true), false);
  assert.equal(attrAllowed('input', 'type', 'image'), false);
  assert.equal(attrAllowed('input', 'type', 'email'), true);
  assert.equal(attrAllowed('meta', 'name', 'referrer'), false);
  assert.equal(cssTextLooksSafe('a{color:red;background:url("data:image/png;base64,AA")}'), true);
  assert.equal(cssTextLooksSafe('a{content:"\\201C"}'), true); // escapes inside strings are fine
  for (const css of ['a{background:url(x.png)}', 'a{background:url( "http://x")}', 'a{background:\\75 rl(x)}', '@import url("data:text/css,a{}");',
    'a{background:-webkit-image-set("x" 1x)}', 'a{mask:image("x")}', 'a{background:cross-fade(url("data:x"),"y")}', 'a{background:element(#x)}', '@namespace x url(y);', 'a{x:"</style>"}', 'a{content:"x}']) {
    assert.equal(cssTextLooksSafe(css), false, css);
  }
});

test('review fixes: comments, drawing attributes, picture trimming and odd tag names can\'t slip past', () => {
  // A quote inside a comment must not make the checker misread where strings are.
  for (const css of [
    'a{--a:/* " */ image-set("http://x/a.png" 1x) /* " */}',
    "a{--a:/* ' */ \\75rl(http://x) /* ' */}",
    'a{background:/* " */ url(http://x) /* " */}',
    'a{color:red /* never closed',
  ]) {
    assert.equal(cssTextLooksSafe(css), false, css);
  }
  assert.equal(cssTextLooksSafe('a{color:red /* a note with a " quote */}'), true);
  assert.equal(cssTextLooksSafe('a{content:"/* not a comment */"}'), true);
  // Drawing attributes are read as CSS, so escapes and comments are refused there.
  for (const v of ['\\75rl(http://x/#a)', 'u/**/rl(http://x)', 'image-set("http://x" 1x)']) {
    assert.equal(attrAllowed('rect', 'fill', v, true), false, v);
    assert.equal(attrAllowed('svg', 'fill', v), false, `svg ${v}`);
  }
  assert.equal(attrAllowed('rect', 'fill', '#c0ffee', true), true);
  // Only spaces and control characters are trimmed from a picture address, as the browser does.
  assert.equal(attrAllowed('img', 'src', ' data:image/png;base64,AA '), true);
  for (const lead of ['\u00a0', '\ufeff', '\u2028']) assert.equal(attrAllowed('img', 'src', `${lead}data:image/png;base64,AA`), false, escape(lead));
  // Names that exist on every JavaScript object are not allowed tags.
  for (const tag of ['constructor', 'toString', '__proto__', 'hasOwnProperty']) {
    assert.equal(attrAllowed(tag, 'id', 'x'), false, tag);
    assert.equal(attrAllowed(tag, 'id', 'x', true), false, `svg ${tag}`);
  }
});

// ---- LOCAL: when Preview is offered ---------------------------------------------------------

test('Preview is offered only for finished HTML blocks', () => {
  assert.equal(isPreviewable({ lang: 'html', text: '<p>x</p>' }), true);
  assert.equal(isPreviewable({ lang: 'HTML', text: '<p>x</p>' }), true);
  assert.equal(isPreviewable({ lang: 'xhtml', text: '<p>x</p>' }), true);
  assert.equal(isPreviewable({ lang: '', text: '<!DOCTYPE html><p>x</p>' }), true);
  assert.equal(isPreviewable({ lang: '', text: '  <html lang="en"></html>' }), true);
  assert.equal(isPreviewable({ lang: 'html', text: '<p>x</p>', open: true }), false); // still streaming
  assert.equal(isPreviewable({ lang: 'js', text: '<html>' }), false);
  assert.equal(isPreviewable({ lang: 'css', text: 'h1{}' }), false);
  assert.equal(isPreviewable({ lang: '', text: 'plain text' }), false);
  assert.equal(isPreviewable({ lang: '', text: '<htmlx>' }), false);
  assert.equal(isPreviewable({ lang: 'html', text: '  ' }), false);
});

test('the "left out for safety" note counts every removed part and names them', () => {
  assert.equal(removedNote([]), null);
  const note = removedNote([{ what: 'scripts', count: 2 }, { what: 'web addresses', count: 1 }]);
  assert.equal(note.summary, '3 parts left out for safety');
  assert.ok(note.detail.startsWith(removedSummary([{ what: 'scripts', count: 2 }, { what: 'web addresses', count: 1 }])));
  assert.match(note.detail, /Copy code still copies the original\.$/);
  assert.equal(removedNote([{ what: 'scripts', count: 1 }]).summary, '1 part left out for safety');
});

// ---- LOCAL: static checks on the page's own code ------------------------------------------

test('the frame gets a fully empty sandbox before its address, and only the core\'s preview origin', () => {
  const src = read('js/chat/preview.js');
  assert.match(src, /setAttribute\('sandbox', ''\)/);
  assert.ok(src.indexOf("setAttribute('sandbox', '')") < src.indexOf('frame.src ='), 'sandbox is set before the address');
  assert.match(src, /setAttribute\('allow', ''\)/);
  assert.match(src, /setAttribute\('referrerpolicy', 'no-referrer'\)/);
  assert.doesNotMatch(src, /srcdoc/, 'previews are never written into the app page');
});

test('no app code relaxes a sandbox, listens for frame messages or posts any (the self-test probe aside)', () => {
  const selftestOnly = new Set(['selftest-preview.js', 'selftest-worker.js']);
  // S11: Prism's dedicated worker and the one place that talks to it (checked below).
  const prismWorker = new Set(['prismworker.js', 'richtext.js']);
  for (const p of walk(join(ui, 'js'))) {
    const src = readFileSync(p, 'utf8');
    const name = p.split(/[\\/]/).pop();
    if (selftestOnly.has(name)) continue;
    if (prismWorker.has(name)) {
      assert.doesNotMatch(src, /allow-|addEventListener\(\s*['"]message['"]|iframe|window\.(parent|top|opener)/, p);
      continue;
    }
    assert.doesNotMatch(src, /allow-(scripts|same-origin|forms|popups|top-navigation|modals|downloads)/, p);
    assert.doesNotMatch(src, /addEventListener\(\s*['"]message['"]|onmessage\s*=(?!\s*onEvent;)/, p); // a Tauri Channel's handler is not a frame message
    assert.doesNotMatch(src, /postMessage\(/, p);
  }
  // The self-test's listener only takes the probe's own report, and only from its own frame.
  const st = read('js/selftest-preview.js');
  assert.match(st, /e\.source !== probeFrame\.contentWindow/);
  assert.match(st, /removeEventListener\('message'/);
  // The worker probe (review 03 F5) is a dedicated worker: it may only hear its own parent and
  // answer it once. No frames, no sandbox text, no other listener or sender.
  const wk = read('js/selftest-worker.js');
  assert.doesNotMatch(wk, /allow-|addEventListener|iframe|parent\.|top\.|opener/);
  assert.equal(wk.match(/onmessage\s*=/g)?.length, 1);
  assert.match(wk, /^self\.onmessage = /m);
  assert.equal(wk.match(/postMessage\(/g)?.length, 1);
  assert.match(wk, /^ {2}self\.postMessage\(r\);$/m);
  // S11: the page only posts to its own Prism worker (`w`, made by `new Worker(PRISM_WORKER)`)
  // and hears only it; the worker says it is ready once and answers each block once.
  const rt = read('js/chat/richtext.js');
  assert.deepEqual(rt.match(/\w+(?:\?)?\.postMessage\(/g), ['w.postMessage(']);
  assert.deepEqual(rt.match(/\w+\.onmessage\s*=/g), Array(4).fill('w.onmessage ='));
  assert.deepEqual(rt.match(/new Worker\([^)]*\)/g), ['new Worker(PRISM_WORKER)']);
  const pw = read('js/chat/prismworker.js');
  assert.equal(pw.match(/onmessage\s*=/g)?.length, 1);
  assert.match(pw, /^self\.onmessage = /m);
  assert.equal(pw.match(/postMessage\(/g)?.length, 2);
  assert.match(pw, /^self\.postMessage\(\{ ready: true \}\);$/m);
  assert.match(pw, /^ {2}self\.postMessage\(\{ tokens \}\);$/m);
});

test('the sanitiser never puts the model\'s code into the live app page', () => {
  const src = read('js/chat/preview-sanitize.js');
  assert.match(src, /new DOMParser\(\)\.parseFromString\(/); // the browser's own parser, detached document
  assert.doesNotMatch(src, /appendChild|insertBefore|replaceWith|\.append\(|\.prepend\(|importNode|adoptNode|adoptedStyleSheets|innerHTML|outerHTML|document\.(body|head|write)/);
  assert.doesNotMatch(src, /fetch\(|XMLHttpRequest|WebSocket|sendBeacon/);
  const pv = read('js/chat/preview.js');
  assert.match(pv, /create\(safe\.html\)/); // only the safe copy is ever sent
  assert.doesNotMatch(pv, /create\(html\)/);
  assert.match(pv, /writeText\(html\)/); // Copy code copies the original
});

test('no app code writes HTML strings into the page', () => {
  for (const p of walk(join(ui, 'js'))) {
    if (p.includes(`${join('js', 'vendor')}`)) continue;
    const src = readFileSync(p, 'utf8');
    assert.doesNotMatch(src, /\.innerHTML\s*=|\.outerHTML\s*=|insertAdjacentHTML|document\.write\(/, p);
  }
});

test('the app\'s policy may frame only the preview origin, and nothing else changed', () => {
  const conf = JSON.parse(readFileSync(join(ui, '..', 'src-tauri', 'tauri.conf.json'), 'utf8'));
  const csp = conf.app.security.csp;
  assert.equal(csp, "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; font-src 'self'; "
    + "connect-src ipc: http://ipc.localhost; worker-src 'self'; frame-src http://preview.localhost; base-uri 'none'; "
    + "form-action 'none'; frame-ancestors 'none'; object-src 'none'");
});
