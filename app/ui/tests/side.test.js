// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// The side chat panel's DOM-free parts (chat/sidefmt.js), from LOCAL's public/js/side.js.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { sawMainText, sideMeta, sideHistory, applySideEvent } from '../js/chat/sidefmt.js';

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
