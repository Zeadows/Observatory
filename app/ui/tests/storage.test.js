// S1a (storage integrity): compact "What was sent" records, a reply that could not be saved,
// and the Data tab's "Files that need attention" words.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { newTurn, applyEvent, liveMessage, unsavedMessage } from '../js/chat/stream.js';
import { sentView, rebuiltMessages } from '../js/chat/sentfmt.js';
import { changedText, damagedRows, damagedHeadline, settingsFileNotes } from '../js/settings/datahealthfmt.js';

const read = (rel) => readFileSync(fileURLToPath(new URL(rel, import.meta.url)), 'utf8');

const compact = {
  version: 1, model: 'qwen3:8b', mode: 'chat', think: false, options: {}, contextLimit: 8192,
  system: { text: 'Be brief.', chars: 9, parts: [] },
  history: { count: 3, fingerprint: 'fnv1a64:0123456789abcdef', listed: [{ index: 2, id: 'c', role: 'user', chars: 5, same: true }] },
  rounds: [{ toolsOffered: [], extraMessages: 0, toolCalls: [], results: [], ms: 900, finish: 'completed' }],
  totalMs: 900,
};

test('"What was sent": a compact record asks for its list; an old one shows its own', () => {
  const v = sentView(compact);
  assert.equal(v.messagesPending, true);
  assert.equal(v.messageCount, 3);
  assert.deepEqual(v.messages, [], 'the list comes from chat_request_body');
  const old = sentView({ ...compact, history: undefined, messages: [{ id: 'a', role: 'user', chars: 2, same: true }] });
  assert.equal(old.messagesPending, false);
  assert.equal(old.messages.length, 1);
  assert.equal(sentView({ ...compact, history: null }).messagesPending, false);
});

test('"What was sent": the rebuilt list reads like the stored one', () => {
  const r = rebuiltMessages({
    exact: true,
    messagesLeftOut: 0,
    messages: [
      { id: 'a', role: 'user', chars: 12, same: true },
      { id: 'b', role: 'assistant', skipped: 'an empty reply (stopped before any text) is not sent' },
      { id: 'c', role: 'user', chars: 5, same: true },
    ],
  });
  assert.equal(r.exact, true);
  assert.equal(r.messages.length, 3);
  assert.equal(r.messages[0].line, 'Sent as written · 12 characters');
  assert.equal(r.messages[1].sent, false);
  assert.deepEqual(rebuiltMessages(null), { messages: [], messagesLeftOut: 0, exact: false });
  assert.equal(rebuiltMessages({ messages: 'x' }).messages.length, 0);
});

test('a reply that could not be saved keeps its text and says why', () => {
  const t = newTurn();
  applyEvent(t, { type: 'start', chat: { id: 'c1' }, assistantId: 'r1' });
  applyEvent(t, { type: 'text_delta', text: 'Kept' });
  applyEvent(t, { type: 'turn_finished', reason: 'completed', stats: null });
  const reason = 'This reply could not be saved: the disk is full (There is not enough space on the disk. (os error 112)).';
  const built = { id: 'r1', role: 'assistant', content: 'Kept', createdAt: '2026-12-09T10:00:00.000Z', request: { version: 1 }, stats: { promptTokens: 3 } };
  const changed = applyEvent(t, { type: 'save_failed', reason, message: built });
  assert.ok(changed.has('saveFailed'));
  assert.equal(t.phase, 'notSaved');
  const m = unsavedMessage(t, { model: 'm' });
  assert.equal(m.content, 'Kept');
  assert.equal(m.notSaved, reason);
  assert.equal(m.interrupted, false, 'not the vague "interrupted"');
  assert.equal(m.createdAt, undefined, 'not marked as stored');
  assert.equal(m.request, undefined, '"What was sent" needs the saved chat');
  assert.deepEqual(m.stats, { promptTokens: 3 });
  assert.equal(built.createdAt, '2026-12-09T10:00:00.000Z', 'the event is not changed');
  // Without the core's message, the live reply is used.
  const t2 = newTurn();
  applyEvent(t2, { type: 'text_delta', text: 'Live' });
  applyEvent(t2, { type: 'save_failed' });
  const m2 = unsavedMessage(t2);
  assert.equal(m2.content, liveMessage(t2).content);
  assert.equal(m2.notSaved, 'This reply could not be saved.');
});

test('the page handles save_failed and shows the reason', () => {
  const turns = read('../js/chat/turns.js');
  assert.match(turns, /changed\.has\('saveFailed'\)/);
  assert.match(turns, /unsavedMessage\(/);
  const view = read('../js/chat/view.js');
  assert.match(view, /msg\.notSaved/);
});

test('Data › Files that need attention: rows, headline and settings notes', () => {
  assert.equal(changedText('2026-12-08T21:14:05.000Z'), '2026-12-08 21:14 UTC');
  assert.equal(changedText(null), '');
  assert.equal(changedText('yesterday'), '');
  const rows = damagedRows({
    folder: 'C:\\data\\chats',
    files: [
      { file: 'a.json', reason: 'not valid JSON (EOF)', bytes: 2048, modified: '2026-12-08T21:14:05.000Z' },
      { file: 'b.json', reason: '', bytes: null, modified: null },
      { reason: 'no name' },
    ],
  });
  assert.equal(rows.length, 2);
  assert.equal(rows[0].file, 'a.json');
  assert.match(rows[0].line, /^not valid JSON \(EOF\) · .+ · changed 2026-12-08 21:14 UTC$/);
  assert.equal(rows[1].line, 'it could not be read');
  assert.deepEqual(damagedRows(undefined), []);
  assert.equal(damagedHeadline(0), 'Every chat file reads fine.');
  assert.match(damagedHeadline(1), /^1 chat file could not be read/);
  assert.match(damagedHeadline(1200), /^1,200 chat files/);

  assert.deepEqual(settingsFileNotes(null), []);
  const notes = settingsFileNotes({
    readOnly: 'This settings file was saved by a newer version of Observatory (format 2).',
    problem: null,
    setAside: ['settings.damaged-20261209T100000-000Z.json', 'settings.damaged.json'],
  });
  assert.equal(notes.length, 2);
  assert.equal(notes[0].kind, 'warn');
  assert.match(notes[0].text, /cannot be saved until it is replaced/);
  assert.match(notes[1].text, /^2 earlier settings files were kept/);
  assert.equal(settingsFileNotes({ problem: 'settings.json is damaged.' })[0].text, 'settings.json is damaged.');
});

test('the Data card asks before moving a file and never deletes', () => {
  const src = read('../js/settings/datahealth.js');
  assert.match(src, /confirmDialog\(/);
  assert.match(src, /chatMoveAside\(/);
  // No delete command or API call anywhere in the card (the prose may say "never deleted").
  assert.equal(/chat_delete|chatDelete|chatsDeleteAll|delete\w*\(/i.test(src), false);
  assert.equal(src.includes('innerHTML'), false);
});

test('a read-only chat switches the composer off with the reason, and is styled in both themes', () => {
  const composer = read('../js/chat/composer.js');
  assert.match(composer, /export const READ_ONLY_SEND = '[^']*newer version of Observatory/);
  // The reason is the first send blocker, and the box, attach button and drop zone are off.
  assert.match(composer, /function sendBlocker\(\) \{\s*const readOnly = readOnlyNow\(\);\s*if \(readOnly\) return readOnly;/);
  assert.match(composer, /inputEl\.disabled = readOnly/);
  assert.match(composer, /attachBtn\.disabled = readOnly/);
  assert.match(composer, /if \(readOnlyNow\(\)\) return;\s*tray\.addFiles/);
  const view = read('../js/chat/view.js');
  assert.match(view, /const idle = !this\.busy && !this\.readOnly;/, 'no edit, regenerate or retry');
  assert.equal(view.includes('innerHTML'), false);
  const turns = read('../js/chat/turns.js');
  assert.equal((turns.match(/if \(view\.readOnly\) return;/g) ?? []).length, 2, 'edit and regenerate refuse');
  // Every new class has a rule, built from theme tokens (so light and dark both follow).
  const css = read('../css/app.css');
  for (const cls of ['chat-readonly', 'chat-readonly-title', 'chat-readonly-reason', 'set-damaged', 'set-file-notes']) {
    assert.match(css, new RegExp(`\\.${cls}[ ,{>.:\\[]`), cls);
  }
  assert.match(css, /\.composer\.is-readonly \.composer-box/);
  const rule = css.match(/\.chat-readonly \{[^}]*\}/)[0];
  assert.match(rule, /var\(--warn\)/);
  assert.match(rule, /var\(--surface\)/);
});
