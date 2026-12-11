// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// S12a: the shell redesign: the sidebar's states, the status chip's words, the window buttons,
// automatic text size and chat width, the "Experimental" badge, and the design tokens each
// area declares for S12b.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { sidebarState, toggleLabel, FOLD_KEY } from '../js/sidebar.js';
import { statusChipView, loadedHint, statusPanelLines, unloadedText } from '../js/statuschipfmt.js';
import { drawsOwnButtons, maxButtonLabel, MAX_HOVER_EVENT } from '../js/titlebar.js';
import { autoTextScale, AUTO_FROM, AUTO_TO, AUTO_MAX, CHAT_WIDTHS, INTERFACE_DEFAULTS, interfaceOf } from '../js/settings/interfacefmt.js';
import { badgeShown, pageById } from '../js/areas.js';
import { AREA_TOKENS, AREAS } from '../js/appearance.js';

const read = (path) => readFileSync(fileURLToPath(new URL(`../${path}`, import.meta.url)), 'utf8');

test('the sidebar is open, folded to icons, or an overlay on narrow windows', () => {
  assert.deepEqual(sidebarState({ folded: false, narrow: false, overlay: false }), { mode: 'open', expanded: true });
  assert.deepEqual(sidebarState({ folded: true, narrow: false, overlay: false }), { mode: 'folded', expanded: false });
  // Narrow windows ignore the remembered choice: icons, and the full list over the page on demand.
  assert.deepEqual(sidebarState({ folded: false, narrow: true, overlay: false }), { mode: 'folded', expanded: false });
  assert.deepEqual(sidebarState({ folded: true, narrow: true, overlay: true }), { mode: 'overlay', expanded: true });
  assert.equal(toggleLabel(true), 'Fold the sidebar');
  assert.equal(toggleLabel(false), 'Show the sidebar');
  assert.equal(FOLD_KEY, 'observatory.sidebar.folded');
});

test('the status chip has one word for each Local AI state', () => {
  assert.equal(statusChipView(null), null);
  const label = (state, extra = {}) => statusChipView({ state, ...extra })?.label;
  assert.equal(label('on'), 'Running');
  assert.equal(label('starting'), 'Starting');
  assert.equal(label('stopping'), 'Stopping');
  assert.equal(label('off'), 'Off');
  assert.equal(label('not-installed'), 'Not installed');
  const failed = statusChipView({ state: 'failed', reason: 'Port 11434 is in use.' });
  assert.equal(failed.label, 'Off');
  assert.equal(failed.hint, 'couldn’t start');
  assert.match(failed.title, /Port 11434 is in use/);
  assert.match(failed.name, /^Local AI: Off, couldn’t start\. Open the Local AI panel\.$/);
});

test('the chip hints at what is loaded only while Local AI runs', () => {
  const one = { known: true, models: [{ name: 'qwen3:8b' }] };
  const two = { known: true, models: [{ name: 'qwen3:8b' }, { name: 'llama3.2:3b' }] };
  assert.equal(loadedHint(null), '');
  assert.equal(loadedHint({ known: false, models: [] }), '');
  assert.equal(loadedHint({ known: true, models: [], error: 'down' }), '');
  assert.equal(loadedHint(one), 'qwen3:8b');
  assert.equal(loadedHint(two), '2 models loaded');
  const running = statusChipView({ state: 'on' }, one);
  assert.equal(running.hint, 'qwen3:8b');
  assert.equal(running.name, 'Local AI: Running, qwen3:8b loaded. Open the Local AI panel.');
  assert.equal(statusChipView({ state: 'on' }, two).name, 'Local AI: Running, 2 models loaded. Open the Local AI panel.');
  assert.equal(statusChipView({ state: 'off' }, one).hint, '', 'nothing is loaded while it is off');
});

test('the Local AI panel says what is loaded and how many models are installed', () => {
  const lines = statusPanelLines({ state: 'on' }, { known: true, models: [{ name: 'qwen3:8b' }] }, { state: 'ok', text: 'Ollama · 3 models' });
  assert.equal(lines.heading, 'Local AI: Running');
  assert.equal(lines.loadedText, 'Loaded now: qwen3:8b.');
  assert.equal(lines.modelsText, '3 models installed.');
  assert.equal(statusPanelLines({ state: 'on' }, { known: false }).loadedText, 'Checking what is loaded…');
  assert.match(statusPanelLines({ state: 'on' }, { known: true, models: [] }).loadedText, /^No model is loaded/);
  assert.equal(statusPanelLines({ state: 'on' }, null, { state: 'warn', text: 'No models' }).modelsText, 'No models are installed yet.');
  const off = statusPanelLines({ state: 'failed', reason: 'It stopped.' });
  assert.equal(off.detail, 'It stopped.');
  assert.equal(off.loadedText, '');
  assert.equal(statusPanelLines(null).heading, 'Local AI');
});

test('the app draws its own window buttons on Windows only', () => {
  assert.equal(drawsOwnButtons('windows'), true);
  assert.equal(drawsOwnButtons('linux', 'Windows NT'), false, 'the core\'s answer wins');
  assert.equal(drawsOwnButtons(null, 'Mozilla/5.0 (Windows NT 10.0; Win64; x64)'), true);
  assert.equal(drawsOwnButtons(null, 'Mozilla/5.0 (X11; Linux x86_64)'), false);
  assert.equal(maxButtonLabel(false), 'Maximise');
  assert.equal(maxButtonLabel(true), 'Restore');
  // The Rust side (window_frame.rs) sends the Snap Layouts hover under the same name.
  assert.equal(MAX_HOVER_EVENT, 'window-max-hover');
});

test('the window buttons are labelled buttons in the top bar', () => {
  const html = read('index.html');
  for (const [id, label] of [['win-min', 'Minimise'], ['win-max', 'Maximise'], ['win-close', 'Close']]) {
    const tag = new RegExp(`<button[^>]*id="${id}"[^>]*>`).exec(html)?.[0] ?? '';
    assert.match(tag, /type="button"/, id);
    assert.match(tag, new RegExp(`aria-label="${label}`), id);
  }
  assert.match(html, /<header class="titlebar"[^>]*data-tauri-drag-region/);
});

test('text grows a little on large windows, only from 1600 px', () => {
  assert.equal(autoTextScale(1280), 1);
  assert.equal(autoTextScale(AUTO_FROM), 1);
  assert.equal(autoTextScale(2560), 1.12);
  assert.equal(autoTextScale(AUTO_TO), AUTO_MAX);
  assert.equal(autoTextScale(7680), AUTO_MAX, 'never past the cap');
  assert.equal(autoTextScale('wide'), 1);
  assert.equal(autoTextScale(NaN), 1);
});

test('Chat width has three choices, Comfortable by default, with a fallback', () => {
  assert.deepEqual(CHAT_WIDTHS.map(([v]) => v), ['comfortable', 'wide', 'full']);
  assert.equal(INTERFACE_DEFAULTS.chatWidth, 'comfortable');
  assert.equal(interfaceOf({ interface: { chatWidth: 'full' } }).chatWidth, 'full');
  assert.equal(interfaceOf({ interface: { chatWidth: 'enormous' } }).chatWidth, 'comfortable');
  // Every choice has a rule in tokens.css (Comfortable is the base value).
  const tokens = read('css/tokens.css');
  for (const [v] of CHAT_WIDTHS.slice(1)) assert.match(tokens, new RegExp(`\\[data-chat-width="${v}"\\]\\s*\\{\\s*--chat-width:`));
});

test('the "Experimental" badge is gone from Chat but stays where the roadmap says experimental', () => {
  assert.equal(badgeShown(pageById('chat')), false);
  assert.equal(badgeShown(pageById('monitor')), false);
  const experimental = ['settings', 'roadmap'].map(pageById).filter((p) => p?.status === 'experimental');
  for (const p of experimental) assert.equal(badgeShown(p), true, p.id);
  assert.equal(badgeShown(null), false);
});

test('the shell stylesheet takes every colour and size from tokens', () => {
  const sheet = read('css/shell.css').replace(/\/\*[\s\S]*?\*\//g, '');
  assert.deepEqual(sheet.match(/#[0-9a-f]{3,8}\b|rgba?\(|hsla?\(/gi), null, 'colours come from tokens.css');
  const px = [...sheet.matchAll(/(\d*\.?\d+)px/g)].map((m) => m[0]).filter((v) => v !== '1px' && v !== '2px');
  assert.deepEqual(px, [], 'only hairlines (1px, 2px) are written in px; sizes come from tokens.css');
});

test('every area declares its design tokens, and every token exists', () => {
  const html = read('index.html');
  const used = new Set([...html.matchAll(/data-area="([\w-]+)"/g)].map((m) => m[1]));
  used.add('monitor-strip'); // built by monitorstrip.js
  assert.match(read('js/monitorstrip.js'), /dataset\.area = 'monitor-strip'/);
  for (const area of used) assert.ok(AREA_TOKENS[area], `${area} has no entry in appearance.js`);
  for (const area of ['topbar', 'sidebar', 'messages', 'composer', 'status-chip', 'monitor-strip', 'side-chat']) {
    assert.ok(AREAS.includes(area), area);
  }
  const tokens = read('css/tokens.css');
  const defined = new Set([...tokens.matchAll(/(--[\w-]+)\s*:/g)].map((m) => m[1]));
  const missing = AREAS.flatMap((a) => AREA_TOKENS[a].tokens.filter((t) => !defined.has(t)).map((t) => `${a}: ${t}`));
  assert.deepEqual(missing, []);
});

test('the panel lists each loaded model with when it unloads, and the chip tooltip too', () => {
  const now = Date.parse('2026-01-01T00:00:00Z');
  const loaded = { known: true, error: null, models: [
    { name: 'qwen3:8b', expiresAt: '2026-01-01T00:04:10Z' },
    { name: 'nomic-embed-text', expiresAt: null },
  ] };
  const lines = statusPanelLines({ state: 'on' }, loaded, null, now);
  assert.deepEqual(lines.rows.map((r) => [r.name, r.until]), [
    ['qwen3:8b', 'Unloads in 4 min 10 s'], ['nomic-embed-text', 'Unload time not known'],
  ]);
  assert.match(statusChipView({ state: 'on' }, loaded, now).title, /\nqwen3:8b: Unloads in 4 min 10 s$/);
  assert.deepEqual(statusPanelLines({ state: 'off' }, loaded, null, now).rows, [], 'nothing is loaded while it is off');
});

test('a failed check never says that no model is loaded', () => {
  const lines = statusPanelLines({ state: 'on' }, { known: true, models: [], error: 'timed out' });
  assert.deepEqual(lines.rows, []);
  assert.match(lines.loadedText, /^Couldn’t ask Ollama what is loaded/);
});

test('the Unload message is truthful while Ollama is still holding a model', () => {
  assert.equal(unloadedText(['a', 'b'], []), 'a, b unloaded.');
  assert.match(unloadedText(['a'], ['a']), /^Ollama is unloading a\. A model that is answering unloads after its current step; if the reply has more steps, the next one loads it again\.$/);
});

test('the Local AI panel unloads through the Models page command, one model or all', () => {
  const chip = readFileSync(fileURLToPath(new URL('../js/statuschip.js', import.meta.url)), 'utf8');
  const main = readFileSync(fileURLToPath(new URL('../js/main.js', import.meta.url)), 'utf8');
  assert.match(main, /unload: \(name\) => settings\.api\.unload\(name\)/);
  assert.match(chip, /Unload all/);
  assert.doesNotMatch(chip, /invoke\(/);
});
