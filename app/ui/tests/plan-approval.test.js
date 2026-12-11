import test from 'node:test';
import assert from 'node:assert/strict';
import { startTurns } from '../js/chat/turns.js';

function setup() {
  const msg = { id: 'plan', agent: { planReady: true } };
  const view = {
    chat: { id: 'first' }, rows: [{ msg }],
    setBusy(value) { this.busy = value; },
    append(message) { this.rows.push({ msg: message }); },
    startLive() { return {}; },
  };
  let saveMode;
  const modeSaved = new Promise((resolve) => { saveMode = resolve; });
  const calls = [];
  const state = { current: view, selectedModel: 'model', models: { reachable: true, models: [{ name: 'model' }, { name: 'another model' }] } };
  const ctx = {
    dom: { inputEl: { value: 'An unsent draft' } }, state, turns: new Map(), waiting: new Map(),
    devBar: { setMode(mode, chat) { calls.push(['mode', mode, chat]); return modeSaved; } },
    api: { send(request) { calls.push(['send', request]); } },
    renderComposer() {}, renderStage() {}, scrollToBottom() {}, markList() {},
    shown: () => false,
  };
  return { msg, view, ctx, calls, saveMode, turns: startTurns(ctx) };
}

test('plan approval claims the chat before saving permissions and continues after navigation', async () => {
  const { msg, view, ctx, calls, saveMode, turns } = setup();
  const pending = turns.approvePlan(view, msg, 'accept-edits');
  assert.equal(turns.approvingPlan(), true);
  assert.equal(view.busy, true);
  turns.send();
  assert.equal(ctx.dom.inputEl.value, 'An unsent draft');
  assert.deepEqual(calls, [['mode', 'accept-edits', 'first']]);

  ctx.state.current = { chat: { id: 'second' } };
  ctx.state.selectedModel = 'another model';
  saveMode();
  await pending;
  assert.equal(turns.approvingPlan(view), false);
  assert.equal(calls.length, 2);
  assert.equal(calls[1][0], 'send');
  assert.deepEqual(calls[1][1], {
    chatId: 'first', model: 'model', attachments: [],
    content: 'I approve the plan in the preceding reply. Carry it out and report what you verified.',
  });
});

test('plan approval refuses a read-only chat before changing permissions', async () => {
  const { msg, view, calls, turns } = setup();
  view.readOnly = 'Saved by a newer version';
  await turns.approvePlan(view, msg, 'manual');
  assert.equal(turns.approvingPlan(), false);
  assert.deepEqual(calls, []);
});
