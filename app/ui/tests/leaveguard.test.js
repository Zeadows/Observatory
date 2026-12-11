// Polish C: unsaved text is never lost without asking.

import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import {
  CLOSE_ASKED, holdsUnsaved, settleUnsaved, setLeaveGuard, startCloseGuard, unsavedChanged,
} from '../js/leaveguard.js';

const read = (f) => readFileSync(fileURLToPath(new URL(`../${f}`, import.meta.url)), 'utf8').replaceAll('\r\n', '\n');

/** A page with one text box: `answer` is what the owner chooses when asked. */
function page(answer = false) {
  const p = {
    dirty: false, asked: 0, answer,
    async ask() {
      p.asked++;
      const leave = await p.answer;
      if (leave) p.dirty = false;
      return leave;
    },
  };
  setLeaveGuard('settings', { dirty: () => p.dirty, ask: () => p.ask() });
  return p;
}

test('leaving is free until there is unsaved text, then the owner decides', async () => {
  const p = page(false);
  assert.equal(await settleUnsaved('settings'), true);
  assert.equal(p.asked, 0);
  p.dirty = true;
  assert.equal(holdsUnsaved('settings'), true);
  assert.equal(holdsUnsaved('chat'), false);
  assert.equal(await settleUnsaved('settings'), false, 'keep editing stays');
  p.answer = true;
  assert.equal(await settleUnsaved(), true, 'saved or discarded');
  assert.equal(holdsUnsaved(), false);
});

test('only one question is open at a time', async () => {
  let choose;
  const p = page(new Promise((resolve) => { choose = resolve; }));
  p.dirty = true;
  const first = settleUnsaved('settings');
  assert.equal(await settleUnsaved(), false);
  choose(true);
  assert.equal(await first, true);
  assert.equal(p.asked, 1);
});

test('the core is told on changes only, and a held close asks before closing', async () => {
  const p = page(false);
  const calls = [];
  const api = {
    setCloseGuard: async (unsaved) => { calls.push(['set', unsaved]); },
    closeWindow: async () => { calls.push(['close']); },
  };
  let heldClose;
  await startCloseGuard({ api, listen: (name, fn) => { assert.equal(name, CLOSE_ASKED); heldClose = fn; } });
  unsavedChanged();
  assert.deepEqual(calls, [], 'nothing unsaved, nothing to say');
  p.dirty = true;
  unsavedChanged();
  unsavedChanged();
  assert.deepEqual(calls.splice(0), [['set', true]]);
  await heldClose();
  assert.deepEqual(calls.splice(0), [['set', true]], 'heard, asked, and the window stays');
  p.answer = true;
  await heldClose();
  assert.deepEqual(calls.splice(0), [['close']], 'saved or discarded: closes without re-holding');
  // A held close with nothing unsaved (a reloaded page) just closes.
  await heldClose();
  assert.deepEqual(calls.splice(0), [['close']]);
});

test('the shell, the update restart and the custom instructions box use the guard', () => {
  const shell = read('js/shell.js');
  assert.ok(shell.includes('holdsUnsaved(current)') && shell.includes('settleUnsaved(current)'));
  assert.ok(read('js/updates.js').includes('settleUnsaved().then((ok) => (ok ? updates.install()'));
  assert.ok(read('js/main.js').includes('startCloseGuard({'));
  const settings = read('js/pages/settings.js');
  assert.ok(settings.includes("setLeaveGuard('settings'"));
  assert.ok(settings.includes("'Unsaved changes'") && settings.includes('unsavedChanged();'));
  const dialog = read('js/chat/dialog.js');
  assert.ok(dialog.includes("'Keep editing'") && dialog.includes("'Discard'") && dialog.includes('cancel.focus();'));
});

test('a question that fails never re-holds the window, so the next close goes through', async () => {
  const p = page(false);
  p.dirty = true;
  p.ask = async () => { throw new Error('dialog failed'); };
  const calls = [];
  const api = {
    setCloseGuard: async (unsaved) => { calls.push(['set', unsaved]); },
    closeWindow: async () => { calls.push(['close']); },
  };
  let heldClose;
  await startCloseGuard({ api, listen: (_name, fn) => { heldClose = fn; } });
  calls.splice(0);
  await heldClose();
  assert.deepEqual(calls, [], 'no arm(true): the core lets the next close through');
});
