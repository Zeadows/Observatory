// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// S5 (context and inference reliability): the retry and overflow events of the stream, the
// pre-send estimate (meter, banner, send check), manual compaction's rules (which summaries
// apply, which ranges may be summarised), "What was sent" additions (retries, timeline,
// estimate, summaries, truncation), the Monitor's event log, and the page rules for the new
// modules (text nodes only, no inline styles, bundle and mock know them).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { newTurn, applyEvent, liveMessage, liveStatusText, isLive } from '../js/chat/stream.js';
import {
  estimateUsage, estimateMeterLevel, estimateMeterText, estimateHeadline, estimateRows, estimateBanner, overBlocker,
  overflowLine, estimateKey, OVERFLOW_ACTIONS, methodText,
} from '../js/chat/estimatefmt.js';
import {
  activeSummaries, rangeChoices, defaultRange, rangeProblem, rangeText, dividerText, activeKey, newChatDraft,
} from '../js/chat/compactfmt.js';
import {
  timelineRows, retryLines, estimateRows as sentEstimateRows, truncationText, summaryLines, sentView,
} from '../js/chat/sentfmt.js';
import { kindLabel, kindTone, filterChoices, eventRows, mergeEvents, emptyText } from '../js/pages/eventsfmt.js';

import { contextDetails, lastReplyLabel, measuredContext, meterText } from '../js/chat/context.js';
import { startCompaction } from '../js/chat/compact.js';

const dir = fileURLToPath(new URL('../js/', import.meta.url));
const read = (f) => readFileSync(`${dir}${f}`, 'utf8');

test('the overflow blocker yields only to an eligible automatic compaction or an explicit override', () => {
  const estimate = { tokens: 8000, reserve: 1000, effective: 8192, level: 'over' };
  const blocked = estimateUsage({ estimate, canAutoCompact: false });
  assert.match(overBlocker(blocked), /Send anyway/);
  assert.equal(overBlocker(blocked, true), null);
  assert.equal(overBlocker(estimateUsage({ estimate, canAutoCompact: true })), null);
});

test('the last reply meter distinguishes measured counts from an assumed context limit', () => {
  const reply = { role: 'assistant', model: 'm', stats: { promptTokens: 900, outputTokens: 100, contextLimit: 4096 },
    request: { estimate: { effective: 4096, source: 'default' } } };
  const assumed = measuredContext([reply], 'm', []);
  assert.equal(assumed.used, 1000);
  assert.match(meterText(assumed), /~4\.1k/);
  assert.match(lastReplyLabel(assumed), /estimated context limit/);
  assert.match(contextDetails(assumed).rows[0][1], /assumed default/);
  for (const source of ['option', 'model', 'loaded']) {
    reply.request.estimate.source = source;
    const usage = measuredContext([reply], 'm', []);
    assert.equal(usage.source, source);
    assert.doesNotMatch(meterText(usage), /~/);
  }
});

test('the compact and stop states share a reserved, labelled icon slot', () => {
  const html = read('../index.html');
  const css = read('../css/shell.css');
  assert.match(html, /<span class="chat-compact-slot"><button class="icon-btn chat-compact"[^>]+aria-label="Compact now"[^>]*><\/button><\/span>/);
  assert.match(css, /\.chat-compact-slot \{ flex: 0 0 var\(--chip-h\); height: var\(--chip-h\); \}/);
  assert.match(read('chat/meter.js'), /replaceChildren\(chatIcon\(running \? 'stop' : 'compact'\)\)/);
});

test('a missed Stop shows feedback only while manual compaction is still pending', async (t) => {
  const toasts = [];
  const host = { children: [], append: (node) => toasts.push(node.textContent) };
  t.mock.timers.enable({ apis: ['setTimeout'] });
  globalThis.document = {
    querySelector: () => host,
    getElementById: () => ({ textContent: '' }),
    createElement: () => ({}),
  };
  t.after(() => { delete globalThis.document; });

  const view = { chat: { id: 'chat' }, setSummaries() {} };
  let finish;
  let stopped;
  const { compactNow, compactingNow } = startCompaction({
    dom: {}, state: { current: view, selectedModel: 'm' }, turns: new Set(), waiting: new Set(),
    approvingPlan: () => false, renderMeter() {}, renderComposer() {}, refreshEstimate() {},
    api: {
      compactNow: () => new Promise((resolve) => { finish = resolve; }),
      stop: () => new Promise((resolve) => { stopped = resolve; }),
    },
  });
  const running = compactNow(view);
  const earlyStop = compactNow(view);
  stopped(false);
  await earlyStop;
  assert.equal(compactingNow(), true);
  assert.match(toasts[0], /Try again if it is still running/);
  const lateStop = compactNow(view);
  finish({ summaries: [] });
  await running;
  stopped(false);
  await lateStop;
  assert.equal(compactingNow(), false);
  assert.equal(toasts.length, 2);
  assert.match(toasts[1], /Older messages compacted/);
});

test('the request view hides legacy unsent workspace excerpts and shows which retry carried them', () => {
  const workspaceContext = { message: 'Excerpt', sentChars: 7, excerpts: [{}] };
  const rounds = [{ workspaceContextRemoved: true }];
  const request = { model: 'm', workspaceContext, rounds };
  assert.deepEqual(sentView(request).workspaceContext, { note: 'Workspace context was omitted after Read access was revoked.' });
  rounds[0].workspaceContextAttempts = [{ attempt: 1, included: true }, { attempt: 2, included: false }];
  const retried = sentView(request);
  assert.equal(retried.workspaceContext.sentChars, 7);
  assert.ok(retried.rounds[0].lines.includes('Workspace context went with attempt 1. The last attempt omitted it.'));
});

// ---- the stream: retries and overflow --------------------------------------------------------

test('a retry is a visible pause with its attempt; the reply then continues as normal', () => {
  const t = newTurn(0);
  applyEvent(t, { type: 'start', chat: { id: 'c1' }, assistantId: 'a1' });
  const changed = applyEvent(t, { type: 'retry', attempt: 1, max_attempts: 3, wait_ms: 1000, message: 'Ollama is busy, retrying (2 of 3)…' });
  assert.ok(changed.has('status'));
  assert.equal(liveStatusText(t), 'Ollama is busy, retrying (2 of 3)…');
  assert.deepEqual(t.retries, [{ attempt: 1, maxAttempts: 3, waitMs: 1000 }]);
  assert.ok(isLive(t), 'still live: Stop and Cancel apply');
  applyEvent(t, { type: 'text_delta', text: 'Hello' }, 5);
  assert.equal(t.notice, null, 'the notice goes once text arrives');
  assert.equal(t.content, 'Hello', 'no text was lost or repeated');
  assert.equal(liveStatusText(t), '');
  // A retry without its own wording still says what is happening.
  const u = newTurn(0);
  applyEvent(u, { type: 'retry', attempt: 2 });
  assert.match(liveStatusText(u), /busy, retrying/);
});

test('an overflow error ends the reply and carries its numbers to the message', () => {
  const t = newTurn(0);
  applyEvent(t, { type: 'start', chat: { id: 'c1' }, assistantId: 'a1' });
  applyEvent(t, { type: 'error', message: 'This chat no longer fits the model’s memory.', retryable: false, overflow: { needed: 2434, available: 2048 } });
  applyEvent(t, { type: 'turn_finished', reason: 'failed' });
  const m = liveMessage(t, { model: 'm' });
  assert.equal(m.errorKind, 'context_overflow');
  assert.deepEqual(m.errorDetail, { needed: 2434, available: 2048 });
  assert.match(m.error, /no longer fits/);
  // An ordinary error has no overflow fields.
  const e = newTurn(0);
  applyEvent(e, { type: 'error', message: 'boom' });
  assert.equal(liveMessage(e).errorKind, undefined);
});

test('the overflow box offers the three ways out and says nothing was cut', () => {
  assert.deepEqual(OVERFLOW_ACTIONS.map((a) => a.id), ['summarise', 'newChat', 'context']);
  assert.match(OVERFLOW_ACTIONS[0].label, /^Summarise older messages…$/);
  assert.match(OVERFLOW_ACTIONS[1].label, /new chat with a summary/);
  assert.match(OVERFLOW_ACTIONS[2].label, /Increase context in Settings/);
  assert.equal(overflowLine({ needed: 2434, available: 2048 }),
    'Too long for the model’s context: it needs about 2,434 tokens and the model has room for 2,048. Nothing was cut.');
  assert.match(overflowLine({}), /Nothing was cut/);
  assert.match(overflowLine(null), /refused/);
});

// ---- the estimate ----------------------------------------------------------------------

const REPLY = (over = {}) => ({
  model: 'm',
  estimate: { tokens: 1200, reserve: 1024, effective: 4096, source: 'default', trained: 131072, level: 'ok', method: 'chars',
    charsPerToken: 4, parts: { system: 800, tools: 0, history: 3000, attachments: 400, summaries: 0, draft: 20, images: 1 }, ...over },
  summaries: [], excluded: 0, warnPct: 85,
});

test('the meter shows used / effective and the trained length only as "supports up to"', () => {
  const u = estimateUsage(REPLY());
  assert.equal(u.limit, 4096, 'never the trained length');
  assert.equal(u.pct, Math.round(((1200 + 1024) / 4096) * 100), 'the reply allowance counts');
  assert.equal(estimateMeterText(u), '~1.2k / 4.1k');
  assert.equal(estimateHeadline(u), 'Context: 1,200 / 4,096 tokens (model supports up to 131,072)');
  assert.equal(estimateMeterLevel(u), 'ok');
  assert.equal(estimateMeterLevel(estimateUsage(REPLY({ level: 'warn' }))), 'amber');
  assert.equal(estimateMeterLevel(estimateUsage(REPLY({ level: 'over' }))), 'red');
  // No trained length, or one no larger: no "supports up to".
  assert.equal(estimateHeadline(estimateUsage(REPLY({ trained: null }))), 'Context: 1,200 / 4,096 tokens');
  assert.equal(estimateUsage(null), null);
  assert.equal(estimateUsage({ estimate: { tokens: 5 } }), null, 'no effective context, no estimate');
});

test('the dialog rows name the source, the method, the parts and the summaries', () => {
  const u = estimateUsage({ ...REPLY({ method: 'calibrated', charsPerToken: 3.5, source: 'loaded' }),
    summaries: [{ id: 's' }], excluded: 4 });
  const rows = Object.fromEntries(estimateRows(u));
  assert.match(rows['Effective context'], /^4,096 tokens: what Ollama loaded the model with/);
  assert.match(rows['Model supports up to'], /131,072/);
  assert.match(rows['Next request'], /estimate, calibrated from the last reply \(about 3\.5 characters per token\)/);
  assert.equal(rows['Kept for the reply'], '1,024 tokens');
  assert.equal(rows['Earlier messages'], 'about 858 tokens (3,000 characters)');
  assert.equal(rows['Tool definitions'], undefined, 'empty parts are left out');
  assert.match(rows.Pictures, /^1 /);
  assert.equal(rows['Summaries in use'], '1: 4 older messages are not sent');
  assert.match(methodText(estimateUsage(REPLY())), /about 4 characters per token/);
});

test('a warning from ~85%; above 100% sending is held back until "Send anyway"', () => {
  assert.equal(estimateBanner(estimateUsage(REPLY())), null);
  const warn = estimateBanner(estimateUsage(REPLY({ level: 'warn' })));
  assert.equal(warn.level, 'warn');
  assert.match(warn.text, /\(estimate\)/);
  const overU = estimateUsage(REPLY({ tokens: 3900, level: 'over' }));
  const over = estimateBanner(overU);
  assert.equal(over.level, 'over');
  assert.match(over.text, /about 3,900 tokens plus 1,024 for the reply, and the model has room for 4,096/);
  assert.match(over.text, /nothing is ever cut without telling you/);
  assert.match(overBlocker(overU), /Send anyway/);
  assert.equal(overBlocker(overU, true), null, 'Send anyway overrides');
  assert.equal(overBlocker(estimateUsage(REPLY({ level: 'warn' }))), null, 'a warning never blocks');
  assert.equal(overBlocker(null), null, 'no estimate, no block (Ollama still refuses, never truncates)');
});

test('the estimate is asked again only when what it depends on changed', () => {
  const base = { chatId: 'c', model: 'm', draft: 'hi', attachments: [], messages: [{ id: 'a' }], summaries: [] };
  assert.equal(estimateKey(base), estimateKey({ ...base }));
  for (const change of [{ draft: 'hi!' }, { model: 'n' }, { attachments: ['u1'] }, { messages: [{ id: 'a' }, { id: 'b' }] },
    { summaries: [{ id: 's' }] }, { chatId: null }]) {
    assert.notEqual(estimateKey(base), estimateKey({ ...base, ...change }), JSON.stringify(change));
  }
});

// ---- compaction rules (mirror context.rs) ---------------------------------------------------

const M = (id, role, content = id) => ({ id, role, content });
const CHAT = (summaries) => ({
  messages: [M('m0', 'user'), M('m1', 'assistant'), M('m2', 'user'), M('m3', 'assistant'), M('m4', 'user'), M('m5', 'assistant')],
  ...(summaries ? { summaries } : {}),
});
const S = (id, ids) => ({ id, ids, text: `summary ${id}`, model: 'm', firstId: ids[0], lastId: ids.at(-1) });

test('a summary applies only while its messages are there, in order and not overlapping', () => {
  assert.deepEqual(activeSummaries(CHAT()), []);
  const one = activeSummaries(CHAT([S('s1', ['m0', 'm1', 'm2', 'm3'])]));
  assert.deepEqual(one.map((a) => [a.first, a.last]), [[0, 3]]);
  // A message was edited away (ids no longer contiguous): the originals are sent instead.
  assert.deepEqual(activeSummaries(CHAT([S('s1', ['m0', 'm2'])])), []);
  // Gone from the chat.
  assert.deepEqual(activeSummaries(CHAT([S('s1', ['zz', 'm1'])])), []);
  // Overlapping: the first one stored wins.
  const two = activeSummaries(CHAT([S('s1', ['m2', 'm3']), S('s2', ['m0', 'm1', 'm2', 'm3'])]));
  assert.deepEqual(two.map((a) => a.summary.id), ['s1']);
  // Not well formed: kept on disk, never applied.
  assert.deepEqual(activeSummaries(CHAT([{ id: 's', ids: [], text: 'x' }, { ids: ['m0'] }, null])), []);
  // Sorted by position.
  const sorted = activeSummaries(CHAT([S('b', ['m2', 'm3']), S('a', ['m0', 'm1'])]));
  assert.deepEqual(sorted.map((a) => a.summary.id), ['a', 'b']);
  assert.equal(activeKey(sorted), 'a:0:1|b:2:3');
});

test('ranges are whole turns, skip summarised messages, and the newest turn is kept by default', () => {
  const chat = CHAT();
  const { starts, ends } = rangeChoices(chat.messages, []);
  assert.deepEqual(starts.map((c) => c.id), ['m0', 'm2', 'm4']);
  assert.deepEqual(ends.map((c) => c.id), ['m1', 'm3', 'm5']);
  assert.match(starts[0].label, /^1\. You: m0$/);
  assert.deepEqual(defaultRange(chat.messages, []), { first: 0, last: 3 }, 'up to the reply before the last question');
  const active = activeSummaries(CHAT([S('s1', ['m0', 'm1'])]));
  assert.deepEqual(rangeChoices(chat.messages, active).starts.map((c) => c.id), ['m2', 'm4']);
  assert.deepEqual(defaultRange(chat.messages, active), { first: 2, last: 3 });
  // One turn only: it may still be summarised.
  assert.deepEqual(defaultRange([M('a', 'user'), M('b', 'assistant')], []), { first: 0, last: 1 });
  // Nothing to summarise.
  assert.equal(defaultRange([M('a', 'user')], []), null);
  assert.equal(defaultRange([], []), null);
  // Pending (optimistic) messages are never offered.
  assert.deepEqual(rangeChoices([{ ...M('p', 'user'), pending: true }], []).starts, []);
});

test('the range checks say what the core would say', () => {
  const { messages } = CHAT();
  assert.equal(rangeProblem(messages, [], 0, 3), null);
  assert.match(rangeProblem(messages, [], 3, 0), /must come before/);
  assert.match(rangeProblem(messages, [], 1, 3), /whole turns/);
  assert.match(rangeProblem(messages, [], 0, 2), /whole turns/);
  const active = activeSummaries(CHAT([S('s1', ['m2', 'm3'])]));
  assert.match(rangeProblem(messages, active, 0, 5), /already summarised/);
  assert.match(rangeProblem(messages, [], 0, 99), /Pick/);
  assert.equal(rangeText(0, 3), 'Messages 1–4 (4 messages)');
  assert.equal(dividerText({ first: 0, last: 3 }), 'Summary of messages 1–4 is sent instead of these 4 messages. The originals are kept.');
  assert.match(newChatDraft('  The gist.  '), /summary of an earlier chat, for context:\n\nThe gist\.\n\n$/);
});

// ---- "What was sent" -----------------------------------------------------------------------

test('the timeline labels each step measured or estimated', () => {
  const full = timelineRows({ loadMs: 1200, promptEvalMs: 300, firstTokenMs: 1600, evalMs: 2000, ollamaTotalMs: 3600, ms: 3700 });
  assert.deepEqual(full.map((r) => [r.label, r.how]), [
    ['Loading the model', 'measured'], ['Reading the prompt', 'measured'], ['First word after', 'measured'],
    ['Writing the reply', 'measured'], ['Ollama’s total', 'measured'], ['Round trip', 'measured'],
  ]);
  // Ollama gave no prompt time: worked out from the total.
  const est = timelineRows({ loadMs: 1000, evalMs: 2000, ollamaTotalMs: 3500 });
  const prompt = est.find((r) => r.label === 'Reading the prompt');
  assert.deepEqual([prompt.value, prompt.how], ['500 ms', 'estimated']);
  assert.equal(est.find((r) => r.label === 'First word after').how, 'estimated');
  // Time spent waiting to retry is its own step.
  const waited = timelineRows({ retries: [{ attempt: 1, waitedMs: 1000 }, { attempt: 2, waitedMs: 2000 }], ms: 4000 });
  assert.deepEqual([waited[0].label, waited[0].value], ['Waiting to retry', '3.0 s']);
  assert.deepEqual(timelineRows({}), []);
});

test('attempts are listed, and a failed last attempt says Observatory stopped trying', () => {
  const r = { retries: [{ attempt: 1, error: 'Ollama is busy (HTTP 503)', waitedMs: 1000 }], finish: 'completed' };
  assert.deepEqual(retryLines(r), [
    'Attempt 1 did not start (Ollama is busy (HTTP 503)); tried again after 1.0 s.',
    'Attempt 2 went through.',
  ]);
  assert.match(retryLines({ ...r, finish: 'failed' }).at(-1), /failed as well; Observatory stopped trying/);
  assert.deepEqual(retryLines({}), []);
});

test('the record shows the estimate, the summaries sent and possible truncation', () => {
  const rows = Object.fromEntries(sentEstimateRows({ tokens: 2000, reserve: 1024, effective: 4096, source: 'default', trained: 131072, method: 'chars' }, 1950));
  assert.match(rows['Estimated before sending'], /about 2,000 tokens/);
  assert.equal(rows['Counted by Ollama'], '1,950 tokens');
  assert.equal(rows.Context, '4,096 tokens (Ollama’s default; the model supports up to 131,072)');
  assert.deepEqual(sentEstimateRows(null), []);
  assert.match(truncationText({ estimated: 3000, evaluated: 1200 }), /read 1,200 tokens, far fewer than the 3,000 estimated/);
  assert.equal(truncationText(null), null);
  const lines = summaryLines([{ firstIndex: 0, lastIndex: 3, count: 4, chars: 120, text: 'gist' }]);
  assert.deepEqual(lines, [{ line: 'Summary of messages 1–4 sent instead of those 4 messages · 120 characters', text: 'gist' }]);
  const view = sentView({ model: 'm', rounds: [{ finish: 'completed', promptTokens: 10, retries: [{ attempt: 1, error: 'busy', waitedMs: 1000 }] }],
    estimate: { tokens: 12, effective: 4096, reserve: 1024, source: 'model' }, possibleTruncation: { estimated: 400, evaluated: 10 },
    summaries: [{ firstIndex: 0, lastIndex: 1, count: 2, chars: 4, text: 'gist' }] });
  assert.equal(view.rounds[0].retries.length, 2);
  assert.ok(view.estimate.length >= 3);
  assert.ok(view.truncation);
  assert.equal(view.summaries.length, 1);
  // A record from before S5 shows none of it.
  const old = sentView({ model: 'm', rounds: [{ finish: 'completed' }] });
  assert.deepEqual([old.estimate, old.truncation, old.summaries, old.rounds[0].retries], [[], null, [], []]);
});

// ---- the event log ------------------------------------------------------------------------

test('events: plain kind names, new kinds still readable, newest first, filtered', () => {
  assert.equal(kindLabel('context_overflow'), 'Too long for the context');
  assert.equal(kindLabel('permission_decision'), 'Permission');
  assert.equal(kindLabel('sandbox_start'), 'Sandbox start', 'later kinds show without a page change');
  assert.equal(kindTone('error'), 'bad');
  assert.equal(kindTone('retry'), 'warn');
  assert.equal(kindTone('model_load'), 'ok');
  const events = [
    { seq: 1, at: '2026-12-09T10:00:00Z', kind: 'model_load', text: 'loaded' },
    { seq: 2, at: '2026-12-09T10:01:00Z', kind: 'retry', text: 'busy' },
    { seq: 3, at: 'nonsense', kind: 'sandbox_start', text: 'started' },
  ];
  assert.deepEqual(eventRows(events).map((r) => r.seq), [3, 2, 1]);
  assert.deepEqual(eventRows(events, 'retry').map((r) => r.text), ['busy']);
  assert.equal(eventRows(events)[0].time, '', 'an unreadable time is left blank');
  assert.ok(filterChoices(events).some(([v]) => v === 'sandbox_start'));
  assert.equal(filterChoices([])[0][0], 'all');
  const merged = mergeEvents(events.slice(0, 2), [events[1], events[2]], 2);
  assert.deepEqual(merged.map((e) => e.seq), [2, 3], 'no duplicates; only the newest are kept');
  assert.match(emptyText('all', 0), /Nothing has happened yet/);
  assert.match(emptyText('retry', 3), /No retry events/);
});

// ---- page rules ----------------------------------------------------------------------------

test('the S5 modules build no HTML from text and set no inline styles', () => {
  for (const f of ['chat/estimatefmt.js', 'chat/compactfmt.js', 'chat/compact.js', 'chat/meter.js', 'pages/eventsfmt.js', 'pages/eventscard.js']) {
    const src = read(f);
    for (const bad of ['innerHTML', 'outerHTML', 'insertAdjacentHTML', 'document.write', 'createContextualFragment', "setAttribute('style'"]) {
      assert.equal(src.includes(bad), false, `${f} uses ${bad}`);
    }
  }
  // The meter's fill width is the one CSSOM write (allowed by the CSP); no other style writes.
  for (const f of ['chat/compact.js', 'pages/eventscard.js', 'chat/estimatefmt.js', 'chat/compactfmt.js']) {
    assert.equal(read(f).includes('.style.'), false, `${f} writes a style`);
  }
});

test('the event log card polls only while the Monitor is shown and never shows content', () => {
  const card = read('pages/eventscard.js');
  assert.match(card, /const visible = \(\) => active && !document\.hidden;/);
  assert.match(card, /invoke\('diag_events'/);
  assert.match(read('main.js'), /eventsCard\.setActive\(on\)/);
});

test('the preview bundle and mock know the S5 modules and commands', () => {
  const bundle = readFileSync(fileURLToPath(new URL('../../preview/bundle.py', import.meta.url)), 'utf8');
  const start = bundle.indexOf('ORDER = [');
  const order = bundle.slice(start, bundle.indexOf(']', start));
  const at = (m) => order.indexOf(`'js/${m}'`);
  for (const m of ['chat/estimatefmt.js', 'chat/compactfmt.js', 'chat/compact.js', 'pages/eventsfmt.js', 'pages/eventscard.js']) assert.ok(at(m) > 0, m);
  assert.ok(at('chat/context.js') < at('chat/estimatefmt.js'), 'estimatefmt uses context.js');
  assert.ok(at('chat/estimatefmt.js') < at('chat/view.js') && at('chat/compactfmt.js') < at('chat/view.js'));
  assert.ok(at('chat/attachfmt.js') < at('chat/meter.js'));
  assert.ok(at('chat/compact.js') < at('pages/chat.js'));
  assert.ok(at('pages/eventsfmt.js') < at('pages/eventscard.js') && at('pages/eventscard.js') < at('main.js'));
  const mock = readFileSync(fileURLToPath(new URL('../../preview/mock.js', import.meta.url)), 'utf8');
  for (const c of ['chat_estimate', 'chat_summarise', 'chat_summary_save', 'chat_summary_remove', 'diag_events']) {
    assert.match(mock, new RegExp(`case '${c}'`), c);
  }
});

test('the measured context comes from the latest complete reply with the same model and summaries', () => {
  const reply = {
    role: 'assistant', model: 'local',
    stats: { promptTokens: 350, outputTokens: 50 },
    request: { estimate: { effective: 2048 }, summaries: [{ id: 's1' }] },
  };
  const summary = [{ summary: { id: 's1' } }];
  assert.equal(measuredContext([reply], 'local', summary).used, 400);
  assert.equal(measuredContext([reply], 'local', summary).limit, 2048);
  assert.equal(measuredContext([reply], 'other', summary), null);
  assert.equal(measuredContext([reply], 'local', []), null);
  assert.equal(measuredContext([reply, { role: 'assistant', model: 'local' }], 'local', summary), null);
});

test('compaction progress and its persisted token breakdown are available to the chat', () => {
  const turn = newTurn();
  applyEvent(turn, { type: 'compacting' });
  assert.equal(turn.compacting, true);
  const change = applyEvent(turn, { type: 'compaction', note: 'Automatically compacted older messages.' });
  assert.ok(change.has('compaction'));
  assert.equal(turn.compacting, false);
  assert.match(turn.compactionNote, /Automatically compacted/);
  const tokenBreakdown = { system: 8, tools: 0, history: 400, workspace: 0, attachments: 12, skills: 0, template: 8 };
  const view = sentView({
    compaction: { automatic: true, count: 6 },
    summaries: [{ text: 'Earlier discussion.', compaction: { automatic: true, tokenBreakdown, promptTokens: 460 } }],
    rounds: [{ tokenBreakdown }],
  });
  assert.equal(view.compaction.count, 6);
  assert.deepEqual(view.summaries[0].compaction.usage, [['Prompt tokens', '460']]);
  assert.deepEqual(view.rounds[0].tokenBreakdown, [
    ['System instructions', '8'], ['Tool definitions', '0'], ['History', '400'],
    ['Workspace context', '0'], ['Attachments', '12'], ['Skills', '0'], ['Message formatting', '8'],
  ]);
});

test('What was sent lists the owner’s custom instructions as their own part', () => {
  const tokenBreakdown = { system: 250, instructions: 21, tools: 900, history: 40, workspace: 0, attachments: 0, skills: 610, template: 8 };
  const view = sentView({ rounds: [{ tokenBreakdown }] });
  assert.deepEqual(view.rounds[0].tokenBreakdown.slice(0, 3), [
    ['System instructions', '250'], ['Your custom instructions', '21'], ['Tool definitions', '900'],
  ]);
});
