// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// The side chat panel's DOM-free parts (chat/sidefmt.js), from LOCAL's public/js/side.js.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { sawMainText, sideMeta, sideHistory, applySideEvent, sideHistoryAsk, sideMachineKey } from '../js/chat/sidefmt.js';

test('the note says how much of the main chat a side reply saw (LOCAL\'s words)', () => {
  assert.equal(sawMainText(null), null);
  assert.equal(sawMainText({ included: 0, total: 0 }), null); // an empty main chat
  assert.equal(sawMainText({ included: 4, total: 4 }), 'saw main chat (4 messages)');
  assert.equal(sawMainText({ included: 3, total: 10 }), 'saw main chat (last 3 of 10 messages)');
  assert.equal(sawMainText({ included: 0, total: 10 }), 'main chat too long to include');
  assert.equal(sideMeta({ sawMainChat: { included: 2, total: 2 }, stopped: true }), 'saw main chat (2 messages) · stopped');
  assert.equal(sideMeta({ sawMainChat: null, stopped: false }), '');
});

test('only the finished side conversation is sent: not the live reply, not empty replies', () => {
  const live = { role: 'assistant', content: 'partial', live: true };
  const messages = [
    { role: 'user', content: 'a' },
    { role: 'assistant', content: '', stopped: true },
    { role: 'user', content: 'b' },
    { role: 'assistant', content: 'answer b', sawMainChat: { included: 1, total: 1 } },
    { role: 'user', content: 'c' },
    live,
  ];
  assert.deepEqual(sideHistory(messages, live), [
    { role: 'user', content: 'a' },
    { role: 'user', content: 'b' },
    { role: 'assistant', content: 'answer b' },
    { role: 'user', content: 'c' },
  ]);
});

test('stream events fill the reply; done ends it with the core\'s message', () => {
  const reply = { role: 'assistant', content: '', live: true, sawMainChat: null };
  assert.equal(applySideEvent(reply, { type: 'start', model: 'm:1b', sawMainChat: { included: 2, total: 2 } }), false);
  assert.equal(reply.model, 'm:1b');
  assert.deepEqual(reply.sawMainChat, { included: 2, total: 2 });
  assert.equal(applySideEvent(reply, { type: 'reasoning_delta', text: 'hmm' }), true); // still empty: show it is working
  assert.equal(applySideEvent(reply, { type: 'text_delta', text: 'Hel' }), true);
  assert.equal(applySideEvent(reply, { type: 'reasoning_delta', text: 'more' }), false);
  assert.equal(applySideEvent(reply, { type: 'text_delta', text: 'lo' }), true);
  assert.equal(reply.content, 'Hello');
  assert.equal(applySideEvent(reply, { type: 'usage' }), false);
  assert.equal(applySideEvent(reply, {
    type: 'done',
    message: { role: 'assistant', content: 'Hello.', stopped: false, error: null, sawMainChat: { included: 2, total: 2 } },
  }), true);
  assert.equal(reply.content, 'Hello.');
  assert.equal(reply.live, false);
  assert.equal(applySideEvent(reply, null), false);
});

test('Side Chat says when main-chat messages for another computer were left out (review step 1)', () => {
  // No choice yet: everything before the switch is out, and the note says why.
  assert.equal(sawMainText({ included: 0, total: 2, leftOut: 2, choose: '0123456789abcdef' }),
    'left out 2 earlier messages for another computer');
  assert.equal(sawMainText({ included: 2, total: 4, leftOut: 2, choose: null }),
    'saw main chat (last 2 of 4 messages) · left out 2 earlier messages from before you started fresh');
  assert.equal(sawMainText({ included: 1, total: 2, leftOut: 1, choose: 'x' }),
    'saw main chat (last 1 of 2 messages) · left out 1 earlier message for another computer');
  assert.equal(sawMainText({ included: 2, total: 2, leftOut: 0, choose: null }), 'saw main chat (2 messages)');

  const reply = {
    destination: 'http://192.168.1.20:11434', mainChatId: 'chat1', sideModel: 'remote:x',
    sawMainChat: { included: 0, total: 2, leftOut: 2, choose: '0123456789abcdef', chooseAddress: 'fedcba9876543210' },
  };
  // The answer names the connection the side reply was sent over.
  assert.deepEqual(sideHistoryAsk(reply), {
    chatId: 'chat1', model: 'remote:x',
    ask: { through: '0123456789abcdef', origin: 'http://192.168.1.20:11434', host: '192.168.1.20:11434', address: 'fedcba9876543210' },
  });
  // Nothing to choose: a fresh start, Side Chat without the main chat, or no model.
  assert.equal(sideHistoryAsk({ ...reply, sawMainChat: { ...reply.sawMainChat, choose: null } }), null);
  assert.equal(sideHistoryAsk({ ...reply, mainChatId: null }), null);
  assert.equal(sideHistoryAsk({ ...reply, sideModel: undefined }), null);
  assert.equal(sideHistoryAsk(null), null);
});

test('H7: another computer is its address and its connection for Side Chat', () => {
  const first = { model: 'm', origin: 'http://192.168.1.20:11434', remote: true, connection: 'aaaaaaaaaaaaaaaa' };
  const again = { ...first, connection: 'bbbbbbbbbbbbbbbb' };
  assert.notEqual(sideMachineKey(first), sideMachineKey(again), 'turned off and on: a different machine');
  assert.equal(sideMachineKey(first), sideMachineKey({ ...first }));
  // A value remembered by an older version (address only) never matches.
  assert.notEqual(sideMachineKey(first), 'remote:http://192.168.1.20:11434');
  assert.equal(sideMachineKey({ model: 'm', origin: 'http://127.0.0.1:11434', remote: false }), 'local');
  assert.equal(sideMachineKey(null), null);
});
