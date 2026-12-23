// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// Find in chat, the model fit check, Markdown export, the interface settings and the plainer
// "What was sent" lines.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { findMatches, stepIndex, counterText, escapeRegExp } from '../js/chat/findfmt.js';
import { kvBytesPerToken, contextFor, gpuMemory, cpuMemory, fitCheck, ROUGH_KV_PER_TOKEN, WORKING_ALLOWANCE } from '../js/chat/fit.js';
import { chatMarkdown, utcText, headingText } from '../js/chat/exportfmt.js';
import { interfaceOf, isSendKey, composerHint, shortcutList } from '../js/settings/interfacefmt.js';
import { optionsLines, cameBackRows, roundView } from '../js/chat/sentfmt.js';
import { splitPinned } from '../js/chat/chatfmt.js';
import { askToolLabel, askArgRows, secondsLeft, countdownText } from '../js/chat/askfmt.js';
import { untilUnloadText, vramText } from '../js/pages/loadedfmt.js';

const GIB = 1024 ** 3;

// ---- find in chat --------------------------------------------------------------------------

test('find matches ignore case, do not overlap and skip blank queries', () => {
  assert.deepEqual(findMatches('Cat cat CAT', 'cat'), [{ start: 0, end: 3 }, { start: 4, end: 7 }, { start: 8, end: 11 }]);
  assert.deepEqual(findMatches('aaaa', 'aa'), [{ start: 0, end: 2 }, { start: 2, end: 4 }]);
  assert.deepEqual(findMatches('anything', '   '), []);
  assert.deepEqual(findMatches('anything', ''), []);
  assert.deepEqual(findMatches(null, 'a'), []);
});

test('find treats the query as plain text, not a pattern', () => {
  assert.deepEqual(findMatches('a.b axb (x)', 'a.b'), [{ start: 0, end: 3 }]);
  assert.deepEqual(findMatches('cost $5 (x)', '(x)'), [{ start: 8, end: 11 }]);
  assert.equal(escapeRegExp('a.b*'), 'a\\.b\\*');
});

test('find trims the query and stops at the limit', () => {
  assert.deepEqual(findMatches('hello world', ' world '), [{ start: 6, end: 11 }]);
  assert.equal(findMatches('x'.repeat(50), 'x', 10).length, 10);
});

test('find keeps offsets true when lower-casing changes the length', () => {
  const text = 'İstanbul and istanbul';
  const found = findMatches(text, 'istanbul');
  for (const m of found) assert.equal(text.slice(m.start, m.end).toLowerCase().replace('i̇', 'i'), 'istanbul');
  assert.ok(found.length >= 1);
});

test('next and previous wrap round', () => {
  assert.equal(stepIndex(-1, 3, 1), 0);
  assert.equal(stepIndex(-1, 3, -1), 2);
  assert.equal(stepIndex(2, 3, 1), 0);
  assert.equal(stepIndex(0, 3, -1), 2);
  assert.equal(stepIndex(0, 0, 1), -1);
});

test('the counter reads "3 of 12"', () => {
  assert.equal(counterText(2, 12, 'x'), '3 of 12');
  assert.equal(counterText(0, 0, 'x'), 'No matches');
  assert.equal(counterText(0, 0, ''), '');
  assert.equal(counterText(0, 1000, 'x', true), '1 of 1,000+');
});

// ---- the fit check -------------------------------------------------------------------------

const LLAMA8B = { layers: 32, heads: 32, kvHeads: 8, embedding: 4096, keyLength: null, valueLength: null };

test('KV cache per token comes from the model shape', () => {
  // 32 layers × 8 KV heads × (128 + 128) × 2 bytes = 131,072 bytes (128 KiB).
  assert.equal(kvBytesPerToken(LLAMA8B), 131072);
  // Explicit key and value lengths win over embedding / heads.
  assert.equal(kvBytesPerToken({ layers: 2, heads: 4, kvHeads: 2, embedding: 64, keyLength: 32, valueLength: 16 }), 2 * 2 * 48 * 2);
  // No KV-head count: every head keeps its own keys and values.
  assert.equal(kvBytesPerToken({ layers: 1, heads: 4, embedding: 64 }), 1 * 4 * 32 * 2);
  assert.equal(kvBytesPerToken({ layers: 0, heads: 4, embedding: 64 }), null);
  assert.equal(kvBytesPerToken(null), null);
  assert.equal(kvBytesPerToken({ layers: 4 }), null);
});

test('the context is your setting, else the model, else Ollama assumed', () => {
  assert.deepEqual(contextFor({ num_ctx: 8192 }, { configuredContext: 2048 }).tokens, 8192);
  assert.equal(contextFor({}, { configuredContext: 2048 }).tokens, 2048);
  const fallback = contextFor({}, null);
  assert.equal(fallback.tokens, 4096);
  assert.equal(fallback.assumed, true);
});

test('free memory counts what the model already holds', () => {
  const gpu = { memory_total_bytes: 10 * GIB, memory_used_bytes: 7 * GIB };
  assert.deepEqual(gpuMemory(gpu), { total: 10 * GIB, free: 3 * GIB, held: 0 });
  assert.deepEqual(gpuMemory(gpu, 5 * GIB), { total: 10 * GIB, free: 8 * GIB, held: 5 * GIB });
  assert.deepEqual(gpuMemory(gpu, 50 * GIB), { total: 10 * GIB, free: 10 * GIB, held: 50 * GIB });
  assert.equal(gpuMemory(null), null);
  assert.equal(gpuMemory({ memory_total_bytes: 0 }), null);
});

test('fits, tight and will not fit, with the arithmetic shown', () => {
  const memory = { total: 10 * GIB, free: 8 * GIB };
  const context = { tokens: 8192, source: 'your setting' };
  // 4 GiB + 1 GiB of cache + 0.25 GiB of buffers + 1.25 GiB of working room.
  const fits = fitCheck({ size: 4 * GIB, shape: LLAMA8B, context, memory });
  assert.equal(fits.level, 'fits');
  assert.equal(fits.need, 4 * GIB + 1.25 * GIB + WORKING_ALLOWANCE);
  assert.match(fits.tooltip, /estimate/);
  assert.match(fits.tooltip, /8,192 tokens × 128 KiB = 1\.0 GiB \(from the model’s shape\)/);
  assert.match(fits.tooltip, /about 6\.5 GiB needed/);
  assert.match(fits.tooltip, /8\.0 GiB free of 10\.0 GiB/);
  // 7 GiB + 2.5 GiB: over the free memory, under the total.
  assert.equal(fitCheck({ size: 7 * GIB, shape: LLAMA8B, context, memory }).level, 'tight');
  // Over the card but within the combined graphics and system memory budget.
  const withRam = { ...memory, ram: 16 * GIB };
  const spill = fitCheck({ size: 12 * GIB, shape: LLAMA8B, context, memory: withRam });
  assert.equal(spill.level, 'spill');
  assert.equal(spill.label, 'Uses system memory');
  assert.match(spill.tooltip, /Part of it runs from system memory/);
  assert.match(spill.tooltip, /System memory budget: 8\.0 GiB of 16\.0 GiB total/);
  // 16 GiB + 2.5 GiB is over the 18 GiB combined budget.
  const no = fitCheck({ size: 16 * GIB, shape: LLAMA8B, context, memory: withRam });
  assert.equal(no.level, 'no');
  assert.equal(no.label, 'Won’t fit');
  assert.equal(fitCheck({ size: 15 * GIB, shape: LLAMA8B, context, memory: withRam }).level, 'spill');
  // System memory not read: neither "it spills" nor "it won't fit" can be said.
  const unread = fitCheck({ size: 12 * GIB, shape: LLAMA8B, context, memory });
  assert.equal(unread.level, 'unknown');
  assert.equal(unread.label, 'Over the card');
});

test('with no graphics card, system memory alone decides', () => {
  const context = { tokens: 4096, source: 'x' };
  assert.equal(fitCheck({ size: 2 * GIB, context, memory: cpuMemory(8 * GIB) }).level, 'spill');
  assert.equal(fitCheck({ size: 7 * GIB, context, memory: cpuMemory(8 * GIB) }).level, 'no');
  assert.match(fitCheck({ size: 2 * GIB, context, memory: cpuMemory(8 * GIB) }).tooltip, /No graphics card reading/);
  assert.equal(cpuMemory(null), null);
});

test('without a shape the rough rule is used and said', () => {
  const r = fitCheck({ size: GIB, shape: null, context: { tokens: 4096, source: 'x' }, memory: { total: 8 * GIB, free: 8 * GIB } });
  assert.equal(r.rough, true);
  assert.equal(r.kv, ROUGH_KV_PER_TOKEN * 4096);
  assert.match(r.tooltip, /rough rule/);
  assert.equal(fitCheck({ size: 0, context: { tokens: 1 }, memory: { total: 1, free: 1 } }), null);
  assert.equal(fitCheck({ size: GIB, context: { tokens: 1 }, memory: null }), null);
});

// ---- Markdown export -----------------------------------------------------------------------

test('export dates are UTC and headings are one safe line', () => {
  assert.equal(utcText('2026-12-09T23:30:00+02:00'), '2026-12-09 21:30 UTC');
  assert.equal(utcText('nope'), '');
  assert.equal(headingText('# Plan\nfor today'), 'Plan for today');
  assert.equal(headingText('   '), 'Untitled chat');
});

test('a chat exports as readable Markdown', () => {
  const chat = {
    title: 'Trip plan',
    model: 'llama3.1:8b',
    createdAt: '2026-12-09T10:00:00Z',
    updatedAt: '2026-12-09T10:05:00Z',
    messages: [
      { role: 'user', content: 'Where to?', createdAt: '2026-12-09T10:00:00Z', attachments: [{ name: 'map.png', kind: 'image', data: 'AAAA' }] },
      { role: 'assistant', content: 'Lisbon.', thinking: 'Warm.\nCheap.', createdAt: '2026-12-09T10:00:05Z', model: 'llama3.1:8b' },
      { role: 'assistant', content: '', stopped: true },
      { role: 'assistant', content: 'Half', error: 'Ollama\nwent away' },
    ],
  };
  const md = chatMarkdown(chat, { exportedAt: '2026-12-09T11:00:00Z' });
  assert.equal(md, [
    '# Trip plan',
    '',
    '- Model: llama3.1:8b',
    '- Started: 2026-12-09 10:00 UTC',
    '- Last changed: 2026-12-09 10:05 UTC',
    '- Exported from Observatory: 2026-12-09 11:00 UTC',
    '',
    '## You · 2026-12-09 10:00 UTC',
    '',
    'Attached:',
    '- map.png (image)',
    '',
    'Where to?',
    '',
    '## llama3.1:8b · 2026-12-09 10:00 UTC',
    '',
    '> **Reasoning**',
    '>',
    '> Warm.',
    '> Cheap.',
    '',
    'Lisbon.',
    '',
    '## llama3.1:8b',
    '',
    '_Stopped before it answered._',
    '',
    '## llama3.1:8b',
    '',
    'Half',
    '',
    '_Error: Ollama went away_',
    '',
  ].join('\n'));
  assert.ok(!md.includes('AAAA'), 'attachment data never goes into the export');
});

test('an empty chat still exports', () => {
  assert.equal(chatMarkdown({ title: '', messages: [] }), '# Untitled chat\n\n_This chat has no messages._\n');
});

// ---- interface settings --------------------------------------------------------------------

test('interface settings fill defaults and ignore odd values', () => {
  const s12b = { fontFamily: 'default', lineSpacing: 'default', sidebarSide: 'left', sidebarStart: 'remember', statusChip: 'right', stripPlace: 'top', motion: 'system',
    chipAttach: true, chipKnowledge: true, chipThinking: true, chipContext: true, chipModel: true, chipSideChat: true };
  const on = { monitorStrip: false, showLabs: true, renderMaths: true, colourCode: true, chatWidth: 'comfortable', ...s12b }; // S10, S11, S12a, S12b
  assert.deepEqual(interfaceOf({}), { textSize: 'default', density: 'comfortable', sendKey: 'enter', composerHint: true, sideChat: 'closed', ...on });
  assert.deepEqual(
    interfaceOf({ interface: { textSize: 'large', density: 'huge', sendKey: 'ctrl-enter', composerHint: false, sideChat: 'open', monitorStrip: true, renderMaths: false, colourCode: 'no', chatWidth: 'wide' } }),
    { textSize: 'large', density: 'comfortable', sendKey: 'ctrl-enter', composerHint: false, sideChat: 'open', monitorStrip: true, showLabs: true, renderMaths: false, colourCode: true, chatWidth: 'wide', ...s12b },
  );
  // S12a: the side chat is closed by default; an unknown value, and the old "remember", read as closed.
  assert.equal(interfaceOf({ interface: { sideChat: 'sometimes' } }).sideChat, 'closed');
  assert.equal(interfaceOf({ interface: { sideChat: 'remember' } }).sideChat, 'closed');
  // S12a: the chat width is one of three.
  assert.equal(interfaceOf({ interface: { chatWidth: 'full' } }).chatWidth, 'full');
  assert.equal(interfaceOf({ interface: { chatWidth: 'huge' } }).chatWidth, 'comfortable');
  // S10: the Monitor strip is on only when saved as true.
  assert.equal(interfaceOf({ interface: { monitorStrip: 'yes' } }).monitorStrip, false);
});

test('the send key follows the setting', () => {
  const key = (o) => ({ key: 'Enter', shiftKey: false, ctrlKey: false, metaKey: false, altKey: false, isComposing: false, ...o });
  assert.equal(isSendKey(key({}), 'enter'), true);
  assert.equal(isSendKey(key({ shiftKey: true }), 'enter'), false);
  assert.equal(isSendKey(key({ ctrlKey: true }), 'enter'), false);
  assert.equal(isSendKey(key({}), 'ctrl-enter'), false);
  assert.equal(isSendKey(key({ ctrlKey: true }), 'ctrl-enter'), true);
  assert.equal(isSendKey(key({ isComposing: true }), 'enter'), false);
  assert.equal(isSendKey(key({ key: 'a' }), 'enter'), false);
  assert.deepEqual(composerHint('ctrl-enter')[0], ['Ctrl+Enter', 'to send']);
  assert.equal(shortcutList('ctrl-enter')[1][1][0][0], 'Ctrl+Enter');
});

// ---- "What was sent" -----------------------------------------------------------------------

test('options use plain names', () => {
  assert.deepEqual(optionsLines({ num_ctx: 8192, num_predict: -1, top_p: 0.9, mirostat: 1 }), ['context 8,192', 'max reply length no limit', 'top P 0.9', 'mirostat 1']);
});

test('what came back is listed per request', () => {
  const r = { doneReason: 'stop', promptTokens: 12, outputTokens: 50, promptEvalMs: 200, evalMs: 1000, ollamaTotalMs: 3000, ms: 3100, toolsOffered: [] };
  assert.deepEqual(cameBackRows(r), [
    ['Done reason', 'finished normally (stop)'],
    ['Prompt tokens', '12'],
    ['Output tokens', '50'],
    ['Reading the prompt', '200 ms'],
    ['Writing the reply', '1.0 s'],
    ['Ollama’s total', '3.0 s'],
    ['Round trip', '3.1 s'],
  ]);
  assert.deepEqual(roundView(r, 0, 1).cameBack, cameBackRows(r));
  assert.deepEqual(cameBackRows({}), []);
});

// ---- the ask card and the loaded-models card -----------------------------------------------

test('the ask card names the tool and every argument, and counts down', () => {
  assert.equal(askToolLabel('read_file'), 'Read file');
  assert.equal(askToolLabel('mystery'), 'mystery');
  assert.deepEqual(askArgRows({ path: 'a/b.rs', max_results: 5 }), [['Path', 'a/b.rs'], ['At most', '5']]);
  assert.deepEqual(askArgRows(null), []);
  const at = '2026-12-09T10:00:00Z';
  assert.equal(secondsLeft(at, 300, Date.parse(at) + 55e3), 245);
  assert.equal(secondsLeft(at, 300, Date.parse(at) + 999e3), 0);
  assert.equal(countdownText(245), 'No answer counts as Deny in 4:05');
  assert.equal(countdownText(0), 'Counting as Deny now…');
});

test('loaded models say where they sit and when they unload', () => {
  const now = Date.parse('2026-12-09T10:00:00Z');
  assert.equal(untilUnloadText('2026-12-09T10:04:10Z', now), 'Unloads in 4 min 10 s');
  assert.equal(untilUnloadText('2026-12-09T10:00:30Z', now), 'Unloads in 30 s');
  assert.equal(untilUnloadText('2318-01-01T00:00:00Z', now), 'Kept loaded (no time limit)');
  assert.equal(untilUnloadText('2026-12-09T09:00:00Z', now), 'Unloading now');
  assert.equal(untilUnloadText(null, now), 'Unload time not known');
  const G = 1024 ** 3;
  assert.equal(vramText({ size: 6 * G, sizeVram: 6 * G }), '6.0 GiB on the graphics card');
  assert.equal(vramText({ size: 6 * G, sizeVram: 4 * G }), '4.0 GiB on the graphics card, 2.0 GiB in normal memory');
  assert.equal(vramText({ size: 512 * 1024 ** 2, sizeVram: 0 }), '512 MiB in normal memory (not on the graphics card)');
});

// ---- pinned chats --------------------------------------------------------------------------

test('pinned chats come first, in their own group', () => {
  const s = [{ id: 'a' }, { id: 'b', pinned: true }, { id: 'c' }];
  assert.deepEqual(splitPinned(s), { pinned: [{ id: 'b', pinned: true }], rest: [{ id: 'a' }, { id: 'c' }] });
});
