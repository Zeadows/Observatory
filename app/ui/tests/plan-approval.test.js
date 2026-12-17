import test from 'node:test';
import assert from 'node:assert/strict';
import { startTurns } from '../js/chat/turns.js';

// toast() looks for its host; there is none here, so it shows nothing.
globalThis.document ??= { querySelector: () => null };
const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
const APPROVE = 'I approve the plan in the preceding reply. Carry it out and report what you verified.';

function setup({ send = () => {}, state: perm = undefined, setMode = null } = {}) {
  const msg = { id: 'plan', agent: { planReady: true } };
  const view = {
    chat: { id: 'first' }, rows: [{ msg }],
    setBusy(value) { this.busy = value; },
    append(message) { this.rows.push({ msg: message }); },
    truncate(i) { this.rows.length = i; },
    dropLive() {},
    startLive() { return {}; },
  };
  let saveMode;
  const modeSaved = new Promise((resolve) => { saveMode = resolve; });
  const calls = [];
  const state = { current: view, selectedModel: 'model', models: { reachable: true, models: [{ name: 'model' }, { name: 'another model' }] } };
  const ctx = {
    dom: { inputEl: { value: 'An unsent draft' } }, state, turns: new Map(), waiting: new Map(),
    devBar: {
      setMode(mode, chat) {
        calls.push(['mode', mode, chat]);
        if (setMode) return setMode(mode);
        return mode === 'accept-edits' || mode === 'manual' ? modeSaved : Promise.resolve();
      },
      state: () => perm,
      // As permpicker.js: the chat's profile and mode, and putting them back.
      snapshot: () => ({
        profile: perm?.chat?.profile ?? 'chatOnly',
        mode: perm?.chat?.permissionModeOverridden ? perm.chat.permissionMode : 'default',
      }),
      restore(before, chat) { calls.push(['restore', before, chat]); return Promise.resolve(); },
    },
    api: { send(request) { calls.push(['send', request]); return send(request); } },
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
  await tick();
  // M7: Rust checks the recipient can see the plan before the mode changes.
  assert.deepEqual(calls.map((c) => c[0]), ['send', 'mode']);
  assert.deepEqual(calls[0][1], { chatId: 'first', content: APPROVE, model: 'model', approvesPlan: 'plan', checkOnly: true });
  assert.deepEqual(calls[1], ['mode', 'accept-edits', 'first']);

  ctx.state.current = { chat: { id: 'second' } };
  ctx.state.selectedModel = 'another model';
  saveMode();
  await pending;
  assert.equal(turns.approvingPlan(view), false);
  assert.equal(calls.length, 3);
  assert.equal(calls[2][0], 'send');
  assert.deepEqual(calls[2][1], {
    chatId: 'first', model: 'model', attachments: [], approvesPlan: 'plan', content: APPROVE,
  });
});

test('plan approval leaves the mode alone when the recipient could not see the plan', async () => {
  const { msg, view, calls, turns } = setup({
    send: (request) => {
      if (request.checkOnly) throw new Error('You chose to start fresh on http://192.168.1.20:11434, so it can’t see this plan.');
    },
  });
  await turns.approvePlan(view, msg, 'accept-edits');
  assert.deepEqual(calls.map((c) => c[0]), ['send']);
  assert.equal(turns.approvingPlan(), false);
  assert.equal(view.busy, false);
});

test('plan approval puts the mode back when the approval itself is refused', async () => {
  const { msg, view, calls, saveMode, turns } = setup({
    state: { chat: { profile: 'coding', permissionMode: 'plan', permissionModeOverridden: true } },
    send: (request) => {
      if (!request.checkOnly) throw new Error('The chat changed. Send again.');
    },
  });
  const pending = turns.approvePlan(view, msg, 'accept-edits');
  await tick();
  saveMode();
  await pending;
  await tick();
  assert.deepEqual(calls.map((c) => c.slice(0, 2).map(String)), [
    ['send', '[object Object]'], ['mode', 'accept-edits'], ['send', '[object Object]'], ['restore', '[object Object]'],
  ]);
  assert.deepEqual(calls.at(-1), ['restore', { profile: 'coding', mode: 'plan' }, 'first']);
  assert.equal(view.rows.length, 1, 'the optimistic message is gone');
});

test('plan approval puts the profile back too when the mode was only half changed', async () => {
  // A Chat Only chat: the profile became Coding, then saving the mode failed.
  const { msg, view, calls, turns } = setup({
    state: { chat: { profile: 'chatOnly', permissionMode: 'default', permissionModeOverridden: false } },
    setMode: () => Promise.reject(Object.assign(new Error('Could not save the mode.'), { partial: true })),
  });
  await turns.approvePlan(view, msg, 'accept-edits');
  await tick();
  assert.deepEqual(calls.map((c) => c[0]), ['send', 'mode', 'restore']);
  assert.deepEqual(calls.at(-1), ['restore', { profile: 'chatOnly', mode: 'default' }, 'first']);
  assert.equal(view.busy, false);
  assert.equal(view.rows.length, 1, 'nothing was sent');
});

test('plan approval changes nothing back when nothing was changed', async () => {
  const { msg, view, calls, turns } = setup({
    state: { chat: { profile: 'coding', permissionMode: 'plan', permissionModeOverridden: true } },
    setMode: () => Promise.reject(new Error('Could not save the mode.')),
  });
  await turns.approvePlan(view, msg, 'manual');
  await tick();
  assert.deepEqual(calls.map((c) => c[0]), ['send', 'mode']);
});

test('plan approval refuses a read-only chat before changing permissions', async () => {
  const { msg, view, calls, turns } = setup();
  view.readOnly = 'Saved by a newer version';
  await turns.approvePlan(view, msg, 'manual');
  assert.equal(turns.approvingPlan(), false);
  assert.deepEqual(calls, []);
});

// ---- F12 (final review 2026-12-17): the real picker against a store shaped like Rust's ----

import { startPermissions } from '../js/chat/permpicker.js';

/** Just enough of the DOM for the permission chip. */
function chipDocument() {
  class Element {
    children = [];
    dataset = {};
    classList = { add() {}, remove() {}, toggle() {} };
    attributes = {};
    textContent = '';
    hidden = false;
    setAttribute(key, value) { this.attributes[key] = value; }
    addEventListener() {}
    append(...children) { this.children.push(...children); }
    replaceChildren(...children) { this.children = children; }
    closest() { return null; }
  }
  return { createElement: () => new Element(), createElementNS: () => new Element(), querySelector: () => null, Element };
}

/**
 * As Rust stores it: a chat's profile and its mode override are separate, lowering the profile
 * keeps the override, and a mode that widens what the chat may do (or Bypass) needs a confirmation.
 */
function rustPermissions({ profile, override = null, defaultMode = 'manual' }) {
  const store = { profile, override, asked: [] };
  const state = () => ({
    defaultPermissionMode: defaultMode,
    chat: {
      id: 'first',
      profile: store.profile,
      permissionMode: store.override ?? defaultMode,
      permissionModeOverridden: store.override !== null,
    },
  });
  const api = {
    permissions: async () => state(),
    async permissionSetProfile(chat, id) { store.profile = id; return state(); },
    async permissionSetMode(chat, id) {
      const to = id === 'default' ? defaultMode : id;
      // Bypass always asks (permissions/service.rs); the others only when they widen.
      if (to === 'bypass' || (['accept-edits', 'auto'].includes(to) && to !== state().chat.permissionMode)) store.asked.push(to);
      store.override = id === 'default' ? null : id;
      return state();
    },
  };
  return { store, api };
}

test('a refused approval puts back the mode and profile of a Chat Only chat in the real picker', async (t) => {
  const dom = chipDocument();
  const before = globalThis.document;
  globalThis.document = dom;
  t.after(() => { globalThis.document = before; });
  const { store, api } = rustPermissions({ profile: 'chatOnly' });
  const perms = startPermissions({ settings: { api, adopt() {}, onChange() {} }, headTools: dom.createElement(), busy: () => false });
  perms.setChat('first');
  await tick();

  const { msg, view, ctx, turns } = setup({
    send: (request) => {
      // The real send is refused while choosing a model, after both writes were saved.
      if (!request.checkOnly) throw new Error('Choose a model again.');
    },
  });
  ctx.loadModels = () => {};
  Object.assign(ctx.devBar, { setMode: perms.setMode, snapshot: perms.snapshot, restore: perms.restore });
  await turns.approvePlan(view, msg, 'accept-edits');
  for (let i = 0; i < 5; i++) await tick();

  assert.equal(store.profile, 'chatOnly');
  assert.equal(store.override, null, 'no Accept edits left behind for the next switch to Coding');
  assert.equal(view.rows.length, 1, 'nothing was sent');
  // Switching back to Coding later finds the earlier mode.
  await perms.setMode('default');
  assert.equal(store.override, null);
});

test('putting a mode back never asks to widen it', async (t) => {
  const dom = chipDocument();
  const before = globalThis.document;
  globalThis.document = dom;
  t.after(() => { globalThis.document = before; });
  // A Coding chat in Auto approves with Manual; going back to Auto would need a confirmation.
  const { store, api } = rustPermissions({ profile: 'coding', override: 'auto' });
  const perms = startPermissions({ settings: { api, adopt() {}, onChange() {} }, headTools: dom.createElement(), busy: () => false });
  perms.setChat('first');
  await tick();
  const snap = perms.snapshot();
  await perms.setMode('manual');
  await perms.restore(snap);
  assert.deepEqual(store.asked, []);
  assert.equal(store.override, 'manual', 'the narrower mode stays');
  assert.equal(store.profile, 'coding');
});

test('putting back a Chat Only chat whose mode never changed asks nothing and lowers the profile', async (t) => {
  const dom = chipDocument();
  const before = globalThis.document;
  globalThis.document = dom;
  t.after(() => { globalThis.document = before; });
  // An old Bypass setting is still stored; only the profile changed before the approval stopped.
  const { store, api } = rustPermissions({ profile: 'chatOnly', override: 'bypass' });
  const perms = startPermissions({ settings: { api, adopt() {}, onChange() {} }, headTools: dom.createElement(), busy: () => false });
  perms.setChat('first');
  await tick();
  const snap = perms.snapshot();
  await api.permissionSetProfile('first', 'coding');
  perms.setChat('first');
  await tick();
  await perms.restore(snap);
  assert.deepEqual(store.asked, [], 'no Bypass confirmation');
  assert.equal(store.profile, 'chatOnly');
});

test('the profile goes back even when putting the mode back fails', async (t) => {
  const dom = chipDocument();
  const before = globalThis.document;
  globalThis.document = dom;
  t.after(() => { globalThis.document = before; });
  const { store, api } = rustPermissions({ profile: 'chatOnly' });
  const perms = startPermissions({ settings: { api, adopt() {}, onChange() {} }, headTools: dom.createElement(), busy: () => false });
  perms.setChat('first');
  await tick();
  const snap = perms.snapshot();
  await perms.setMode('accept-edits');
  api.permissionSetMode = async () => { throw new Error('declined'); };
  await assert.rejects(perms.restore(snap), /declined/);
  assert.equal(store.profile, 'chatOnly', 'Chat Only again, so nothing wider applies');
});

test('putting a choice back that Rust did not undo says the choice is still saved', async () => {
  const { undoHistory } = await import('../js/chat/historychoice.js');
  const said = await undoHistory({ historyChoice: async () => ({ choice: 'undo', undone: false }) }, { chatId: 'c', model: 'm' }, { through: 'x' });
  assert.equal(said, 'Your history choice is still saved.');
  const kept = await undoHistory({ historyChoice: async () => ({ choice: 'undo', undone: true }) }, { chatId: 'c', model: 'm' }, { through: 'x' });
  assert.equal(kept, 'Your history choice was not kept.');
});
