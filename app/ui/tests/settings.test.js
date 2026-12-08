// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// Settings rules (settings/prefs.js), the context meter (chat/context.js) and the small
// Chat-page helpers Phase 2d-1 added. Pure functions: no DOM, no Tauri.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  themeOf, prefsFor, thinkFor, optionsFor, FIELDS, OLLAMA_DEFAULTS, recommended, recLine, formatOption,
  inputBounds, cleanOptionInput, sameAsRecommended, formatBytes, contextNote, loadedText, aboutRows,
} from '../js/settings/prefs.js';
import {
  contextUsage, contextLevel, shortTokens, meterText, meterLabel, bannerText, contextDetails, growthRows,
} from '../js/chat/context.js';
import { linkForBrowser } from '../js/chat/chatfmt.js';
import { newTurn, liveStatusText } from '../js/chat/stream.js';

const field = (key) => FIELDS.find((f) => f.key === key);

test('theme: only dark and light are kept; anything else follows the system', () => {
  assert.equal(themeOf({ theme: 'dark' }), 'dark');
  assert.equal(themeOf({ theme: 'light' }), 'light');
  assert.equal(themeOf({ theme: 'system' }), 'system');
  assert.equal(themeOf({ theme: 'neon' }), 'system');
  assert.equal(themeOf(null), 'system');
});

test('per-model choices: thinking is off unless switched on, damaged entries read as none', () => {
  const s = { perModel: { a: { think: true, options: { temperature: 0.5 } }, b: { think: 'yes' }, c: 'junk', d: { options: [1] } } };
  assert.equal(thinkFor(s, 'a'), true);
  assert.equal(thinkFor(s, 'b'), false, 'only true counts (LOCAL: prefs.think === true)');
  assert.equal(thinkFor(s, 'missing'), false);
  assert.deepEqual(prefsFor(s, 'c'), {});
  assert.deepEqual(optionsFor(s, 'a'), { temperature: 0.5 });
  assert.deepEqual(optionsFor(s, 'd'), {});
  assert.deepEqual(optionsFor(null, 'a'), {});
});

test('fields cover LOCAL’s eight options with Rust’s limits', () => {
  assert.deepEqual(FIELDS.map((f) => f.key), Object.keys(OLLAMA_DEFAULTS));
  assert.deepEqual([field('temperature').min, field('temperature').max], [0, 2]);
  assert.deepEqual([field('num_ctx').min, field('num_ctx').max], [512, 262144]);
  assert.equal(field('num_ctx').integer, true);
});

test('recommended values: the model first, then its card, then Ollama', () => {
  const d = { configuredContext: 8192, parameters: { temperature: 0.6 }, cardDefaults: { temperature: 1, top_k: 64 } };
  const { rec, source } = recommended(d);
  assert.equal(rec.num_ctx, 8192);
  assert.equal(source.num_ctx, 'model');
  assert.equal(rec.temperature, 0.6);
  assert.equal(source.temperature, 'model');
  assert.equal(rec.top_k, 64);
  assert.equal(source.top_k, 'card');
  assert.equal(rec.top_p, 0.9);
  assert.equal(source.top_p, 'ollama');
  assert.equal(recLine(field('top_k'), 64, 'card'), 'Recommended: 64 · model card');
  assert.equal(recLine(field('num_predict'), -1, 'ollama'), 'Recommended: -1 (no limit) · Ollama default');
});

test('option input: empty goes back to recommended, whole numbers round, values stay in range', () => {
  const t = field('temperature');
  const b = inputBounds(t, {});
  assert.equal(cleanOptionInput(t, '', 0.7, b), 0.7);
  assert.equal(cleanOptionInput(t, 'abc', 0.7, b), 0.7);
  assert.equal(cleanOptionInput(t, '5', 0.7, b), 2);
  const ctx = field('num_ctx');
  const cb = inputBounds(ctx, { maxContext: 32768 });
  assert.deepEqual(cb, { min: 512, max: 32768 }, 'never above what the model was trained for');
  assert.equal(cleanOptionInput(ctx, '9000.6', 8192, cb), 9001);
  assert.equal(cleanOptionInput(ctx, '100000', 8192, cb), 32768);
  assert.equal(sameAsRecommended(0.1 + 0.2, 0.3), true);
  assert.equal(formatOption(0.1 + 0.2), '0.3');
  assert.equal(formatOption(1), '1');
});

test('context warnings follow LOCAL (budget, configured context, reloads)', () => {
  assert.equal(contextNote(8192, { contextBudget: 12288, configuredContext: 8192 }), null);
  const over = contextNote(16384, { contextBudget: 12288, configuredContext: 8192 });
  assert.equal(over.warn, true);
  assert.match(over.text, /Past your memory budget/);
  assert.match(over.text, /reload the model/);
  const differs = contextNote(4096, { contextBudget: 12288, configuredContext: 8192 });
  assert.equal(differs.warn, false);
  assert.match(differs.text, /reload/);
  assert.match(contextNote(16384, { configuredContext: 8192 }).text, /no memory budget/);
});

test('model facts read plainly', () => {
  assert.equal(formatBytes(5.2e9), '5.20 GB');
  assert.equal(formatBytes(null), 'unknown');
  const now = Date.parse('2026-12-09T12:00:00Z');
  assert.equal(
    loadedText({ sizeVram: 6.1e9, contextLength: 8192, expiresAt: '2026-12-09T12:04:00Z' }, now),
    'Loaded · 6.10 GB on the graphics card (Ollama’s figure) · context 8,192 · unloads by itself in about 4 min',
  );
  const rows = aboutRows('qwen3:8b', { thinking: true, configuredContext: null }, 5.2e9, 'qwen3:8b');
  assert.equal(rows[0][1], 'qwen3:8b (default for new chats)');
  assert.equal(rows.find(([k]) => k === 'Context set for this name')[1], 'none (Ollama’s default applies)');
  assert.equal(rows.at(-1)[2], true, 'an unrecorded hash is shown muted');
});

const reply = (promptTokens, outputTokens, contextLimit) => ({ role: 'assistant', stats: { promptTokens, outputTokens, contextLimit } });

test('context meter: last reply prompt + output against the window it ran in', () => {
  const msgs = [{ role: 'user' }, reply(400, 100, 8192), { role: 'user' }, reply(6410, 310, 8192), { role: 'assistant', stats: null }];
  const u = contextUsage(msgs, 4096);
  assert.equal(u.used, 6720);
  assert.equal(u.limit, 8192, 'the reply’s own limit wins over the model setting');
  assert.equal(u.pct, 82);
  assert.equal(contextLevel(u.pct), 'amber');
  assert.equal(meterText(u), '6.7k / 8.2k');
  assert.match(meterLabel(u), /6,720 of 8,192 tokens \(82%\)/);
  assert.match(bannerText(u), /82% of the model's memory/);
  assert.equal(contextDetails(u).headline, '6,720 of 8,192 tokens used (82%)');
  assert.deepEqual(growthRows(msgs), [['#1', '400', '100', '500'], ['#2', '6,410', '310', '6,720']]);
});

test('context meter: no replies, unknown limits and the colour steps', () => {
  assert.deepEqual(contextUsage([], 8192), { used: 0, limit: 8192, pct: 0, last: null });
  const unknown = contextUsage([reply(100, 20, null)], null);
  assert.equal(unknown.pct, null);
  assert.equal(contextLevel(null), 'unknown');
  assert.equal(meterText(unknown), '120 tokens');
  assert.equal(bannerText(unknown), null);
  assert.equal(contextLevel(59), 'ok');
  assert.equal(contextLevel(60), 'amber');
  assert.equal(contextLevel(85), 'red');
  assert.equal(bannerText({ pct: 74 }), null);
  assert.ok(bannerText({ pct: 75 }));
  assert.equal(contextUsage([reply(9000, 900, 8192)]).pct, 100, 'capped at 100');
  assert.equal(shortTokens(40960), '41k');
  assert.equal(shortTokens(950), '950');
});

test('links for the browser: apostrophes are percent-encoded, nothing else changes', () => {
  assert.equal(linkForBrowser("https://en.wikipedia.org/wiki/Hitchhiker's_Guide"), 'https://en.wikipedia.org/wiki/Hitchhiker%27s_Guide');
  assert.equal(linkForBrowser('https://example.com/a?b=1#c'), 'https://example.com/a?b=1#c');
  assert.equal(linkForBrowser(null), '');
});

test('hidden reasoning still says the model is thinking', () => {
  const turn = newTurn();
  turn.phase = 'reasoning';
  assert.equal(liveStatusText(turn, { showReasoning: true }), '');
  assert.match(liveStatusText(turn, { showReasoning: false }), /Thinking \(hidden; turn on "Show reasoning" in Settings/);
  assert.equal(liveStatusText(turn, { stopping: true, showReasoning: false }), 'Stopping…');
});
