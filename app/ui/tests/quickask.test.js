// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// S18a: the quick ask box, its settings, the tray setting and the first-close question. The real
// window, shortcut and tray icon can't be tried here (docs/architecture/2026-12-24-quick-ask-and-tray.md
// has the list to go through by hand).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { join } from 'node:path';
import { installDom, FakeElement, settle, buttonNamed } from './fixtures/dom.js';
import {
  localDay, pickModel, gameNote, waitText, keyHints, keyAction, startsAfresh, endText, KEEP_MS,
} from '../js/quickaskfmt.js';
import { startQuickAsk, SHOWN_EVENT } from '../js/quickask.js';
import { newTurn, applyEvent } from '../js/chat/stream.js';
import { pressed, shortcutState, canRetry, startNotice } from '../js/settings/quicktrayfmt.js';
import { buildQuickAskCard } from '../js/settings/quickaskcard.js';
import { buildTrayCard } from '../js/settings/traycard.js';
import { startQuickTray } from '../js/quicktray.js';
import { cancelAnnouncements } from '../js/announce.js';
import { startCloseGuard, setLeaveGuard } from '../js/leaveguard.js';
import { summaryRows } from '../js/chat/sentfmt.js';
import { viewFrom } from '../js/chat/view.js';
import { quickStart, rangeChoices, defaultRange, rangeProblem } from '../js/chat/compactfmt.js';

const ui = fileURLToPath(new URL('..', import.meta.url));
const read = (p) => readFileSync(join(ui, p), 'utf8');
const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const event = (type, props) => Object.assign(new Event(type, { cancelable: true, bubbles: true }), props);

// ---- words and rules -------------------------------------------------------------------------

test('the day is this PC’s own date', () => {
  assert.equal(localDay(new Date(2026, 11, 24, 23, 59)), '2026-12-24');
  assert.equal(localDay(new Date(2027, 0, 5, 0, 1)), '2027-01-05');
});

test('a model picked in the box stays while it is offered', () => {
  const offer = { models: [{ name: 'a' }, { name: 'b' }], model: 'a' };
  assert.equal(pickModel(offer, null), 'a');
  assert.equal(pickModel(offer, 'b'), 'b');
  assert.equal(pickModel(offer, 'gone'), 'a');
  assert.equal(pickModel({ models: [], model: null }, 'b'), '');
  assert.equal(pickModel(null, null), '');
});

test('during a game the box says that the question waits', () => {
  assert.equal(gameNote({ status: 'ready' }), '');
  assert.equal(gameNote(null), '');
  assert.match(gameNote({ status: 'unloaded' }), /models are unloaded\. Your question is saved/);
  // Models may stay loaded ("Unload models in Game mode" is off, or it failed): never say otherwise.
  for (const status of ['active', 'unload_failed']) assert.doesNotMatch(gameNote({ status }), /unloaded/);
  const turn = newTurn();
  applyEvent(turn, { type: 'game_pause', paused: true });
  assert.match(waitText(turn), /Waiting for the game to end/);
  assert.equal(waitText(turn, { stopping: true }), 'Stopping…');
  applyEvent(turn, { type: 'game_pause', paused: false });
  assert.equal(waitText(turn), 'Waiting for the model');
  applyEvent(turn, { type: 'reasoning_delta', text: 'hm' });
  assert.equal(waitText(turn), 'Thinking');
});

test('Enter asks, Esc hides, Ctrl+N starts afresh, and composing text does nothing', () => {
  const key = (k, extra = {}) => ({ key: k, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...extra });
  assert.equal(keyAction(key('Enter')), 'send');
  assert.equal(keyAction(key('Enter', { shiftKey: true })), null);
  assert.equal(keyAction(key('Enter'), { inInput: false }), null, 'Enter on a button is the button’s');
  assert.equal(keyAction(key('Enter'), { sendKey: 'ctrl-enter' }), null);
  assert.equal(keyAction(key('Enter', { ctrlKey: true }), { sendKey: 'ctrl-enter' }), 'send');
  assert.equal(keyAction(key('Escape'), { inInput: false }), 'hide');
  assert.equal(keyAction(key('n', { ctrlKey: true })), 'new');
  assert.equal(keyAction(key('n')), null);
  for (const k of ['Enter', 'Escape']) assert.equal(keyAction(key(k, { isComposing: true })), null);
  assert.deepEqual(keyHints({ sendKey: 'ctrl-enter' })[0], ['Ctrl+Enter', 'asks']);
  assert.match(keyHints({ running: true })[0][1], /the answer goes on/);
});

test('shown again, only an answer seen a while ago makes way for a new question', () => {
  const now = 1_000_000;
  const old = { running: false, finishedAt: now - KEEP_MS - 5000, leftAt: now - KEEP_MS - 1, now };
  assert.equal(startsAfresh(old), true);
  assert.equal(startsAfresh({ ...old, running: true }), false);
  assert.equal(startsAfresh({ ...old, leftAt: now - 1000 }), false, 'just left: a follow-up is likely');
  assert.equal(startsAfresh({ ...old, finishedAt: old.leftAt + 1 }), false, 'finished unseen');
  assert.equal(startsAfresh({ ...old, finishedAt: 0 }), false);
});

test('how an answer ended is said when it is not complete', () => {
  const ended = (...events) => events.reduce((t, e) => { applyEvent(t, e); return t; }, newTurn());
  const saved = (message) => ({ type: 'saved', message });
  assert.equal(endText(ended(saved({ content: 'Yes.' }))), '');
  assert.equal(endText(ended(saved({ content: 'Ye', stopped: true }))), 'Stopped.');
  assert.match(endText(ended(saved({ content: '', stopped: true }))), /before it wrote anything/);
  assert.equal(endText(ended(saved({ content: '', error: 'Ollama stopped.' }))), 'Ollama stopped.');
  assert.match(endText(ended(saved({ content: '' }))), /no answer/);
  assert.match(endText(ended({ type: 'save_failed', reason: 'The disk is full.' })), /Not saved: The disk is full/);
});

test('a quick ask leaves out what came before it, and the main window says so', () => {
  const m = (id, role, quickAsk) => ({ id, role, content: id, ...(quickAsk ? { quickAsk } : {}) });
  const messages = [m('1', 'user', true), m('2', 'assistant'), m('3', 'user', true), m('4', 'assistant'), m('5', 'user'), m('6', 'assistant')];
  assert.equal(quickStart(messages), 2);
  assert.equal(quickStart([m('1', 'user'), m('2', 'assistant')]), 0);
  assert.deepEqual(rangeChoices(messages, []).starts.map((c) => c.id), ['3', '5']);
  assert.deepEqual(defaultRange(messages, []), { first: 2, last: 3 });
  const problem = rangeProblem(messages, [], 0, 1);
  assert.match(problem, /before a quick ask/);
  assert.equal(rangeProblem(messages, [], 2, 3), null);
  // The core refuses the same range in the same words.
  assert.ok(readFileSync(join(ui, '..', 'src-tauri', 'src', 'chat', 'context.rs'), 'utf8').replace(/\\\n\s*/g, '').includes(problem));
  const rows = summaryRows({ model: 'a', rounds: [], historyChoice: { choice: 'quick', withheld: 4 } });
  assert.match(rows.find(([k]) => k === 'Earlier messages')[1], /4 not sent: each quick ask starts fresh/);
});

// ---- the box ---------------------------------------------------------------------------------

/** The box's page from quick.html's ids, and a core that records what it is asked. */
function openBox(answers = {}) {
  const undo = installDom();
  const beforeOption = globalThis.Option;
  globalThis.Option = class { constructor(text, value) { return Object.assign(new FakeElement('option'), { text, value }); } };
  const html = read('quick.html');
  const nodes = {};
  const box = Object.assign(new FakeElement('main'), { id: 'quick' });
  document.body.append(box);
  for (const [, tag, id] of html.matchAll(/<(\w+)[^>]*\sid="(quick-[\w-]+)"/g)) {
    nodes[id] = Object.assign(new FakeElement(tag), { id, offsetHeight: 40, scrollTop: 0, clientHeight: 100 });
    nodes[id].hidden = new RegExp(`id="${id}"[^>]*\\shidden`).test(html);
    box.append(nodes[id]);
  }
  nodes['quick-note'].append(new FakeElement('span'));
  document.documentElement = new FakeElement('html');
  const calls = [];
  const listeners = {};
  const state = { models: [{ name: 'qwen3:8b', label: 'qwen3:8b' }], model: 'qwen3:8b', error: null, gameMode: { status: 'ready' } };
  const tauri = {
    core: {
      Channel: class { },
      invoke: async (cmd, args) => {
        calls.push([cmd, args]);
        if (answers[cmd]) return answers[cmd](args);
        return cmd === 'quick_ask_state' ? state : cmd === 'quick_ask_send' ? { chat: { id: 'c1' } } : null;
      },
    },
    event: { listen: async (name, fn) => { listeners[name] = fn; } },
  };
  const app = startQuickAsk(tauri);
  return {
    app, nodes, calls, listeners,
    of: (cmd) => calls.filter(([c]) => c === cmd).map(([, a]) => a),
    async ask(text) {
      nodes['quick-input'].value = text;
      nodes['quick-form'].dispatchEvent(event('submit'));
      await settle();
      return this.of('quick_ask_send').at(-1)?.onEvent.onmessage;
    },
    key: (k, extra = {}) => document.dispatchEvent(event('keydown', { key: k, ...extra })),
    async close() {
      await wait(60); // a drawing that is still due
      cancelAnnouncements();
      undo();
      globalThis.Option = beforeOption;
    },
  };
}

test('a question streams, a follow-up continues its chat, and a new question does not', async () => {
  const box = openBox();
  try {
    await settle();
    let answer = await box.ask('  What is a crate?  ');
    const first = box.of('quick_ask_send')[0];
    assert.equal(first.content, 'What is a crate?');
    assert.equal(first.model, 'qwen3:8b');
    assert.equal(first.day, localDay());
    assert.equal(first.followUp, null);
    assert.equal(box.nodes['quick-input'].value, '');
    await wait(50);
    assert.equal(box.nodes['quick-stop'].hidden, false);
    assert.equal(box.nodes['quick-send'].hidden, true);
    assert.equal(box.nodes['quick-actions'].hidden, true);

    // A second Enter while it is written sends nothing.
    box.nodes['quick-input'].value = 'And a module?';
    await box.app.send();
    assert.equal(box.of('quick_ask_send').length, 1);

    answer({ type: 'start', chat: { id: 'c1' } });
    answer({ type: 'text_delta', text: 'A **crate** is' });
    await wait(50);
    assert.match(box.nodes['quick-exchanges'].textContent, /What is a crate\?.*A crate is/);
    assert.equal(box.nodes['quick-exchanges'].querySelectorAll('strong').length, 1, 'Markdown');
    answer({ type: 'saved', message: { content: 'A **crate** is a package.' } });
    await wait(50);
    assert.match(box.nodes['quick-exchanges'].textContent, /a package\./);
    assert.equal(box.nodes['quick-actions'].hidden, false);
    assert.equal(box.nodes['quick-stop'].hidden, true);

    answer = await box.ask('And a module?');
    assert.equal(box.of('quick_ask_send')[1].followUp, 'c1');
    box.app.fresh();
    assert.equal(box.nodes['quick-exchanges'].children.length, 2, 'a running answer is not thrown away');
    answer({ type: 'saved', message: { content: 'A part of it.' } });
    box.nodes['quick-open'].click();
    assert.deepEqual(box.of('quick_ask_open_chat'), [{ chatId: 'c1' }]);

    box.nodes['quick-input'].value = 'typed already';
    box.key('n', { ctrlKey: true });
    assert.equal(box.nodes['quick-exchanges'].children.length, 0);
    assert.equal(box.nodes['quick-input'].value, 'typed already');
    await box.ask('Something else');
    assert.equal(box.of('quick_ask_send')[2].followUp, null);
  } finally { await box.close(); }
});

test('Esc hides the box while an answer is written, and Stop stops only that chat', async () => {
  const box = openBox({ quick_ask_stop: () => true });
  try {
    await settle();
    const answer = await box.ask('Tell me a long story');
    answer({ type: 'start', chat: { id: 'c1' } });
    box.key('Escape');
    assert.equal(box.of('quick_ask_hide').length, 1);
    assert.equal(box.of('quick_ask_stop').length, 0, 'the answer goes on');
    await wait(50);
    box.nodes['quick-stop'].click();
    assert.deepEqual(box.of('quick_ask_stop'), [{ chatId: 'c1' }]);
    // Shown again: the running answer is still there, and the state is asked for again.
    const asked = box.of('quick_ask_state').length;
    box.listeners[SHOWN_EVENT]();
    await settle();
    assert.equal(box.of('quick_ask_state').length, asked + 1);
    assert.equal(box.nodes['quick-exchanges'].children.length, 1);
    answer({ type: 'saved', message: { content: 'Once', stopped: true } });
    await wait(50);
    assert.match(box.nodes['quick-exchanges'].textContent, /Stopped\./);
  } finally { await box.close(); }
});

test('a refused question goes back into the box with the reason', async () => {
  const box = openBox({ quick_ask_send: () => { throw 'A reply is still being written.'; } });
  try {
    await settle();
    await box.ask('Now?');
    await wait(50);
    assert.equal(box.nodes['quick-input'].value, 'Now?');
    assert.equal(box.nodes['quick-exchanges'].children.length, 0);
    assert.equal(box.nodes['quick-note'].hidden, false);
    assert.match(box.nodes['quick-note'].textContent, /still being written/);
    assert.equal(box.nodes['quick-send'].hidden, false);
  } finally { await box.close(); }
});

test('without a model it says why, sends nothing and can look again', async () => {
  let up = false;
  const box = openBox({
    quick_ask_state: () => (up ? { models: [{ name: 'm', label: 'm' }], model: 'm', error: null } : { models: [], model: null, error: 'Ollama isn’t running.' }),
  });
  try {
    await box.ask('Hello?'); // Enter before the models were known
    await wait(50);
    assert.equal(box.of('quick_ask_send').length, 0);
    assert.equal(box.nodes['quick-input'].value, 'Hello?');
    assert.match(box.nodes['quick-note'].textContent, /isn’t running/);
    assert.equal(box.nodes['quick-retry'].hidden, false);
    up = true;
    box.nodes['quick-retry'].click();
    await wait(50);
    assert.equal(box.nodes['quick-note'].hidden, true);
    await box.ask('Hello?');
    assert.equal(box.of('quick_ask_send').length, 1);
  } finally { await box.close(); }
});

test('the box calls only what its capability grants, and its page has no inline code', () => {
  const caps = JSON.parse(readFileSync(join(ui, '..', 'src-tauri', 'capabilities', 'quick-ask.json'), 'utf8'));
  const granted = caps.permissions.filter((p) => p.startsWith('allow-')).map((p) => p.slice(6).replaceAll('-', '_'));
  const called = [...read('js/quickask.js').matchAll(/invoke\(\s*'([a-z_]+)'/g)].map((m) => m[1]);
  assert.ok(called.length >= 7);
  for (const name of called) assert.ok(granted.includes(name), name);
  const html = read('quick.html');
  assert.doesNotMatch(html, /\sstyle=|\son\w+=|<script(?![^>]*\ssrc=)/);
  assert.doesNotMatch(read('js/quickask.js'), /requestAnimationFrame\(/, 'frames stop in a hidden window');
});

// ---- settings --------------------------------------------------------------------------------

test('a key press spells a shortcut', () => {
  const press = (key, code, held = '', keyCode = 0) => pressed({
    key, code, keyCode, ctrlKey: held.includes('c'), altKey: held.includes('a'), shiftKey: held.includes('s'), metaKey: held.includes('m'),
  });
  assert.deepEqual(press(' ', 'Space', 'ca'), { text: 'Ctrl+Alt+Space', done: true });
  assert.deepEqual(press('Control', 'ControlLeft', 'c'), { text: 'Ctrl+…', done: false });
  assert.equal(press('@', 'KeyQ', 'ca', 81).text, 'Ctrl+Alt+Q', 'AltGr’s character is not the key');
  assert.equal(press('a', 'KeyQ', 'cs', 65).text, 'Ctrl+Shift+A', 'the key as the keyboard layout has it');
  assert.equal(press('F9', 'F9', 'c', 120).text, 'Ctrl+F9');
  assert.equal(press('ArrowUp', 'ArrowUp', 'ca', 38).text, 'Ctrl+Alt+Up');
  assert.equal(press('e', 'KeyE', 'm', 69).text, 'Win+E', 'the core says why not');
  assert.equal(press('Enter', 'Enter', 'ca', 13), null);
});

const quickState = (extra = {}) => ({
  on: true, shortcut: 'Ctrl+Alt+Space', defaultShortcut: 'Ctrl+Alt+Space', registered: true, problem: null, unsupported: null, note: null, ...extra,
});

test('what Settings says about the shortcut', () => {
  assert.equal(shortcutState(quickState()).text, '');
  assert.match(shortcutState(quickState({ shortcut: '' })).text, /No shortcut/);
  const taken = quickState({ registered: false, problem: 'Another program already uses Ctrl+Alt+Space.' });
  assert.equal(shortcutState(taken).kind, 'error');
  assert.ok(canRetry(taken));
  assert.match(startNotice(taken), /Another program already uses.*Settings › General/);
  assert.equal(startNotice(quickState()), '');
  assert.equal(startNotice({ ...taken, on: false }), '');
  assert.match(shortcutState(quickState({ unsupported: 'Wayland…', problem: 'x' })).text, /Wayland/);
  assert.equal(shortcutState(quickState({ note: 'types a character' })).kind, 'warn');
});

test('the Quick ask card turns it on, takes a new shortcut, and keeps the old one when it is refused', async () => {
  const undo = installDom();
  try {
    let q = quickState({ on: false, registered: false });
    const calls = [];
    const api = {
      quickAskSettings: async () => q,
      quickAskSet: async (on) => { calls.push(['set', on]); q = { ...q, on, registered: on }; return q; },
      quickAskShortcut: async (shortcut) => {
        calls.push(['shortcut', shortcut]);
        if (shortcut === 'Ctrl+Alt+T') throw 'Another program already uses Ctrl+Alt+T.';
        q = { ...q, shortcut };
        return q;
      },
    };
    const card = buildQuickAskCard(document.body, api);
    const toggleInput = document.body.querySelector('input');
    assert.equal(toggleInput.disabled, true, 'nothing to change before the state is known');
    await card.refresh();
    assert.equal(toggleInput.checked, false);
    toggleInput.checked = true;
    toggleInput.dispatchEvent(event('change'));
    await settle();
    assert.deepEqual(calls, [['set', true]]);

    const pick = buttonNamed(document.body, 'Change…');
    const press = async (props) => { pick.click(); pick.dispatchEvent(event('keydown', { ctrlKey: true, altKey: true, ...props })); await settle(); };
    await press({ key: 'q', code: 'KeyQ', keyCode: 81 });
    assert.deepEqual(calls.at(-1), ['shortcut', 'Ctrl+Alt+Q']);
    assert.equal(document.body.querySelector('kbd').textContent, 'Ctrl+Alt+Q');
    await press({ key: 't', code: 'KeyT', keyCode: 84 });
    assert.match(document.body.querySelector('.set-note').textContent, /already uses Ctrl\+Alt\+T/);
    assert.equal(document.body.querySelector('kbd').textContent, 'Ctrl+Alt+Q', 'the old one stays');

    // Esc cancels without a change; Reset and No shortcut are one click each.
    const before = calls.length;
    await press({ key: 'Escape', code: 'Escape', ctrlKey: false, altKey: false });
    assert.equal(calls.length, before);
    assert.equal(pick.textContent, 'Change…');
    buttonNamed(document.body, 'No shortcut').click();
    await settle();
    assert.deepEqual(calls.at(-1), ['shortcut', '']);
    assert.equal(document.body.querySelector('kbd').textContent, 'None');
    document.body.querySelectorAll('.reset-btn')[1].click();
    await settle();
    assert.deepEqual(calls.at(-1), ['shortcut', 'Ctrl+Alt+Space']);
  } finally { cancelAnnouncements(); undo(); }
});

test('the tray card says when this desktop has no tray, and can try again', async () => {
  const undo = installDom();
  try {
    let on = false;
    let problem = 'This desktop shows no tray icons.';
    const status = () => ({ keepRunning: on, shown: on && !problem, problem: on ? problem : null });
    const card = buildTrayCard(document.body, { trayStatus: async () => status(), traySet: async (v) => { on = v; return status(); } });
    await card.refresh();
    const input = document.body.querySelector('input');
    const note = document.body.querySelector('.set-note');
    const again = buttonNamed(document.body, 'Try again');
    assert.equal(input.checked, false, 'off by default');
    assert.ok(note.hidden && again.hidden);
    input.checked = true;
    input.dispatchEvent(event('change'));
    await settle();
    assert.match(note.textContent, /no tray icons/);
    assert.equal(again.hidden, false);
    problem = '';
    again.click();
    await settle();
    assert.ok(note.hidden && again.hidden && input.checked);
    buttonNamed(document.body, 'Reset').click();
    await settle();
    assert.equal(on, false);
  } finally { cancelAnnouncements(); undo(); }
});

// ---- the main window -------------------------------------------------------------------------

test('the first close asks once, and the answer reaches the core', async () => {
  const undo = installDom();
  try {
    const listeners = {};
    const answers = [];
    const opened = [];
    const changed = [];
    const { actions } = startQuickTray({
      api: { trayFirstClose: async (a) => { answers.push(a); }, quickAskSettings: async () => quickState({ registered: false, problem: 'Another program already uses it.' }), quickAskOpen: async () => {}, quit: async () => { answers.push('app_quit'); } },
      listen: (name, fn) => { listeners[name] = fn; },
      settings: { load() {} },
      openChat: (id) => opened.push(id),
      chatsChanged: (id) => changed.push(id),
      checkAfterMs: 0,
    });
    document.body.append(Object.assign(new FakeElement('div'), { id: 'toasts' }));
    await settle();
    assert.match(document.body.querySelector('#toasts').textContent, /shortcut is off\. Another program already uses it/);
    const answerWith = async (press) => {
      listeners['tray-explain']({});
      listeners['tray-explain']({}); // a second close while it is asked opens no second question
      await settle();
      assert.equal(document.body.querySelectorAll('dialog').length, 1);
      const dialog = document.body.querySelector('dialog');
      assert.match(dialog.textContent, /choose Quit in its menu or in the File menu/);
      press(dialog);
      await settle();
    };
    await answerWith((d) => { d.querySelector('form').dispatchEvent(event('submit')); d.close(); });
    await answerWith((d) => buttonNamed(d, 'Quit instead').click());
    await answerWith((d) => buttonNamed(d, 'Cancel').click());
    assert.deepEqual(answers, ['hide', 'quit', 'stay']);
    listeners['quick-ask-open-chat']({ payload: { chatId: 'c1' } });
    listeners['quick-ask-chat']({ payload: { chatId: 'c1' } });
    assert.deepEqual([opened, changed], [['c1'], ['c1']]);
    actions.find((a) => a.id === 'app:quit').run();
    assert.equal(answers.at(-1), 'app_quit');
    assert.match(read('js/appmenu.js'), /'Quit Observatory', '', \(\) => runAction\('app:quit'\)/);
  } finally { cancelAnnouncements(); undo(); }
});

test('a model picked in the main window survives a quick ask in that chat', () => {
  const made = [];
  const makeView = (chat, versions) => {
    const view = { chat, versions, model: null, setReadOnly(v) { this.readOnly = v; }, setVersionsNotice(v) { this.notice = v; } };
    made.push(view);
    return view;
  };
  const fresh = viewFrom(makeView, { chat: { id: 'c1' }, readOnly: 'newer' }, { model: 'gemma3:4b' });
  assert.equal(fresh.model, 'gemma3:4b');
  assert.deepEqual([fresh.chat.messages, fresh.readOnly, fresh.notice, fresh.versions], [[], 'newer', null, null]);
  assert.equal(viewFrom(makeView, { chat: { id: 'c1' } }).model, null);
  // Both ways the page reads such a chat again: the one on screen, and one opened later.
  const page = read('js/pages/chat.js');
  assert.match(page, /const fresh = viewFrom\(makeView, reply, view\)/);
  assert.match(page, /if \(!view \|\| view\.stale\)[\s\S]{0,600}view = viewFrom\(makeView, reply, view\)/);
});

test('Quit asks about unsaved text and then ends Observatory; a plain close does not say quit', async () => {
  let handler = null;
  const closed = [];
  let keep = false;
  setLeaveGuard('quick-test', { dirty: () => true, ask: async () => !keep });
  await startCloseGuard({
    api: { setCloseGuard: async () => {}, closeWindow: async (quit) => { closed.push(quit); } },
    listen: (_, fn) => { handler = fn; },
  });
  await handler({ payload: { quit: true } });
  await handler({ payload: null });
  assert.deepEqual(closed, [true, false]);
  keep = true;
  await handler({ payload: { quit: true } });
  assert.equal(closed.length, 2, 'keep editing keeps Observatory open');
  setLeaveGuard('quick-test', { dirty: () => false, ask: async () => true });
});
