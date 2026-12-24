// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// Stage 7: your own server (a server that speaks the OpenAI chat API). Its settings card, the
// labels its models carry, and everything that must not treat them as Ollama's.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import {
  chooseModel, isRemoteId, isServerId, modelDisplayName, modelLabel, modelTitle, modelsFromReply, ollamaStatus,
  remoteCodingNotice, statsLine,
} from '../js/chat/chatfmt.js';
import { groupModels, sourceName } from '../js/chat/modelpick.js';
import { summaryDestination } from '../js/chat/compactfmt.js';
import { suggestFit } from '../js/chat/fit.js';
import { startFitCheck } from '../js/chat/fitpicker.js';
import { sentView } from '../js/chat/sentfmt.js';
import {
  estimateBanner, estimateRows, estimateUsage, notFittingText, overflowLine, sendAnywayTitle,
} from '../js/chat/estimatefmt.js';
import { bannerText, contextDetails, lastReplyLabel } from '../js/chat/context.js';
import { modelRows } from '../js/settings/datafmt.js';
import { buildServerCard } from '../js/settings/servercard.js';
import { installDom } from './fixtures/dom.js';
import { FIELDS, cleanOptionInput, inputBounds, recLine, recommended, formatOption, sameAsRecommended, thinkingHelp } from '../js/settings/prefs.js';
import { contextInput, serverContextText, serverFactsText, serverFieldNote, serverStatus } from '../js/settings/serverfmt.js';
import { modelCatalogKey, settingsApi } from '../js/settings/store.js';
import { statusPanelLines } from '../js/statuschipfmt.js';

const HASH = '0123456789abcdef0123456789abcdef';
const HERE = `@server:${HASH}:/models/Sample-8B-Q4_K_M.gguf`;
const AWAY = `@remote-server:${HASH}:sample`;
const here = { name: HERE, display_name: 'Sample-8B-Q4_K_M', machine: 'http://127.0.0.1:8080', server: true };
const away = { name: AWAY, display_name: 'sample', machine: 'http://192.168.1.20:8080', server: true, remote: true };
const local = { name: 'qwen3:8b', machine: 'This computer' };

test('ids: a server on this PC is not another computer, one elsewhere is', () => {
  assert.deepEqual([HERE, AWAY, `@remote:${HASH}:m`, 'qwen3:8b', null].map(isServerId), [true, true, false, false, false]);
  assert.deepEqual([HERE, AWAY, `@remote:${HASH}:m`, 'qwen3:8b', null].map(isRemoteId), [false, true, true, false, false]);
  assert.equal(remoteCodingNotice(HERE), '');
  assert.match(remoteCodingNotice(AWAY), /full paths of the workspace folders/);
});

test('names: no address hash, no folders, no .gguf', () => {
  assert.equal(modelDisplayName(HERE), 'Sample-8B-Q4_K_M');
  assert.equal(modelDisplayName(`@server:${HASH}:C:\\models\\a b.GGUF`), 'a b');
  assert.equal(modelDisplayName(`@server:${HASH}:org/model`), 'org/model');
  assert.equal(modelDisplayName('hf.co/x/y.gguf'), 'hf.co/x/y.gguf', 'an Ollama name is left alone');
});

test('labels say the model is on your own server and where', () => {
  assert.equal(modelLabel(here, { compact: true }), 'Sample-8B-Q4_K_M · your server (http://127.0.0.1:8080)');
  assert.match(modelTitle(away), /your server \(http:\/\/192\.168\.1\.20:8080\)/);
  assert.equal(sourceName(here), 'Your server (127.0.0.1:8080)');
  assert.equal(sourceName(local), 'This computer');
  assert.deepEqual(groupModels([here, away, local]).map((g) => g.label),
    ['This computer', 'Your server (127.0.0.1:8080)', 'Your server (192.168.1.20:8080)']);
});

test('the fallback model: Ollama on this PC, then a server on this PC, never another computer', () => {
  assert.equal(chooseModel([away, here, local]), 'qwen3:8b');
  assert.equal(chooseModel([away, here]), HERE);
  assert.equal(chooseModel([away]), null);
});

test('the status line does not call a server’s models Ollama’s', () => {
  const only = ollamaStatus({ reachable: true, models: [here] });
  assert.equal(only.text, 'Your server · 1 model');
  const both = ollamaStatus({ reachable: true, version: '0.12.3', models: [local, here, away] });
  assert.equal(both.text, '3 models available');
  assert.match(both.title, /Your server offers 2 models\. Ollama 0\.12\.3 has 1 model\./);
  const down = ollamaStatus(modelsFromReply({ reachable: false, models: [], server_error: 'Your server did not answer.' }));
  assert.deepEqual([down.text, down.title], ['Your server unavailable', 'Your server did not answer.']);
  const running = { state: 'on' };
  assert.equal(statusPanelLines(running, null, both).modelsText, '1 model installed.');
  assert.equal(statusPanelLines(running, null, only).modelsText, '');
});

test('a summary by a server on this PC stays on this PC', () => {
  const catalog = { reachable: true, models: [here, away] };
  assert.deepEqual(summaryDestination(catalog, HERE), { label: 'your server on this computer', destination: 'local' });
  assert.equal(summaryDestination(catalog, AWAY).destination, 'http://192.168.1.20:8080');
  assert.equal(summaryDestination({ reachable: true, models: [] }, AWAY), null);
});

test('Fit to this PC says why it does not apply', () => {
  assert.match(suggestFit(here, {}, {}).reason, /Your own server decides/);
});

const record = (round) => ({
  api: 'openai', model: 'sample', destination: 'http://127.0.0.1:8080', delivery: 'answered',
  rounds: [{ finish: 'completed', delivery: 'answered', ...round }],
  estimate: { tokens: 900, effective: 4096, reserve: 512, source: 'setting' },
});

test('What was sent: the server, its address and the reused prompt tokens', () => {
  const view = sentView(record({ promptTokens: 1000, cachedTokens: 800, outputTokens: 20, ollamaTotalMs: 1500 }));
  const summary = Object.fromEntries(view.summary);
  assert.equal(summary.Server, 'Your own server, through the OpenAI chat API');
  assert.equal(summary['Sent to'], 'http://127.0.0.1:8080');
  const back = Object.fromEntries(view.rounds[0].cameBackCounts);
  assert.equal(back['Reused from the server’s cache'], '800 of 1,000 prompt tokens');
  assert.ok(view.rounds[0].timeline.some((t) => t.label === 'The server’s total'));
  const context = Object.fromEntries(view.estimate);
  assert.equal(context['Counted by your server'], '1,000 tokens');
  assert.match(context.Context, /the context length in Settings › Model/);
  assert.doesNotMatch(JSON.stringify(view), /Ollama/);
});

test('What was sent: nothing reused is a real zero; counts the server left out are unavailable', () => {
  const zero = Object.fromEntries(sentView(record({ promptTokens: 10, cachedTokens: 0, outputTokens: 1 })).rounds[0].cameBackCounts);
  assert.equal(zero['Reused from the server’s cache'], '0 of 10 prompt tokens');
  const none = Object.fromEntries(sentView(record({})).rounds[0].cameBackCounts);
  assert.match(none['Prompt tokens'], /^Unavailable/);
  assert.match(none['Output tokens'], /^Unavailable/);
  assert.equal('Reused from the server’s cache' in none, false);
});

test('What was sent: an Ollama record reads as before', () => {
  const view = sentView({ model: 'qwen3:8b', delivery: 'answered', rounds: [{ finish: 'completed', ollamaTotalMs: 5 }] });
  assert.equal(view.server, 'Ollama');
  assert.equal(Object.fromEntries(view.summary).Server, undefined);
  assert.deepEqual(view.rounds[0].cameBackCounts, []);
});

test('under a reply: missing counts and speed say unavailable, never 0', () => {
  const msg = { model: '/models/a.gguf', request: { api: 'openai' }, stats: { totalMs: 1000, outputTokens: null } };
  assert.equal(statsLine(msg).text, 'a · token counts unavailable · 1.0s'.replace('1.0s', statsLine({ stats: { totalMs: 1000 } }).text));
  assert.match(statsLine(msg).title, /did not report token counts/);
  const counted = statsLine({ ...msg, stats: { totalMs: 1000, outputTokens: 5 } }).text;
  assert.match(counted, /5 tokens/);
  assert.match(counted, /speed unavailable/);
  assert.doesNotMatch(statsLine({ model: 'qwen3:8b', stats: { totalMs: 1000 } }).text, /unavailable/);
});

test('the context meter names both context sources a server can have', () => {
  const rows = (source) => estimateRows(estimateUsage({ estimate: { tokens: 1, effective: 4096, source } }))[0][1];
  assert.match(rows('server'), /what your server reports/);
  assert.match(rows('setting'), /set in Settings › Model/);
  const [assumed] = estimateRows(estimateUsage({ estimate: { tokens: 1, effective: 4096, source: 'default' } }, { server: true }));
  assert.match(assumed[1], /assumed, because your server doesn’t report its own/);
  assert.match(contextDetails({ limit: 1, used: 1, pct: 1, source: 'server' }).rows[0][1], /reported by your server/);
});

test('a chat that does not fit: Ollama’s promise is never made for your own server', () => {
  const said = /[Yy]our server decides what happens; some cut the start of the chat\./;
  const promise = /nothing is (?:ever )?cut|Ollama/;
  const over = (server) => estimateBanner(estimateUsage(
    { estimate: { tokens: 5000, effective: 4096, level: 'over', source: 'default' } }, { server })).text;
  const texts = (server) => [over(server), sendAnywayTitle(server), notFittingText(server)];
  for (const text of texts(true)) {
    assert.match(text, said);
    assert.doesNotMatch(text, promise);
  }
  assert.match(over(true), /an assumed 4,096/);
  for (const text of texts(false)) {
    assert.match(text, /Ollama/);
    assert.doesNotMatch(text, said);
  }
  assert.match(bannerText({ pct: 80, source: 'server' }, true), /some cut the start of the chat/);
  assert.match(lastReplyLabel({ source: 'server' }, true), /from your server/);
  assert.match(overflowLine(null, true), /^Your server refused/);
  const sent = sentView({ model: 'm', api: 'openai', delivery: 'answered', rounds: [],
    estimate: { tokens: 1, effective: 4096, source: 'default' } });
  assert.match(sent.estimate.find(([label]) => label === 'Context')[1], /assumed; your server did not report/);
});

test('the meter asks which kind of server the chosen model is on', () => {
  const meter = readFileSync(new URL('../js/chat/meter.js', import.meta.url), 'utf8');
  assert.match(meter, /estimateUsage\(estimate\.reply, \{ server: isServerId\(state\.selectedModel\) \}\)/);
  assert.match(meter, /sendAnywayTitle\(isServerId\(state\.selectedModel\)\)/);
  assert.match(meter, /notFittingText\(isServerId\(state\.selectedModel\)\)/);
});

test('Usage names a server’s model without its id and does not call its requests Ollama’s', () => {
  const m = { model: HERE, replies: 2, requests: 3, counted: 2, input_unmeasured: 1 };
  assert.ok(!modelRows(m).some((row) => /Ollama/.test(row.join(' '))));
  assert.ok(modelRows(m).some(([label]) => label === 'Requests to your server'));
  const usage = readFileSync(new URL('../js/settings/usage.js', import.meta.url), 'utf8');
  assert.doesNotMatch(usage.replaceAll('modelDisplayName(m.model)', ''), /m\.model\b/, 'every name goes through modelDisplayName');
});

test('repetition penalty says TabbyAPI ignores it', () => {
  assert.match(serverFieldNote('repeat_penalty'), /TabbyAPI uses another name/);
  assert.equal(serverFieldNote('top_k'), '');
});

test('right after saving, the card waits for the new list instead of judging by the old one', async (t) => {
  t.after(installDom());
  const old = { reachable: true, models: [local] };
  let models = old;
  const settings = { current: {}, adopt(s) { this.current = s; },
    api: { saveCompatibleServer: async (c) => ({ compatibleServer: { ...c, approved: true, thisPc: true, contextLength: 4096 } }) } };
  const parent = document.createElement('div');
  const card = buildServerCard(parent, settings, { catalog: () => models });
  card.sync();
  const address = parent.querySelectorAll('input').find((i) => i.getAttribute('aria-label') === 'Server address');
  address.value = 'http://127.0.0.1:8080';
  address.dispatchEvent(new Event('input', { bubbles: true }));
  parent.querySelector('form').dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
  await new Promise((done) => setTimeout(done, 5));
  const status = () => parent.querySelector('[role="status"]').textContent;
  assert.match(status(), /Asking your server/);
  models = { reachable: true, models: [local, here] };
  card.sync();
  assert.match(status(), /Connected\. 1 model/);
});

test('generation settings: the server’s own defaults are not guessed, and can be put back', () => {
  const temperature = FIELDS.find((f) => f.key === 'temperature');
  const { rec, source } = recommended({ parameters: {} }, { server: true });
  assert.equal(rec.temperature, null);
  assert.equal(recLine(temperature, rec.temperature, source.temperature), 'Default: your server’s own setting');
  assert.equal(formatOption(null), '');
  const bounds = inputBounds(temperature, {});
  assert.equal(cleanOptionInput(temperature, '', null, bounds), null);
  assert.equal(cleanOptionInput(temperature, 'x', null, bounds), null);
  assert.equal(cleanOptionInput(temperature, '0.5', null, bounds), 0.5);
  assert.equal(cleanOptionInput(temperature, '0', null, bounds), 0);
  assert.equal(sameAsRecommended(null, null), true);
  assert.equal(sameAsRecommended(0, null), false, '0 is a value, not the default');
  assert.equal(recommended({ parameters: {} }).rec.temperature, 0.8, 'Ollama keeps its documented default');
});

test('the thinking switch says when a server does not support it', () => {
  assert.match(thinkingHelp(HERE, { thinking: false }, { server: true }), /^Unavailable: your server/);
  assert.match(thinkingHelp('m', { thinking: false }), /no thinking mode/);
});

test('the context length: default when empty, whole numbers in range', () => {
  assert.deepEqual(contextInput(''), { value: null, problem: null });
  assert.deepEqual(contextInput('4096'), { value: null, problem: null }, 'the default is not stored');
  assert.deepEqual(contextInput(' 8192 '), { value: 8192, problem: null });
  assert.deepEqual(contextInput('4096', 8192), { value: 4096, problem: null });
  for (const bad of ['511', '1048577', '8192.5', 'many', '-1']) {
    assert.match(contextInput(bad).problem, /between 512 and 1,048,576/, bad);
  }
});

test('the settings card says how the connection went', () => {
  const config = { address: 'http://127.0.0.1:8080', approved: true };
  assert.equal(serverStatus(null, null), null, 'off: nothing to say');
  assert.match(serverStatus({ ...config, approved: false }, null).text, /needs confirming/);
  assert.match(serverStatus(config, { reachable: null }).text, /Asking your server/);
  const key = 'Your server needs a key, which is not supported yet.';
  assert.deepEqual(serverStatus(config, { reachable: true, models: [local], serverError: key }), { text: key, level: 'error' });
  assert.match(serverStatus(config, { reachable: true, models: [local] }).text, /lists no models/);
  assert.equal(serverStatus(config, { reachable: true, models: [local, here] }).text, 'Connected. 1 model to choose from.');
});

test('Generation says where the context comes from', () => {
  assert.match(serverContextText({ configuredContext: 8192 }, null), /^8,192 tokens, as your server reports it/);
  assert.match(serverContextText({}, { contextLength: 16384 }), /^16,384 tokens, from Settings › Model/);
  assert.match(serverContextText({}, null), /^4,096 tokens, assumed: your server doesn’t report its own/);
  assert.match(serverFactsText({ parameterSize: '8.2B', maxContext: 40960 }), /^8\.2B parameters · trained for up to 40,960 tokens\. There is no memory estimate/);
  assert.match(serverFactsText({}), /^There is no memory estimate/);
});

test('a new server refreshes the model list; its context length alone does not', () => {
  const key = (server) => modelCatalogKey({ compatibleServer: server });
  assert.notEqual(key(null), key({ address: 'http://127.0.0.1:8080' }));
  assert.equal(key({ address: 'http://a', contextLength: 1 }), key({ address: 'http://a', contextLength: 2 }));
});

test('the card saves through its own command', async () => {
  const calls = [];
  const api = settingsApi({ core: { invoke: (cmd, args) => { calls.push([cmd, args]); return Promise.resolve(null); } } });
  await api.saveCompatibleServer({ address: 'http://127.0.0.1:8080', contextLength: null });
  await api.saveCompatibleServer(null);
  assert.deepEqual(calls, [
    ['compatible_server_save', { config: { address: 'http://127.0.0.1:8080', contextLength: null } }],
    ['compatible_server_save', { config: null }],
  ]);
});

test('the picker gives a fit verdict for a model in Ollama here, and none for a connected one', async () => {
  const GiB = 2 ** 30;
  let redrawn;
  const drawn = new Promise((resolve) => { redrawn = resolve; });
  const fit = startFitCheck({
    invoke: async () => ({ memory_total_bytes: 32 * GiB, memory_used_bytes: 8 * GiB,
      gpu: { state: 'running', count: 1, memory_total_bytes: 12 * GiB, memory_used_bytes: GiB } }),
    api: { localAiStatus: async () => ({}), loaded: async () => [], details: async () => ({}) },
    details: new Map(),
    onChange: () => redrawn(),
  });
  fit.refresh([]);
  await drawn;
  assert.ok(fit.fitFor({ ...local, size_bytes: 5 * GiB }, {}));
  for (const model of [here, away, { name: `@remote:${HASH}:m` }]) {
    assert.equal(fit.fitFor({ ...model, size_bytes: 5 * GiB }, {}), null);
  }
});
