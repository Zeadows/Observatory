import test from 'node:test';
import assert from 'node:assert/strict';
import { startHistoryNote, savedHistoryText, askAgainText, shortTime } from '../js/chat/historynote.js';
import { chooseHistory, historyChanged } from '../js/chat/historychoice.js';

// "Ask next time": the saved history choice for another computer, above the message box.

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
const ORIGIN = 'http://192.168.1.20:11434';
const REMOTE = '@remote:qwen3:8b';
const SAVED = { choice: 'include', through: '0123456789abcdef', throughAt: '2026-12-17T14:02:00Z', at: '2026-12-17T14:03:00Z', origin: ORIGIN, address: 'fedcba9876543210' };

/** A line, its text and its button, plus the toasts shown. */
function setup({ saved = SAVED, model = REMOTE, forgetFails = false } = {}) {
  const toasts = [];
  const calls = [];
  let current = saved;
  const api = {
    historyChoice: async (...args) => {
      calls.push(args);
      if (args[2] === 'saved') return { saved: current };
      if (args[2] === 'forget') {
        if (forgetFails) throw new Error('The connection to x changed while you were choosing, so nothing was saved or sent.');
        current = null;
        return { choice: 'forget', origin: ORIGIN, forgotten: true };
      }
      return { choice: args[2], origin: ORIGIN };
    },
  };
  const button = new EventTarget();
  button.disabled = false;
  const el = { hidden: true };
  const textEl = { textContent: '' };
  const state = { chat: 'chat-a', model, version: 1 };
  let focused = false;
  const note = startHistoryNote({ api, el, textEl, button, chat: () => state.chat, model: () => state.model,
    version: () => state.version, afterForget: () => { focused = true; }, notify: (text) => toasts.push(text) });
  return { note, api, calls, button, el, textEl, state, toasts, focused: () => focused,
    restore: () => note.stop() };
}

test('the saved choice reads plainly', () => {
  const now = new Date('2026-12-17T18:00:00Z');
  assert.match(savedHistoryText(SAVED, now), /^Earlier messages go to 192\.168\.1\.20:11434: you chose to include them \(up to \d\d:\d\d\)\.$/);
  assert.match(savedHistoryText({ ...SAVED, choice: 'fresh' }, now), /^Earlier messages stay off 192\.168\.1\.20:11434: you chose to start fresh after \d\d:\d\d\.$/);
  assert.match(savedHistoryText({ ...SAVED, throughAt: null }, now), /include them\.$/);
  assert.equal(savedHistoryText(null), '');
  assert.equal(savedHistoryText({ choice: 'other' }), '');
  assert.match(shortTime('2026-12-03T09:05:00Z', now), /^3 Dec, \d\d:\d\d$/);
  assert.equal(shortTime('not a time'), '');
  assert.equal(askAgainText(ORIGIN), 'This chat will ask again before sending earlier messages to 192.168.1.20:11434.');
});

test('shown only for a model on another computer with a saved choice', async (t) => {
  const s = setup();
  t.after(s.restore);
  s.note.sync();
  await tick();
  assert.equal(s.el.hidden, false);
  assert.match(s.textEl.textContent, /include them/);
  assert.deepEqual(s.calls[0], ['chat-a', REMOTE, 'saved', null, null]);

  // The same chat, model and messages: no second question to Rust.
  s.note.sync();
  await tick();
  assert.equal(s.calls.length, 1);

  // A model on this PC: hidden without asking.
  s.state.model = 'qwen3:8b';
  s.note.sync();
  await tick();
  assert.equal(s.el.hidden, true);
  assert.equal(s.calls.length, 1);

  // A new chat (no id yet): hidden.
  s.state.model = REMOTE;
  s.state.chat = null;
  s.note.sync();
  assert.equal(s.el.hidden, true);
});

test('hidden when nothing is saved, or when Rust refuses (the connection is off)', async (t) => {
  const s = setup({ saved: null });
  t.after(s.restore);
  s.note.sync();
  await tick();
  assert.equal(s.el.hidden, true);
  s.api.historyChoice = async () => { throw new Error('Turn on Ollama on another computer and choose a model again.'); };
  s.state.version = 2;
  s.note.sync();
  await tick();
  assert.equal(s.el.hidden, true);
});

test('Ask next time forgets for that connection, says so and hides the line', async (t) => {
  const s = setup();
  t.after(s.restore);
  s.note.sync();
  await tick();
  s.button.dispatchEvent(new Event('click'));
  await tick();
  await tick();
  const forget = s.calls.find((c) => c[2] === 'forget');
  assert.deepEqual(forget, ['chat-a', REMOTE, 'forget', null, SAVED.address]);
  assert.deepEqual(s.toasts, [askAgainText(ORIGIN)]);
  assert.equal(s.el.hidden, true, 'redrawn from what Rust has now');
  assert.ok(s.focused(), 'focus moves to the message box');
});

test('a refused forget says the choice is kept', async (t) => {
  const s = setup({ forgetFails: true });
  t.after(s.restore);
  s.note.sync();
  await tick();
  s.button.dispatchEvent(new Event('click'));
  await tick();
  await tick();
  assert.match(s.toasts[0], /^The choice was not removed\. /);
  assert.equal(s.el.hidden, false, 'still saved, still shown');
  assert.equal(s.focused(), false);
});

test('saving a choice in the history question redraws the line', async (t) => {
  const s = setup({ saved: null });
  t.after(s.restore);
  s.note.sync();
  await tick();
  assert.equal(s.el.hidden, true);
  const before = s.calls.length;
  historyChanged();
  await tick();
  assert.equal(s.calls.length, before + 1, 'asked Rust again');
  assert.equal(typeof chooseHistory, 'function');
});
