// The chat self-test's 2d-5 steps, page side (see app/src-tauri/src/diag/selftest_preview.rs). Only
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
// 5. Workers (review 03 F5): js/selftest-worker.js, served with the same strict CSP as pdf.js's
//    worker, tries eval and the network; then pdf.js reads two generated PDFs (one needs CJK
//    CMaps its worker fetches) to show text extraction still works under that policy.

import { sanitizePreview } from './chat/preview-sanitize.js';
import { openPreview } from './chat/preview.js';
import { extractPdfText } from './chat/pdftext.js';
import { chatApi } from './chat/api.js';
import { isLinux } from './platform.js';
import { $ } from './dom.js';

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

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
    // S9: WebKitGTK (Linux) spells the app's preview scheme preview://localhost.
    probeFrame.src = `${isLinux() ? 'preview://localhost' : 'http://preview.localhost'}/selftest-probe`;
    holder.append(probeFrame);
  });
}

/** Side chat steps. `waitFor` and `open` are selftest.js's. */
async function sideSteps({ tauri, mode, waitFor, open }) {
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
    const send = $('#side-send');
    const destination = $('#side-destination');
    const sendSide = async (text) => {
      const finished = () => [...document.querySelectorAll('#side-messages .side-assistant:not(.is-live) .side-actions')];
      const before = finished().length;
      input.value = text;
      input.dispatchEvent(new Event('input', { bubbles: true }));
      await waitFor('the side Send button', () => !send.disabled);
      send.click();
      return waitFor('the next side reply', () => finished()[before]?.closest('.side-assistant'));
    };
    await waitFor('a local Side Chat destination', () => destination.textContent.includes('this PC'));
    const reply = await sendSide(mode.side_prompt);
    out.reply = reply.querySelector('.md')?.textContent ?? '';
    out.meta = reply.querySelector('.side-meta')?.textContent ?? '';
    out.see_main = see.checked;

    const originalChat = $('#chat-list .chat-item.active').dataset.id;
    const settings = () => tauri.core.invoke('settings_get');
    const before = await settings();
    const model = $('#chat-model');
    const openPicker = () => model.click();
    const makeDefault = async () => {
      openPicker();
      const button = await waitFor('Make default', () => $('.model-popover .model-make-default'));
      button.click();
      await waitFor('the default to save', () => !$('.model-popover'));
    };
    try {
      $('#chat-new').click();
      openPicker();
      const remote = await waitFor('the remote model', () => $('.model-popover [data-id^="@remote:"]'));
      const remoteModel = remote.dataset.id;
      remote.click();
      if (model.dataset.value !== remoteModel || (await settings()).model !== before.model
          || !destination.textContent.includes('this PC')) {
        throw new Error('A model pick for this chat changed the Side Chat destination.');
      }
      await makeDefault();
      // The label names the computer; its tooltip has the full address.
      const onRemote = () => destination.title === before.remoteOllama.address
        && !destination.textContent.includes('this PC');
      await waitFor('the remote Side Chat destination', onRemote);

      const openLocal = await waitFor('the saved local chat', () => $(`.chat-item[data-id="${originalChat}"] .chat-open`));
      openLocal.click();
      await waitFor('the local main chat to reopen', () => model.dataset.value === mode.model && !see.disabled);
      if (see.checked || !onRemote()
          || !reply.isConnected) {
        throw new Error('Reopening the local chat changed the Side Chat destination, consent or visible history.');
      }
      const remoteReply = await sendSide('First side question for the other computer');
      if (!remoteReply.querySelector('.md')?.textContent.includes('Reply from the other computer.')
          || remoteReply.querySelector('.side-meta')?.textContent.includes('saw main chat')) {
        throw new Error('The first remote reply went to the wrong computer or saw the main chat.');
      }
      see.click();
      // Review step 1: the main chat's messages were for this PC and it has no history choice
      // for the other computer, so they stay out and the panel offers the choice.
      const shared = await sendSide('Side question after sharing again');
      const choose = shared.querySelector('.side-history-note button');
      if (!shared.querySelector('.side-meta')?.textContent.includes('left out 2 earlier messages for another computer')
          || !choose) {
        throw new Error('Sharing sent the main chat to the other computer without its history choice.');
      }
      choose.click();
      const include = await waitFor('the history choice dialog', () => [...document.querySelectorAll('dialog[open] button')]
        .find((b) => b.textContent === 'Include history'));
      include.click();
      await waitFor('the choice to save', () => !document.querySelector('#side-messages .side-history-note'));
      const included = await sendSide('Side question after choosing to include');
      if (!included.querySelector('.side-meta')?.textContent.includes('saw main chat (2 messages)')) {
        throw new Error('The renewed sharing choice did not include the main chat.');
      }
      await makeDefault();
      await waitFor('the local Side Chat destination to return', () => destination.textContent.includes('this PC') && !see.disabled);
      if (see.checked) throw new Error('Sharing was still on after returning to the local destination.');
      out.changed_destination = true;
    } finally {
      // Other self-test steps use the original app default.
      const saved = await settings();
      if (saved.model !== before.model) {
        await tauri.core.invoke('settings_save', { changes: { model: before.model } });
      }
    }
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

// ---- 5. workers run under their own strict CSP (review 03 F5) -------------------------------

/**
 * A one-page PDF built here (no file on disk): `text` in Helvetica, and when `cjk` is set, a
 * second line in a CJK font whose encoding forces pdf.js's worker to fetch two CMaps.
 */
function samplePdf(text, cjk) {
  const content = `BT /F1 12 Tf 10 60 Td (${text}) Tj ET${cjk ? ` BT /F2 12 Tf 10 30 Td <${cjk}> Tj ET` : ''}`;
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 100] /Resources << /Font << /F1 4 0 R${cjk ? ' /F2 6 0 R' : ''} >> >> /Contents 5 0 R >>`,
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
    `<< /Length ${content.length} >>\nstream\n${content}\nendstream`,
  ];
  if (cjk) {
    objects.push(
      '<< /Type /Font /Subtype /Type0 /BaseFont /STSong-Light /Encoding /UniGB-UCS2-H /DescendantFonts [7 0 R] >>',
      '<< /Type /Font /Subtype /CIDFontType0 /BaseFont /STSong-Light /CIDSystemInfo << /Registry (Adobe) /Ordering (GB1) /Supplement 2 >> /FontDescriptor 8 0 R >>',
      '<< /Type /FontDescriptor /FontName /STSong-Light /Flags 6 /FontBBox [0 -200 1000 900] /ItalicAngle 0 /Ascent 880 /Descent -120 /CapHeight 880 /StemV 80 >>',
    );
  }
  let pdf = '%PDF-1.4\n';
  const offsets = objects.map((body, i) => {
    const at = pdf.length;
    pdf += `${i + 1} 0 obj\n${body}\nendobj\n`;
    return at;
  });
  const xref = pdf.length;
  pdf += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n`;
  for (const at of offsets) pdf += `${String(at).padStart(10, '0')} 00000 n \n`;
  pdf += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`;
  return new TextEncoder().encode(pdf);
}

/** The probe worker's report (js/selftest-worker.js), or { error }. */
function workerProbe(canary) {
  return new Promise((resolve) => {
    let worker;
    const timer = setTimeout(() => {
      worker?.terminate();
      resolve({ error: 'the probe worker never answered' });
    }, 8000);
    try {
      worker = new Worker('/js/selftest-worker.js', { type: 'module' });
    } catch (err) {
      clearTimeout(timer);
      resolve({ error: `the probe worker did not start: ${err?.message ?? err}` });
      return;
    }
    worker.addEventListener('message', (e) => {
      clearTimeout(timer);
      worker.terminate();
      resolve(e.data);
    });
    worker.addEventListener('error', (e) => {
      clearTimeout(timer);
      worker.terminate();
      resolve({ error: `the probe worker failed: ${e.message ?? 'no message'}` });
    });
    worker.postMessage({ canary });
  });
}

/** The probe worker, then real PDF text extraction through pdf.js's own (now strict) worker. */
async function workerSteps(mode) {
  const out = {};
  try {
    out.probe = await workerProbe(`http://127.0.0.1:${mode.canary_port}`);
    const latin = await extractPdfText(samplePdf('Observatory PDF probe', null), { timeoutMs: 20000 });
    out.pdf_text = latin.text;
    out.pdf_pages = latin.pages;
    // "中文" in UCS-2: pdf.js needs UniGB-UCS2-H and Adobe-GB1-UCS2, which its worker fetches.
    const cjk = await extractPdfText(samplePdf('CJK line follows', '4E2D6587'), { timeoutMs: 20000 });
    out.pdf_cjk_text = cjk.text;
  } catch (err) {
    out.error = String(err?.message ?? err);
  }
  return out;
}

/** Runs the steps and returns { preview, side_chat } for the report (`preview.worker` too). */
export async function runPreviewSelftest({ tauri, mode, waitFor, open }) {
  const side_chat = await sideSteps({ tauri, mode, waitFor, open });
  const preview = await previewSteps({ tauri, mode });
  preview.worker = await workerSteps(mode);
  return { preview, side_chat };
}
