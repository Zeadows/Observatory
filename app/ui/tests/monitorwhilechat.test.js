// S10: the Monitor while chatting (the strip, the pop-out Monitor) and the model facts on
// Settings › Generation. Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createSpeedTracker, LIVE_AFTER_MS } from '../js/genspeed.js';
import { gpuPart, vramPart, modelsPart, speedPart, agoText } from '../js/monitorstripfmt.js';
import { createLoadedSource } from '../js/pages/loadedsource.js';
import {
  contextThatFits, fitEstimate, estimateText, factRows, noEstimateReason, contextFitNote, estimateExplanation, CTX_STEP,
} from '../js/settings/genfactsfmt.js';
import { WORKING_ALLOWANCE, ROUGH_KV_PER_TOKEN } from '../js/chat/fit.js';
import { isMonitorWindow } from '../js/popout.js';

const ui = fileURLToPath(new URL('..', import.meta.url));
const read = (rel) => readFileSync(join(ui, rel), 'utf8');
const GIB = 1024 ** 3;
const MIB = 1024 ** 2;

// ---- generation speed -----------------------------------------------------------------------

test('the live speed is an estimate from streamed pieces, then Ollama’s figure replaces it', () => {
  let t = 0;
  const s = createSpeedTracker({ now: () => t, wall: () => 1000 + t });
  const seen = [];
  s.subscribe((c) => seen.push(c));
  assert.equal(s.current(), null, 'nothing before the first reply');
  const turn = {};
  s.note(turn, { type: 'text_delta', text: 'a' }, 'qwen3:8b');
  t = LIVE_AFTER_MS - 1;
  s.note(turn, { type: 'text_delta', text: 'b' }, 'qwen3:8b');
  assert.equal(s.current(), null, 'too early to say');
  // 41 pieces over 2 s after the first: 20 pieces a second.
  for (let i = 0; i < 38; i += 1) s.note(turn, { type: 'reasoning_delta', text: 'x' });
  t = 2000;
  s.note(turn, { type: 'text_delta', text: 'c' });
  assert.equal(s.current().live, true);
  assert.equal(s.current().exact, false);
  assert.equal(Math.round(s.current().tokensPerSec), 20);
  assert.equal(s.current().model, 'qwen3:8b');
  s.note(turn, { type: 'turn_finished', reason: 'completed', stats: { decode_tokens_per_sec: 42.5 } });
  assert.deepEqual(s.current(), { model: 'qwen3:8b', tokensPerSec: 42.5, live: false, exact: true, at: 3000 });
  assert.ok(seen.length >= 2);
  // Empty pieces and unknown events change nothing.
  s.note(turn, { type: 'text_delta', text: '' });
  s.note(turn, { type: 'usage' });
  assert.equal(s.current().tokensPerSec, 42.5);
});

test('a reply without Ollama’s figure keeps the estimate; an interrupted one stops being live', () => {
  let t = 0;
  const s = createSpeedTracker({ now: () => t, wall: () => t });
  const a = {};
  for (let i = 0; i < 11; i += 1) { s.note(a, { type: 'text_delta', text: 'x' }, 'm'); t += 200; }
  s.note(a, { type: 'turn_finished', reason: 'cancelled', stats: null });
  assert.equal(s.current().live, false);
  assert.equal(s.current().exact, false);
  assert.equal(Math.round(s.current().tokensPerSec), 5);
  const b = {};
  for (let i = 0; i < 11; i += 1) { s.note(b, { type: 'text_delta', text: 'x' }, 'm'); t += 100; }
  assert.equal(s.current().live, true);
  s.end(b);
  assert.equal(s.current().live, false);
  s.set({ model: 'n', tokensPerSec: 7, live: false, exact: true, at: 5 });
  assert.equal(s.current().model, 'n');
  s.set({ tokensPerSec: 'fast' });
  assert.equal(s.current(), null, 'an odd value from the main window is ignored');
});

// ---- the strip's words ------------------------------------------------------------------------

const running = (over = {}) => ({
  age_ms: 120,
  gpu: { state: 'running', name: 'NVIDIA GeForce Example 100', count: 1, utilization_percent: 63.6, memory_used_bytes: 7420 * MIB,
    memory_total_bytes: 10240 * MIB, ...over },
});

test('GPU and VRAM: short text, full title, honest when missing or stale', () => {
  assert.deepEqual(gpuPart(running()), { text: 'GPU 64 %', title: 'Example 100: 63.6 % busy', state: 'ok' });
  assert.equal(vramPart(running()).text, 'VRAM 7.2 / 10.0 GiB');
  assert.match(vramPart(running()).title, /7\.2 GiB used of 10\.0 GiB \(72 %\)/);
  assert.equal(gpuPart(null).state, 'wait');
  assert.equal(gpuPart({ gpu: { state: 'starting' } }).text, 'GPU …');
  const none = { gpu: { state: 'unavailable', reason: 'nvidia-smi was not found.' } };
  assert.deepEqual(gpuPart(none), { text: 'No GPU reading', title: 'nvidia-smi was not found.', state: 'off' });
  assert.equal(vramPart(none), null, 'no VRAM part without a GPU');
  const stale = { ...running(), age_ms: 9000 };
  assert.equal(gpuPart(stale).state, 'stale');
  assert.match(gpuPart(stale).title, /stale/);
  assert.equal(gpuPart(running({ utilization_percent: null })).text, 'GPU —', 'never a 0 for missing data');
  assert.equal(vramPart(running({ memory_total_bytes: null })).text, 'VRAM —');
});

test('loaded models: the first name and +N, every model in the title, plain when Ollama is off', () => {
  assert.equal(modelsPart(null).state, 'wait');
  assert.equal(modelsPart({ known: true, models: [] }).text, 'No model loaded');
  const two = modelsPart({ known: true, models: [
    { name: 'qwen3:8b', size: 6.1e9, sizeVram: 6.1e9 }, { name: 'llama3.2:3b', size: 2.9e9, sizeVram: 2.2e9 },
  ] });
  assert.equal(two.text, 'qwen3:8b +1');
  assert.match(two.title, /qwen3:8b: 5\.7 GiB on the graphics card/);
  assert.match(two.title, /llama3\.2:3b: 2\.0 GiB on the graphics card, 668 MiB in normal memory/);
  const down = modelsPart({ known: true, models: [], error: 'Ollama is not running (os error 10061)' });
  assert.equal(down.text, 'Ollama not answering');
  assert.equal(down.state, 'off');
  assert.doesNotMatch(down.title, /os error/, 'errors go through plainError');
});

test('speed: a dash before any reply, ≈ while writing, the last reply’s figure after', () => {
  assert.equal(speedPart(null).text, '— tok/s');
  const live = speedPart({ model: 'qwen3:8b', tokensPerSec: 38.2, live: true, exact: false, at: 0 });
  assert.equal(live.text, '≈ 38 tok/s');
  assert.match(live.title, /about 38 tok\/s/);
  const last = speedPart({ model: 'qwen3:8b', tokensPerSec: 8.26, live: false, exact: true, at: 0 }, 125e3);
  assert.equal(last.text, '8.3 tok/s last');
  assert.match(last.title, /Last reply \(qwen3:8b\): 8\.3 tok\/s, by Ollama’s count, 2 min ago\./);
  assert.match(speedPart({ tokensPerSec: 12, live: false, exact: false, at: 0 }, 1000).title, /estimated/);
  assert.equal(agoText(0, 5000), 'just now');
  assert.equal(agoText(0, 45e3), '45 s ago');
  assert.equal(agoText(0, 3 * 3600e3), '3 h ago');
});

// ---- one loaded-models source for the card and the strip ------------------------------------

function fakeEnv() {
  const listeners = [];
  const intervals = new Map();
  let id = 0;
  return {
    doc: { hidden: false, addEventListener: (_n, fn) => listeners.push(fn) },
    timers: {
      setInterval: (fn) => { id += 1; intervals.set(id, fn); return id; },
      clearInterval: (i) => intervals.delete(i),
    },
    tick: () => [...intervals.values()].forEach((fn) => fn()),
    intervals,
    fireVisibility: () => listeners.forEach((fn) => fn()),
  };
}

test('one /api/ps poll for everything shown, none while nothing is shown or the window is hidden', async () => {
  const env = fakeEnv();
  let calls = 0;
  const source = createLoadedSource(async () => { calls += 1; return [{ name: 'qwen3:8b' }]; }, { ...env, clock: () => 7 });
  const seen = [];
  source.subscribe((s) => seen.push(s));
  assert.equal(calls, 0, 'nothing asked until something is shown');
  source.want('strip', true);
  await Promise.resolve();
  assert.equal(calls, 1, 'asked at once');
  assert.deepEqual(seen.at(-1), { known: true, models: [{ name: 'qwen3:8b' }], error: null, at: 7 });
  source.want('monitor-card', true);
  await Promise.resolve();
  assert.equal(env.intervals.size, 1, 'still one timer for both');
  env.tick();
  await Promise.resolve();
  assert.equal(calls, 3);
  source.want('strip', false);
  assert.equal(env.intervals.size, 1, 'the card still shows it');
  source.want('monitor-card', false);
  assert.equal(env.intervals.size, 0, 'nothing shown: no timer');
  source.want('strip', true);
  env.doc.hidden = true;
  env.fireVisibility();
  assert.equal(env.intervals.size, 0, 'a hidden window asks nothing');
  // A late subscriber gets the last answer at once.
  let late = null;
  source.subscribe((s) => { late = s; });
  assert.equal(late.known, true);
});

test('an error from Ollama is kept as the state, with no models', async () => {
  const env = fakeEnv();
  const source = createLoadedSource(async () => { throw 'Ollama is not running'; }, env);
  source.want('strip', true);
  await new Promise((r) => setTimeout(r, 0));
  assert.deepEqual({ ...source.state, at: null }, { known: true, models: [], error: 'Ollama is not running', at: null });
});

// ---- model facts and the fit estimate on Generation -------------------------------------------

const QWEN = { name: 'qwen3:8b', parameterSize: '8.2B', quantization: 'Q4_K_M', maxContext: 40960, configuredContext: 8192, contextBudget: 12288,
  shape: { layers: 36, heads: 32, kvHeads: 8, embedding: 4096, keyLength: 128, valueLength: 128 } };
const CARD = { state: 'running', memory_total_bytes: 10 * GIB, memory_used_bytes: 2 * GIB };

test('the largest context that fits is worked out backwards from the picker’s fit check', () => {
  const perToken = 36 * 8 * 256 * 2; // 144 KiB
  const size = 5 * GIB;
  const bytes = 8 * GIB;
  const want = Math.floor((bytes - size - WORKING_ALLOWANCE) / (perToken * 1.25) / CTX_STEP) * CTX_STEP;
  assert.equal(contextThatFits({ size, shape: QWEN.shape, bytes }), want);
  assert.equal(want % CTX_STEP, 0);
  assert.equal(contextThatFits({ size, shape: QWEN.shape, bytes, maxContext: 8192 }), 8192, 'never past what the model was trained for');
  assert.equal(contextThatFits({ size: 9 * GIB, shape: QWEN.shape, bytes }), 0, 'the model alone doesn’t fit');
  assert.equal(contextThatFits({ size, shape: null, bytes }), Math.floor((bytes - size - WORKING_ALLOWANCE) / (ROUGH_KV_PER_TOKEN * 1.25) / CTX_STEP) * CTX_STEP,
    'no shape: the rough rule');
  assert.equal(contextThatFits({ size: null, shape: QWEN.shape, bytes }), null);
});

test('the estimate: what is free now and what the whole card holds; nothing without a reading', () => {
  const est = fitEstimate({ size: 5 * GIB, shape: QWEN.shape, gpu: CARD });
  assert.ok(est.comfortable > 0 && est.comfortable < est.ceiling);
  assert.equal(est.rough, false);
  assert.equal(est.perToken, 147456);
  // A model already loaded holds memory it would reuse: more fits.
  const held = fitEstimate({ size: 5 * GIB, shape: QWEN.shape, gpu: CARD, holding: 1 * GIB });
  assert.ok(held.comfortable > est.comfortable);
  assert.equal(fitEstimate({ size: 5 * GIB, shape: QWEN.shape, gpu: null }), null);
  assert.equal(fitEstimate({ size: 5 * GIB, shape: QWEN.shape, gpu: { state: 'unavailable' } }), null);
  assert.equal(fitEstimate({ size: null, shape: QWEN.shape, gpu: CARD }), null);
  assert.match(estimateText(est), /^About [\d,]+ tokens with what is free now \(about [\d,]+ if nothing else used the card\)$/);
  assert.equal(estimateText({ comfortable: 0, ceiling: 0 }), 'The model alone is larger than the graphics card’s memory');
  assert.match(estimateText({ comfortable: 0, ceiling: 4096 }), /^None with what is free now/);
  assert.equal(estimateText({ comfortable: 8192, ceiling: 8192 }), 'About 8,192 tokens with what is free now');
  assert.equal(estimateText(null, { reason: 'Not known: x' }), 'Not known: x');
});

test('the edge states say why there is no estimate', () => {
  assert.match(noEstimateReason({ gpu: null, size: 1 }), /could not be read/);
  assert.match(noEstimateReason({ gpu: { state: 'starting' }, size: 1 }), /Waiting/);
  assert.match(noEstimateReason({ gpu: { state: 'unavailable' }, size: 1 }), /no graphics card reading/);
  assert.match(noEstimateReason({ gpu: CARD, size: null }), /how big the model file is/);
});

test('the facts are the Model tab’s, plus the recorded ceiling and the estimate; unknown values are marked', () => {
  const est = fitEstimate({ size: 5.2e9, shape: QWEN.shape, gpu: CARD, maxContext: QWEN.maxContext });
  const rows = factRows('qwen3:8b', QWEN, 5.2e9, est);
  assert.deepEqual(rows.map(([k]) => k), ['Size on disk', 'Parameters', 'Quantization', 'Max context (model)', 'Context set for this name',
    'Safe ceiling on record', 'Fits on the graphics card (estimate)']);
  assert.equal(rows[0][1], '4.8 GiB');
  assert.equal(rows[3][1], '40,960 tokens');
  assert.equal(rows[5][1], '12,288 tokens (Fit to this PC on the Models page checks your card)');
  const bare = factRows('x', {}, null, null, { estReason: 'Not known: the graphics card’s memory could not be read' });
  assert.deepEqual(bare.map(([, t, muted]) => [t, muted]), [
    ['unknown', true], ['unknown', true], ['unknown', true], ['unknown', true], ['none (Ollama’s default applies)', false],
    ['Not known: the graphics card’s memory could not be read', true],
  ]);
});

test('the chosen context: quiet when it fits, a plain warning past the estimate', () => {
  const inputs = { size: 5 * GIB, shape: QWEN.shape, gpu: CARD };
  const fits = contextFitNote(4096, inputs);
  assert.equal(fits.level, 'fits');
  assert.equal(fits.warn, false);
  assert.match(fits.text, /^4,096 tokens fits on the graphics card \(estimate: about [\d.]+ GiB needed, 8\.0 GiB free\)\.$/);
  assert.match(contextFitNote(8192, { ...inputs, holding: GIB }).text, /9\.0 GiB free, counting what this model already holds\)\.$/);
  const est = fitEstimate(inputs);
  const tight = contextFitNote(est.comfortable + 2 * CTX_STEP, inputs);
  assert.equal(tight.level, 'tight');
  assert.equal(tight.warn, true);
  assert.match(tight.text, /more than Observatory estimates fits comfortably/);
  const no = contextFitNote(131072, inputs);
  assert.equal(no.level, 'no');
  assert.match(no.text, /won’t fit on the graphics card by Observatory’s estimate.*10\.0 GiB in all.*much slower/);
  assert.equal(contextFitNote(8192, { ...inputs, gpu: null }), null, 'no reading: no claim');
  assert.equal(contextFitNote(Number.NaN, inputs), null);
});

test('“How is this estimated?” names the parts in plain words and this model’s numbers', () => {
  const est = fitEstimate({ size: 5 * GIB, shape: QWEN.shape, gpu: CARD });
  const text = estimateExplanation(est, { size: 5 * GIB }).join('\n');
  assert.match(text, /model file, which is loaded whole \(5\.0 GiB here\)/);
  assert.match(text, /about 144 KiB per token, worked out from its layers and attention heads/);
  assert.match(text, /1\.3 GiB of working room and 25%/);
  assert.match(text, /It is an estimate/);
  assert.match(estimateExplanation({ ...est, rough: true, perToken: ROUGH_KV_PER_TOKEN }).join(' '), /rough 128 KiB per token/);
  assert.match(estimateExplanation(null).join(' '), /or a rough 128 KiB per token/);
  assert.doesNotMatch(text, /Windows/, 'the same words on Linux');
});

// ---- the pop-out window: the page and what it may call ---------------------------------------

test('the pop-out is recognised by ?view=monitor only', () => {
  assert.equal(isMonitorWindow('?view=monitor'), true);
  assert.equal(isMonitorWindow(''), false);
  assert.equal(isMonitorWindow('?view=monitorx'), false);
  assert.equal(isMonitorWindow('?other=1&view=monitor'), true);
});

test('the pop-out’s code calls only what its capability grants', () => {
  const caps = JSON.parse(read('../src-tauri/capabilities/monitor-window.json'));
  const granted = new Set(caps.permissions.filter((p) => p.startsWith('allow-')).map((p) => p.slice(6).replaceAll('-', '_')));
  // The modules the pop-out runs that call the core by name (pages/monitor.js's selftest_report is
  // only sent when autoReport is on, which the pop-out turns off).
  const invoked = new Set();
  for (const f of ['js/popout.js', 'js/monitorstrip.js', 'js/pages/loadedsource.js', 'js/pages/loadedcard.js', 'js/pages/monitor.js']) {
    for (const m of read(f).matchAll(/invoke\(\s*['"]([a-z_]+)['"]/g)) invoked.add(m[1]);
  }
  invoked.delete('selftest_report');
  for (const name of invoked) assert.ok(granted.has(name), `${name} is not granted to the pop-out`);
  assert.match(read('js/popout.js'), /startMonitor\(tauri, \{ onError: showError, autoReport: false \}\)/);
  assert.match(read('js/popout.js'), /readOnly: true/, 'no Unload in the pop-out');
  // monitorwindow.js: the pop-out uses only refresh (status) and setOnTop.
  assert.doesNotMatch(read('js/popout.js'), /mw\.(open|reset)\(/);
  assert.ok(!caps.permissions.some((p) => /emit|window:|webview:|app:/.test(p)), 'no emitting, no window commands');
});

test('the new code writes text only, and the strip is not a live region', () => {
  for (const f of ['js/monitorstrip.js', 'js/monitorstripfmt.js', 'js/popout.js', 'js/monitorwindow.js', 'js/genspeed.js',
    'js/settings/genfacts.js', 'js/settings/genfactsfmt.js', 'js/pages/loadedsource.js']) {
    const src = read(f);
    assert.doesNotMatch(src, /innerHTML|outerHTML|insertAdjacentHTML|document\.write/, f);
  }
  const strip = read('js/monitorstrip.js');
  assert.doesNotMatch(strip, /aria-live|role', 'status'|role', 'alert'/, 'never announced on each tick');
  assert.match(strip, /setAttribute\('aria-label', STRIP_LABEL\)/);
});

test('the strip and the pop-out are styled for both themes, contrast themes and reduced motion', () => {
  const css = read('css/features.css');
  assert.match(css, /\.monitor-strip \{[^}]*background: transparent/);
  assert.match(css, /@media \(forced-colors: active\) \{\s*\.monitor-strip/);
  assert.doesNotMatch(css.slice(css.indexOf('S10: the Monitor strip')), /animation|transition/, 'nothing moves');
  // S12a: the pop-out shows neither the sidebar nor the main window's top bar and buttons.
  assert.match(css, /html\[data-view="monitor"\] \.sidebar, html\[data-view="monitor"\] \.titlebar/);
  // 0.5.1: the pop-out's grid has one area, so the hidden sidebar's column can't push the
  // Monitor off to the right (in either sidebar position).
  assert.match(css, /:root\[data-view="monitor"\]\[data-sidebar-side\] \.shell[^{]*\{[^}]*grid-template-areas: "main"/);
});
