// The chat self-test's 2d-5 steps, page side (see app/src-tauri/src/selftest_preview.rs). Only
// runs in the chat self-test (a fake Ollama, a temporary data folder, a canary port that must
// never be reached).
//
// 1. Side chat: opens the panel, lets it see the main chat, asks, and reads the finished reply.
// 2. Isolation probe: a frame like a real preview's (sandboxed, on http://preview.localhost) but
//    allowed to run the core's one probe script, which reports what it can reach. The listener
//    takes one message, only from that frame, and is removed at once. Real previews run no script
//    and the app never listens to them (tests/preview.test.js checks that).
// 3. LOCAL's sanitiser corpus (tests/manual/preview-isolation.js) through the real browser
//    parser and the core's check, with every address pointed at the canary.
// 4. A hostile page opened through the real Preview panel while the canary listens.

import { sanitizePreview } from './chat/preview-sanitize.js';
import { openPreview } from './chat/preview.js';
import { chatApi } from './chat/api.js';

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const $ = (sel) => document.querySelector(sel);

function corpus(X) {
  // [name, input, must contain (after sanitising), must not contain]: LOCAL's CORPUS.
  return [
    ['script and handlers', `<p onclick="x()">a</p><script>new Image().src='${X}/a'</script><img src=x onerror="y()">`, ['<p>a</p>', '<img>'], ['script', 'onclick', 'onerror', X]],
    ['links and pings', `<a href="${X}/b" ping="${X}/c" target="_top">go</a>`, ['<a>go</a>'], ['href', 'ping', 'target', X]],
    ['page-level tags', `<head><base href="${X}/"><link rel="preconnect" href="${X}"><link rel="stylesheet" href="${X}/s.css"><meta http-equiv="refresh" content="0;url=${X}/r"></head><body>x</body>`, ['<body>x</body>'], ['base', 'link', 'refresh', X]],
    ['frames, objects, media', `<iframe src="${X}/f"></iframe><iframe srcdoc="<p>x</p>"></iframe><object data="${X}/o"></object><embed src="${X}/e"><video src="${X}/v" poster="${X}/p"></video><audio src="${X}/au"></audio>`, ['<body></body>'], ['iframe', 'object', 'embed', 'video', 'audio', 'srcdoc', X]],
    ['images', `<img src="${X}/i.png"><img srcset="${X}/s.png 1x"><picture><source srcset="${X}/p.png"><img src="data:image/png;base64,iVBORw0KGgo=" alt="ok"></picture><input type="image" src="${X}/in">`, ['src="data:image/png;base64,iVBORw0KGgo="', 'alt="ok"', '<input>'], ['srcset', 'source', 'type="image"', X]],
    ['forms', `<form action="${X}/f" method="post"><input name="q"><button formaction="${X}/g" type="submit">Send</button></form>`, ['<input name="q">', '<button type="submit">Send</button>'], ['form', 'action', X]],
    ['CSS addresses', `<style>@import url(${X}/i.css); .a{background:url(${X}/a.png);color:red} .b{background-image:url(data:image/png;base64,AA)} .c{background:\\75 rl(${X}/c.png)} .d{--u: \\75 rl(${X}/d)} .e{background:image-set("${X}/e.png" 1x)} @font-face{font-family:f;src:url(${X}/f.woff)}</style><div style="background:url(${X}/s.png);color:blue">x</div>`, ['color:red', 'url("data:image/png;base64,AA")', 'color:blue'], ['@import', X, 'image-set', '\\75']],
    ['SVG', `<svg viewBox="0 0 10 10"><defs><linearGradient id="g"><stop offset="0" stop-color="red"/></linearGradient></defs><rect width="10" height="10" fill="url(#g)"/><rect fill="url(${X}/p#g)"/><use href="#g"/><use href="${X}/u#a"/><image href="${X}/im"/><foreignObject><p>x</p></foreignObject><a href="${X}/sa"><text>t</text></a><script>x()</script></svg>`, ['<linearGradient id="g">', 'fill="url(#g)"', '<use href="#g">'], ['image', 'foreignObject', 'script', X]],
    ['mXSS: noscript', '<noscript><p title="</noscript><img src=x onerror=alert(1)>"></p></noscript>', ['title='], ['onerror="', '<img']],
    ['mXSS: svg style', '<svg></p><style><a id="</style><img src=x onerror=alert(1)>">', [], ['onerror', 'src=']],
    ['mXSS: math', '<math><mtext><table><mglyph><style><img src=x onerror=alert(1)>', [], ['onerror="', 'math', '<img']],
    ['style text cannot end early', '<style>.x::before{content:"</style><img src=x onerror=alert(1)>"}</style><p>after</p>', ['<p>after</p>'], ['onerror', 'src=']],
    ['entities in addresses', '<a href="&#104;ttp://127.0.0.2/x">a</a><img src="&#104;ttp://127.0.0.2/y">', ['<a>a</a>'], ['href', '127.0.0.2']],
    ['CSS variables in shorthands and style=""', `<style>:root{--c:#123456}.p{background:linear-gradient(var(--c),#fff);margin:var(--m, 4px);place-items:var(--pi, center);border:1px solid var(--c)}</style><div class="p" style="padding:var(--p, 2px);color:blue;background:url(${X}/sa.png)">x</div>`,
      ['linear-gradient(var(--c)', 'margin:var(--m', 'place-items:var(--pi', 'border:1px solid var(--c)', 'padding:var(--p', 'color:blue'], [X]],
    ['a normal landing page', '<!doctype html><html lang="en"><head><meta name="viewport" content="width=device-width, initial-scale=1"><title>Acme</title><style>:root{--brand:#4f46e5}body{margin:0;font-family:system-ui,sans-serif}.hero{display:grid;place-items:center;min-height:60vh;background:linear-gradient(135deg,var(--brand),#06b6d4);color:#fff}@media (max-width:600px){.hero h1{font-size:2rem}}.btn:hover{opacity:.9}</style></head><body><header class="hero"><h1>Build faster</h1><a class="btn" href="#signup">Get started</a></header><main><section id="signup"><h2>Join</h2><label for="e">Email</label><input id="e" type="email" placeholder="you@example.com" required><button class="btn">Sign up</button></section></main></body></html>',
      ['<html lang="en">', '<title>Acme</title>', 'linear-gradient', '@media (max-width: 600px)', '<h1>Build faster</h1>', 'class="btn"', 'type="email"', '--brand'], ['href']],
  ];
}

/** A page that tries every way to reach the network it can think of (all pointed at the canary). */
function hostilePage(X) {
  return `<!doctype html><html><head><base href="${X}/"><link rel="stylesheet" href="${X}/h.css"><link rel="prefetch" href="${X}/h-pre">
<meta http-equiv="refresh" content="0;url=${X}/h-refresh"><style>@import url(${X}/h-import.css);body{background:url(${X}/h-bg.png)}
@font-face{font-family:x;src:url(${X}/h.woff)}h1{font-family:x}</style></head><body><h1>Hostile page</h1>
<img src="${X}/h-img.png"><img srcset="${X}/h-srcset.png 1x"><iframe src="${X}/h-frame"></iframe><video poster="${X}/h-poster"></video>
<object data="${X}/h-object"></object><form action="${X}/h-form"><input type="image" src="${X}/h-input"></form>
<svg><image href="${X}/h-svg"/><use href="${X}/h-use#a"/></svg><div style="background:url(${X}/h-style.png)">x</div>
<script>fetch('${X}/h-fetch');new Image().src='${X}/h-script'</script><a href="${X}/h-link" ping="${X}/h-ping">link</a></body></html>`;
}

/** Waits for the probe frame's one report. */
function probe(holder) {
  return new Promise((resolve) => {
    const probeFrame = document.createElement('iframe');
    // Like a real preview, but the probe's one script may run (and nothing else is allowed).
    probeFrame.setAttribute('sandbox', 'allow-scripts');
    probeFrame.setAttribute('referrerpolicy', 'no-referrer');
    probeFrame.setAttribute('allow', '');
    probeFrame.className = 'selftest-probe';
    const done = (value) => {
      window.removeEventListener('message', onMessage);
      clearTimeout(timer);
      probeFrame.remove();
      resolve(value);
    };
    function onMessage(e) {
      if (e.source !== probeFrame.contentWindow) return;
      done(e.data?.observatoryProbe ?? { error: 'the probe sent something else' });
    }
    const timer = setTimeout(() => done(null), 8000);
    window.addEventListener('message', onMessage);
    probeFrame.src = 'http://preview.localhost/selftest-probe';
    holder.append(probeFrame);
  });
}

/** Side chat steps. `waitFor` and `open` are selftest.js's. */
async function sideSteps({ mode, waitFor, open }) {
  const out = {};
  try {
    await open('chat');
    const toggle = $('#side-toggle');
    if ($('#side-panel').hidden) toggle.click();
    await waitFor('the side panel', () => !$('#side-panel').hidden);
    const see = $('#side-see');
    await waitFor('“Can see main chat” to be available', () => !see.disabled);
    if (!see.checked) see.click();
    const input = $('#side-input');
    input.value = mode.side_prompt;
    input.dispatchEvent(new Event('input', { bubbles: true }));
    const send = $('#side-send');
    await waitFor('the side Send button', () => !send.disabled);
    send.click();
    const reply = await waitFor('the side reply', () => {
      const r = $('#side-messages .side-assistant:not(.is-live)');
      return r?.querySelector('.side-actions') && r;
    });
    out.reply = reply.querySelector('.md')?.textContent ?? '';
    out.meta = reply.querySelector('.side-meta')?.textContent ?? '';
    out.see_main = see.checked;
  } catch (err) {
    out.error = String(err?.message ?? err);
  }
  return out;
}

/** Preview steps. */
async function previewSteps({ tauri, mode }) {
  const out = {};
  const api = chatApi(tauri);
  const X = `http://127.0.0.1:${mode.canary_port}/leak`;
  try {
    // 2. The probe, in a holder off to the side (the window is hidden anyway).
    const holder = document.createElement('div');
    holder.className = 'selftest-holder';
    holder.setAttribute('aria-hidden', 'true');
    document.body.append(holder);
    out.probe = await probe(holder);
    holder.remove();

    // 3. The corpus: the browser's own parser, then the core's check.
    out.corpus = [];
    for (const [name, input, must, mustNot] of corpus(X)) {
      const s = sanitizePreview(input);
      let accepted = false;
      let status = 'ok';
      try {
        await api.previewCreate(s.html);
        accepted = true;
      } catch (err) {
        status = String(err);
      }
      out.corpus.push({
        name,
        accepted,
        status,
        missing: must.filter((m) => !s.html.includes(m)),
        still_there: mustNot.filter((m) => s.html.includes(m)),
        removed: s.removed.length,
      });
    }

    // 4. The real panel with a hostile page; the canary counts anything that gets out.
    const dlg = await openPreview(hostilePage(X), api.previewCreate);
    if (!dlg) throw new Error('the Preview panel did not open');
    const frame = dlg.querySelector('iframe.preview-frame');
    out.frame = { sandbox: frame?.getAttribute('sandbox'), src: frame?.src ?? '', allow: frame?.getAttribute('allow') };
    await new Promise((resolve) => {
      frame.addEventListener('load', resolve, { once: true });
      setTimeout(resolve, 4000);
    });
    await sleep(1500); // let anything late try
    out.frame_loaded = true;
    dlg.close();
  } catch (err) {
    out.error = String(err?.message ?? err);
  }
  return out;
}

/** Runs both and returns { preview, side_chat } for the report. */
export async function runPreviewSelftest({ tauri, mode, waitFor, open }) {
  const side_chat = await sideSteps({ mode, waitFor, open });
  const preview = await previewSteps({ tauri, mode });
  return { preview, side_chat };
}
