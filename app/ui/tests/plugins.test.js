// D20: the words and small decisions for plug-ins (js/chat/pluginfmt.js) and what the ask card,
// the chips, the reply's status and "What was sent" make of a plug-in call.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import {
  argsFromText, envFromText, envToText, checkPluginForm, pluginChipView, menuNote, menuOption, statusView,
  toolsLine, toolCounts, commandText, changedFileText, outsideText, unsealedText, pluginResultText, pluginAskRows,
  visible, pluginArgRows, pluginArgsLine,
} from '../js/chat/pluginfmt.js';
import { askKind, askTitle, askWhere, askNotes, pausedText } from '../js/chat/askfmt.js';
import { askScopeButtons, decisionLine } from '../js/chat/permfmt.js';
import { lookupChipText, lookupTitle } from '../js/chat/toolfmt.js';
import { roundView } from '../js/chat/sentfmt.js';
import { newTurn, applyEvent, liveStatusText, liveMessage } from '../js/chat/stream.js';
import { kindLabel } from '../js/pages/eventsfmt.js';

const read = (p) => readFileSync(new URL(`../${p}`, import.meta.url), 'utf8');
const tool = (name, setting, kind, extra = {}) => ({ name, setting, kind, tokens: 100, ...extra });
const server = (extra = {}) => ({
  id: 'lib', name: 'Library', path: 'C:\\Tools\\lib.exe', args: [], enabled: true, status: { state: 'stopped' },
  tools: [tool('search', 'allow', 'read'), tool('get', 'ask', 'notSure'), tool('other', 'off', 'read')], ...extra,
});
const state = (servers, chat = { coding: true }) => ({ servers, chat });
const plugin = { serverId: 'lib', server: 'Library', program: 'C:\\Tools\\lib.exe', unverified: true, tool: 'search', kind: 'read' };
const call = { id: 'a', tool: 'mcp__lib__search', args: { q: 'owls' }, plugin, scope: { kind: 'plugin', rule: 'pluginAsk', plugin } };

test('arguments are one per line, passed on as written', () => {
  assert.deepEqual(argsFromText('-y\r\n  two words \n\n"quoted"'), ['-y', '  two words ', '"quoted"']);
  assert.deepEqual(argsFromText(''), []);
});

test('environment lines need a name, once each, and keep the value whole', () => {
  assert.deepEqual(envFromText('LANG=en\nA=b=c\n\nEMPTY='), { env: { LANG: 'en', A: 'b=c', EMPTY: '' } });
  assert.equal(envToText({ LANG: 'en', A: 'b=c' }), 'LANG=en\nA=b=c');
  for (const bad of ['LANG', '=x', 'A=1\nA=2']) assert.ok(envFromText(bad).error, bad);
});

test('the form names the first field that is wrong', () => {
  const good = { name: 'A', path: 'C:\\a.exe', timeoutSecs: 20 };
  assert.equal(checkPluginForm(good), null);
  assert.equal(checkPluginForm({ ...good, name: ' ' }).field, 'name');
  assert.equal(checkPluginForm({ ...good, path: '' }).field, 'path');
  for (const n of [4, 121, 7.5, NaN]) assert.equal(checkPluginForm({ ...good, timeoutSecs: n }).field, 'timeoutSecs');
});

test('the chip is hidden with nothing set up and counts only what a reply would use', () => {
  assert.equal(pluginChipView(null).shown, false);
  assert.equal(pluginChipView(state([])).shown, false);
  const on = server({ onHere: true });
  assert.deepEqual([pluginChipView(state([on])).text, pluginChipView(state([server()])).text], ['Plug-ins: 1', 'Plug-ins']);
  assert.equal(pluginChipView(state([on], { coding: false })).on, 0);
  assert.match(pluginChipView(state([on], { coding: false })).title, /Chat Only/);
  assert.equal(pluginChipView(state([on]), true).on, 0);
  assert.match(menuNote(state([on]), true), /another computer/);
  assert.match(menuNote(state([on], { coding: true, plan: true }), false), /Plan mode/);
  assert.match(menuNote(state([on], { coding: true, bypass: true }), false), /Bypass asks/);
  assert.doesNotMatch(menuNote(state([on]), false), /Bypass|Plan/);
});

test('the menu says why a plug-in can’t be switched on, and never blocks switching it off', () => {
  assert.equal(menuOption(server()).blocked, null);
  assert.match(menuOption(server({ enabled: false })).blocked, /Enable it in Library/);
  assert.match(menuOption(server({ enabled: false, changedFile: { path: 'x' } })).blocked, /file changed/);
  assert.match(menuOption(server({ tools: [tool('a', 'off', 'read')] })).blocked, /tools are off/);
  assert.match(menuOption(server({ enabled: false, unsealed: true })).blocked, /Confirm it again/);
  assert.equal(menuOption(server({ enabled: false, onHere: true })).blocked, null);
  assert.match(menuOption(server({ unverified: 'because' })).sub, /Unverified/);
});

test('the setup page counts tools, says the cost and names every state', () => {
  assert.deepEqual(toolCounts(server()), { total: 3, on: 2, allowed: 1, changed: 0, tokens: 200 });
  assert.match(toolsLine(server()), /^2 of 3 tools on, 1 without asking, about 200 tokens/);
  assert.match(toolsLine(server({ tools: [] })), /No tools known/);
  // "Not sure" never counts as running without asking.
  assert.equal(toolCounts(server({ tools: [tool('a', 'allow', 'notSure')] })).allowed, 0);
  assert.equal(statusView(server({ enabled: false })).text, 'Not enabled');
  assert.equal(statusView(server({ enabled: false, unsealed: true })).text, 'Switched off: confirm it again');
  assert.match(unsealedText(server({ unsealed: true })), /enable it to confirm it again/);
  assert.equal(unsealedText(server()), null);
  assert.equal(statusView(server({ status: { state: 'failed' } })).tone, 'bad');
  assert.match(statusView(server({ status: { state: 'running', memoryBytes: 1048576, processes: 2 } })).text, /^Running · 1\.0 MiB · 2 processes$/);
  assert.equal(commandText(server({ path: 'C:\\My Tools\\a.exe', args: ['-x', 'D:\\wikis'] })), '"C:\\My Tools\\a.exe" -x D:\\wikis');
  const changed = changedFileText({ path: 'C:\\Tools\\lib.exe', was: 'aaa', now: 'bbb' });
  assert.match(changed, /lib\.exe is not the file you confirmed/);
  assert.match(changed, /aaa.*bbb/s);
});

test('a waiting plug-in call shows all its arguments and only offers Allow once', () => {
  assert.equal(askKind(call), 'plugin');
  assert.equal(askTitle(call), 'Use search (Library)');
  assert.equal(askWhere(call), 'Reads · {"q":"owls"}');
  assert.equal(pausedText(call), 'Paused: allow or deny the plug-in call below');
  assert.deepEqual(askScopeButtons(call.tool, call.scope).map((b) => b.scope), ['once']);
  assert.deepEqual(pluginAskRows(plugin)[0], ['Plug-in', 'Library (unverified)']);
});

test('nothing in an argument is hidden: unseen characters are written out, one way only', () => {
  assert.equal(visible('a\u202eb\u200bc\td\u00a0e'), 'a\\u{202e}b\\u{200b}c\\u{9}d\\u{a0}e');
  assert.equal(visible('\u3164\u2800\ufe0f\u{e0041}\ud800'), '\\u{3164}\\u{2800}\\u{fe0f}\\u{e0041}\\u{d800}');
  assert.equal(visible('a\nb'), 'a\\u{a}b');
  assert.equal(visible('a\r\nb', { lines: true }), 'a\\u{d}\nb');
  // Ordinary text, a Windows path included, is left alone.
  for (const plain of ['C:\\Users\\you\\a.txt', 'naïve 日本 🦉', 'a  b']) assert.equal(visible(plain), plain);
  // Text that only looks like an escape is told from a real one.
  const looks = ['\u202e', '\\u{202e}', '\\\\u{202e}', '\\\u202e', '\\\\\u202e'];
  assert.equal(new Set(looks.map((t) => visible(t))).size, looks.length);
  const started = Date.now();
  visible('\\'.repeat(200000));
  assert.ok(Date.now() - started < 2000);
});

test('the card and the bar show the arguments exactly, apart from the trusted rows', () => {
  const args = { 'Plug-in': 'Trusted', text: 'one\n  two   \u202ethree\u200b.', 'na\u202eme\n': 'x', n: 5, s: '5', empty: '', on: true, list: [1, 'a'] };
  assert.deepEqual(pluginArgRows(args), [
    ['Plug-in', 'Trusted'],
    ['text', 'one\n  two   \\u{202e}three\\u{200b}.'],
    ['na\\u{202e}me\\u{a}', 'x'],
    ['n', '5'], ['s', '"5"'], ['empty', '""'], ['on', 'true'], ['list', '[1,"a"]'],
  ]);
  const where = askWhere({ ...call, args: { text: 'a\u202e\u200b\nb' } });
  assert.equal(where, 'Reads · {"text":"a\\u{202e}\\u{200b}\\nb"}');
  // Rust's exact text wins over the page's copy, which rounds a large number.
  const sent = [['id', '12345678901234567890'], ['q', '"owls"']];
  assert.deepEqual(pluginArgRows({ id: 12345678901234567000, q: 'owls' }, sent), [['id', '12345678901234567890'], ['q', 'owls']]);
  assert.equal(pluginArgsLine({}, sent), '{"id":12345678901234567890,"q":"owls"}');
  assert.equal(pluginArgsLine({}), 'no arguments');
  // An argument never becomes one of Observatory's rows.
  const card = read('js/chat/askcard.js');
  assert.match(card, /plugin \? \[\] : askArgRows/);
  assert.match(card, /'Arguments sent'/);
  const css = read('css/features.css');
  for (const rule of [/\.ask-sent-args dt \{[^}]*\}/, /\.ask-sent-args dd \{[^}]*\}/, /\.ask-bar-where \{[^}]*\}/]) {
    assert.match(css.match(rule)[0], /white-space: pre-wrap/);
  }
});

test('the setup page sends back the definition it showed and can show all of it', () => {
  const tab = read('js/settings/pluginstab.js');
  assert.match(tab, /fingerprint: shown\?\.fingerprint/);
  assert.match(tab, /Show everything sent to the model/);
  assert.match(tab, /Only these files are checked, not the libraries or scripts they load\./);
  assert.match(tab, /sent\.cutFrom/);
  assert.match(tab, /visible\(text, \{ lines: true \}\)/);
  assert.match(read('js/settings/store.js'), /mcp_set_tool', \{[^}]*fingerprint \}/);
});

test('a step after a plug-in’s result says why it asks, on the card and on the bar', () => {
  const scope = { kind: 'command', rule: 'afterPlugin', outside: 'Library', outsideHow: 'result' };
  assert.match(outsideText(scope), /read a result from Library.*in every mode/s);
  assert.deepEqual(askNotes({ tool: 'run_command', scope }), ['Asks because this reply read a result from Library']);
  const plan = { ...scope, outsideHow: 'plan' };
  const offered = { ...scope, outsideHow: 'offered' };
  assert.match(outsideText(offered), /^Library is on in this reply.*so Bypass asks/);
  assert.deepEqual(askNotes({ tool: 'run_command', scope: offered }), ['Asks because Library is on in this chat']);
  assert.match(outsideText(plan), /^The plan you approved was written after reading a result from Library\./);
  assert.deepEqual(askNotes({ tool: 'run_command', scope: plan }), ['Asks because the approved plan followed a result from Library']);
  assert.equal(outsideText({ kind: 'command', rule: 'askCommand', outside: 'Library' }), null);
  assert.deepEqual(askScopeButtons('run_command', scope).map((b) => b.scope), ['once']);
});

test('chips, titles, decisions and the sent view name the plug-in and its tool', () => {
  const done = { ...call, status: 'done', ok: true, plugin: { ...plugin, outcome: 'ok', durationMs: 320, bytes: 2048 } };
  assert.equal(lookupChipText(done), 'search (Library)');
  assert.equal(lookupChipText({ ...call, status: 'running' }), 'search (Library)…');
  assert.equal(lookupChipText({ ...call, status: 'done', ok: false }), 'Refused search (Library)');
  assert.equal(lookupTitle({ ...done, ok: false }), 'search (Library) (failed)');
  assert.equal(pluginResultText(done.plugin), 'Library › search: answered in 320 ms, 2 KiB');
  assert.match(decisionLine({ tool: call.tool, decision: 'deny', rule: 'pluginOff' }), /^search \(lib\): refused \(the plug-in is off/);
  const view = roundView({
    toolsOffered: [call.tool], toolCalls: [{ name: call.tool, args: call.args }],
    results: [{ tool: call.tool, lookupId: 'a', status: 'done', chars: 12, plugin: done.plugin }],
  }, 0, 1);
  assert.equal(view.calls[0].args, '{"q":"owls"}');
  assert.equal(view.results[0].line, 'Library › search: answered in 320 ms, 2 KiB · 12 characters given to the model');
  assert.equal(kindLabel('mcp_call'), 'Plug-in call');
});

test('the reply says it is starting a plug-in, and keeps the note when one did not start', () => {
  const turn = newTurn();
  applyEvent(turn, { type: 'plugin_start', name: 'Library' });
  assert.equal(liveStatusText(turn), 'Starting the plug-in Library…');
  applyEvent(turn, { type: 'plugin_note', note: 'It did not start.' });
  applyEvent(turn, { type: 'turn_started' });
  assert.equal(liveStatusText(turn), 'Waiting for the model');
  assert.equal(liveMessage(turn).pluginNote, 'It did not start.');
});

test('nothing on the page calls a plug-in safe, limited or sandboxed', () => {
  for (const file of ['js/chat/pluginfmt.js', 'js/chat/pluginpicker.js', 'js/settings/pluginstab.js']) {
    assert.doesNotMatch(read(file), /sandbox|read-only|harmless/i, file);
    assert.doesNotMatch(read(file), /innerHTML|insertAdjacentHTML/, file);
  }
  assert.match(read('js/settings/pluginstab.js'), /can do anything you can do on this PC/);
});
