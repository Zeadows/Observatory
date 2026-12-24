import test from 'node:test';
import assert from 'node:assert/strict';
import { startTurns } from '../js/chat/turns.js';

// F10 (final review 2026-12-17): "Get a reply on another computer" asks about history, then
// about the question's files. Cancel on the files question puts the history choice back.

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
const ORIGIN = 'http://192.168.1.20:11434';
const HISTORY = `This chat's earlier messages were for another computer. Choose whether to send them to ${ORIGIN} before this reply. (historyChoice 0123456789abcdef fedcba9876543210)`;
const FILES = `This message's files were for another computer. Choose whether to send them to ${ORIGIN} too. (resendFiles 0123456789abcdef fedcba9876543210 ["plan.txt"])`;

/** A document whose dialogs answer by themselves: `answers` names the button to press, in turn. */
function dialogDocument(answers, toasts) {
  class Element extends EventTarget {
    children = [];
    dataset = {};
    classList = { add() {}, remove() {} };
    className = '';
    textContent = '';
    append(...children) { this.children.push(...children); }
    insertBefore(child) { this.children.push(child); }
    remove() {}
    focus() {}
    setAttribute() {}
    querySelector() { return null; }
    close() { this.dispatchEvent(new Event('close')); }
    showModal() {
      const all = [];
      const walk = (node) => { all.push(node); node.children?.forEach(walk); };
      walk(this);
      const label = answers.shift();
      const button = all.find((node) => node.textContent === label);
      setTimeout(() => button.dispatchEvent(new Event('click')), 0);
    }
  }
  const body = new Element();
  const host = new Element();
  host.append = (node) => toasts.push(node.textContent);
  return {
    createElement: () => new Element(),
    createElementNS: () => new Element(),
    getElementById: () => new Element(),
    querySelector: (sel) => (sel === '#toasts' ? host : null),
    body,
  };
}

test('cancelling the files question puts back the history choice it followed', async (t) => {
  const toasts = [];
  const saved = globalThis.document;
  globalThis.document = dialogDocument(['Include history', 'Cancel'], toasts);
  t.after(() => { globalThis.document = saved; });
  const calls = [];
  const view = {
    chat: { id: 'first', messages: [{ id: '0123456789abcdef', role: 'user' }] },
    rows: [],
    setBusy(value) { this.busy = value; },
    truncate() {}, restore() {}, dropLive() {}, startLive() { return {}; },
  };
  const api = {
    async regenerate() {
      calls.push('regenerate');
      throw new Error(calls.includes('choice:include') ? FILES : HISTORY);
    },
    async historyChoice(chatId, model, choice, through, address) {
      calls.push(`choice:${choice}`);
      assert.deepEqual([chatId, model, through, address], ['first', 'remote', '0123456789abcdef', 'fedcba9876543210']);
      return { choice };
    },
    get: async () => ({ chat: { ...view.chat }, versions: {} }), // S15: read again after a refusal
  };
  const ctx = {
    dom: { inputEl: { value: '' } }, turns: new Map(), waiting: new Map(), api,
    state: { current: view, selectedModel: 'remote', models: { reachable: true, models: [{ name: 'remote' }] } },
    renderComposer() {}, renderStage() {}, scrollToBottom() {}, markList() {}, shown: () => false,
  };
  const turns = startTurns(ctx);
  turns.regenerate(view);
  for (let i = 0; i < 20 && !calls.includes('choice:undo'); i++) await tick();
  await tick();
  assert.deepEqual(calls, ['regenerate', 'choice:include', 'regenerate', 'choice:undo']);
  assert.equal(view.busy, false);
  assert.deepEqual(toasts, [`Nothing was sent to 192.168.1.20:11434. Your history choice was not kept.`]);
});

test('a refused plan approval puts back the history choice its check saved', async (t) => {
  const toasts = [];
  const saved = globalThis.document;
  globalThis.document = dialogDocument(['Include history'], toasts);
  t.after(() => { globalThis.document = saved; });
  const calls = [];
  const msg = { id: 'plan', agent: { planReady: true } };
  const view = {
    chat: { id: 'first' }, rows: [{ msg }],
    setBusy(value) { this.busy = value; },
    append(message) { this.rows.push({ msg: message }); },
    truncate(i) { this.rows.length = i; },
    dropLive() {}, startLive() { return {}; },
  };
  let checks = 0;
  const api = {
    async send(request) {
      calls.push(request.checkOnly ? 'check' : 'send');
      if (request.checkOnly && checks++ === 0) throw new Error(HISTORY);
      if (!request.checkOnly) throw new Error('The chat changed. Send again.');
    },
    async historyChoice(chatId, model, choice) { calls.push(`choice:${choice}`); return { choice }; },
  };
  const ctx = {
    dom: { inputEl: { value: '' } }, turns: new Map(), waiting: new Map(), api,
    state: { current: view, selectedModel: 'remote', models: { reachable: true, models: [{ name: 'remote' }] } },
    devBar: {
      setMode: async () => calls.push('mode'),
      snapshot: () => ({ profile: 'coding', mode: 'plan' }),
      restore: async () => calls.push('restore'),
    },
    renderComposer() {}, renderStage() {}, scrollToBottom() {}, markList() {}, shown: () => false,
  };
  const turns = startTurns(ctx);
  await turns.approvePlan(view, msg, 'manual');
  for (let i = 0; i < 20 && !calls.includes('restore'); i++) await tick();
  assert.deepEqual(calls, ['check', 'choice:include', 'check', 'mode', 'send', 'choice:undo', 'restore']);
  assert.equal(view.rows.length, 1, 'nothing was sent');
});
