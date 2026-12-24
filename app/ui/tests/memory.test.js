import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { installDom, settle, buttonNamed } from './fixtures/dom.js';
import {
  MEMORY_DEFAULTS, memoryOn, scopeLine, sourceText, usedText, shownNotes, importText, checkNote, noteCount, draftFrom,
  proposalView, memoryUsedView,
} from '../js/chat/memoryfmt.js';
import { memoryUsed } from '../js/chat/memoryused.js';
import { askCard } from '../js/chat/askcard.js';
import { askKind, askTitle, askWhere, askNotes, pausedText } from '../js/chat/askfmt.js';
import { askScopeButtons, answeredText, decisionLine } from '../js/chat/permfmt.js';
import { lookupChipText, lookupTitle } from '../js/chat/toolfmt.js';
import { lookupDialog } from '../js/chat/toolchips.js';
import { askAnnouncement } from '../js/announcefmt.js';
import { sentView } from '../js/chat/sentfmt.js';
import { estimateKey, PART_LABELS } from '../js/chat/estimatefmt.js';
import { countsText, storeRows } from '../js/settings/backupfmt.js';
import { buildMemoryTab } from '../js/settings/memorytab.js';
import { noteForm } from '../js/settings/noteform.js';
import { ChatView } from '../js/chat/view.js';

// H7: Library › Memory, "Remember this", the card for a proposed note and "Memories used".

installDom(); // stays under each test's own page: the announcer speaks a moment later

const PROJECT = '0123456789abcdef01234567';
const note = (id, title, body, extra = {}) => ({ id, title, body, pinned: false, flagged: false, createdAt: `2026-12-0${id}T10:00:00.000Z`, source: { kind: 'you' }, usedIn: [], ...extra });
const scope = (id, name, memories = [], extra = {}) => ({ id, kind: id === 'about' ? 'about' : 'project', name, folder: id === 'about' ? null : `D:\\${name}`, state: 'ok', current: id !== 'about', memories, ...extra });

const about = { scope: PROJECT, scopeName: 'owls', folder: 'D:\\owls', title: 'Tests', body: 'Run just test.\nThen push.', flagged: false, readInReply: [], readEarlier: [], copiedFrom: null };
const ask = (memory = {}, id = 'ask1') => ({ id, tool: 'remember', args: { title: 'Tests' }, status: 'asking', askedAt: new Date().toISOString(), timeoutSecs: 300,
  scope: { kind: 'memory', rule: 'memoryProposal', folders: [], memory: { ...about, ...memory } } });

// ---- words ---------------------------------------------------------------------------------

test('memory is off until a scope is on', () => {
  assert.deepEqual(MEMORY_DEFAULTS, { about: false, project: false, propose: false, answerTokens: 600 });
  assert.equal(memoryOn(null), false);
  assert.equal(memoryOn({ memory: { propose: true } }), false);
  assert.equal(memoryOn({ memory: { about: true } }), true);
});

test('a scope, a note’s origin and its use read plainly', () => {
  assert.equal(scopeLine(scope('about', 'About me')), 'No notes yet');
  assert.equal(scopeLine(scope(PROJECT, 'owls', [note(1, 'A', 'a', { pinned: true }), note(2, 'B', 'b')], { current: false })),
    '2 notes · 1 pinned · not one of the workspace folders now');
  assert.equal(scopeLine({ state: 'newer', reason: 'Update the app.' }), 'Update the app.');
  assert.equal(sourceText({ kind: 'you' }), 'Written by you');
  assert.equal(sourceText({ kind: 'proposal', chat: 'Build', after: ['command output', 'files in the workspace'] }),
    'Proposed by the model in “Build”, after reading command output and files in the workspace; you approved it');
  assert.equal(sourceText({ kind: 'reply', chat: 'Build' }), 'From a reply in “Build”');
  assert.equal(sourceText({ kind: 'import', file: 'notes.md' }), 'Imported from notes.md');
  assert.equal(usedText(note(1, 'A', 'a')), 'Not used yet');
  assert.equal(usedText(note(1, 'A', 'a', { lastUsedAt: '2026-12-24T10:00:00.000Z', usedIn: [{ id: 'x' }] })), 'Last used 24 Dec 2026 · 1 chat');
});

test('notes are searched by every word, pinned first and then the newest', () => {
  const all = [note(1, 'Old', 'just test'), note(3, 'New', 'JUST a test'), note(2, 'Pin', 'x', { pinned: true, pinnedAt: '1' })];
  assert.deepEqual(shownNotes(all).map((m) => m.title), ['Pin', 'New', 'Old']);
  assert.deepEqual(shownNotes(all, 'test just').map((m) => m.title), ['New', 'Old']);
  assert.deepEqual(shownNotes(all, 'zebra'), []);
});

test('the form names what is wrong and the draft comes from the text', () => {
  assert.equal(checkNote({ title: ' ', body: 'x' }).field, 'title');
  assert.equal(checkNote({ title: 'A', body: ' ' }).field, 'body');
  assert.match(checkNote({ title: 'A', body: 'x'.repeat(1201) }).message, /1,201 characters.*1,200/);
  assert.equal(checkNote({ title: 'A', body: 'x' }), null);
  assert.deepEqual(noteCount('x'.repeat(1201)), { text: '1,201 of 1,200 characters', warn: true });
  assert.equal(draftFrom('## **Run** the `tests`:\nwith just').title, 'Run the tests');
  assert.equal(draftFrom('One. Two.').title, 'One');
  assert.ok(draftFrom('word '.repeat(40)).title.length <= 61);
  assert.deepEqual(draftFrom(''), { title: '', body: '' });
});

test('an import says what it added, what it left out and what to look at', () => {
  assert.deepEqual(importText({ added: 2, double: 0, flagged: 0, refused: [] }), { text: '2 notes added.', kind: 'info' });
  const r = importText({ added: 1, double: 1, flagged: 1, refused: [{ title: 'Key', reason: 'A secret.' }] });
  assert.equal(r.kind, 'warn');
  assert.match(r.text, /1 note added, 1 already here\. 1 note reads like instructions.*Left out: “Key” \(A secret\.\)/);
});

// ---- the proposed note -----------------------------------------------------------------------

test('the card and the bar show the exact note, where it goes and what was read before it', () => {
  const plain = proposalView(about);
  assert.match(plain.notes[0].text, /future chats in owls are given this text/);
  assert.ok(plain.notes.every((n) => !n.warn));
  assert.match(plain.notes[1].text, /had read no files, command output, plug-in results/);
  const risky = proposalView({ ...about, body: 'a\u202eb', readInReply: ['files in the workspace', 'the plug-in Library'], readEarlier: ['command output'], copiedFrom: 'README.md', flagged: true });
  assert.equal(risky.body, 'a\\u{202e}b', 'nothing in it is hidden');
  const said = risky.notes.filter((n) => n.warn).map((n) => n.text).join('\n');
  assert.match(said, /read files in the workspace and the plug-in Library/);
  assert.match(said, /Earlier in this chat the model read command output/);
  assert.match(said, /word for word in README\.md/);
  assert.match(said, /instructions to a model/);

  const lookup = ask({ readInReply: ['the plug-in Library'] });
  assert.equal(askKind(lookup), 'memory');
  assert.equal(askTitle(lookup), 'Remember “Tests”');
  assert.equal(askWhere(lookup), about.body, 'the bar has the whole text');
  assert.ok(askNotes(lookup).some((t) => t.includes('the plug-in Library')));
  assert.match(pausedText(lookup), /save or deny the note/);
  assert.match(askAnnouncement(askTitle(lookup), 'memory'), /save a note for future chats/);
  assert.deepEqual(askScopeButtons('remember', lookup.scope).map((b) => [b.scope, b.label]), [['once', 'Save this memory']]);
  assert.equal(answeredText('once', 'memory'), 'Saving it…');
  assert.match(decisionLine({ tool: 'remember', decision: 'ask', rule: 'memoryProposal' }), /every note for memory needs your approval/);
});

test('the card offers Deny and Save only, and answers for this note once', async () => {
  const restore = installDom();
  try {
    const card = askCard({ ...ask({ flagged: true }, 'card1'), timeoutSecs: 1 });
    document.body.append(card);
    assert.equal(card.querySelector('.ask-sent-head').textContent, 'Tests');
    assert.equal(card.querySelector('.mem-proposal-text').textContent, about.body);
    assert.match(card.textContent, /Save this note to memory\?/);
    assert.match(card.textContent, /owls · D:\\owls/);
    assert.match(card.querySelector('.set-note-warn').textContent, /instructions to a model/);
    assert.deepEqual(card.querySelectorAll('button').map((b) => b.textContent), ['Deny', 'Save this memory']);
    const answers = [];
    card.addEventListener('observatory:lookup-answer', (e) => answers.push(e.detail));
    buttonNamed(card, 'Save this memory').click();
    buttonNamed(card, 'Deny').click();
    assert.deepEqual(answers.map((a) => [a.lookupId, a.allow, a.scope]), [['card1', true, 'once']]);
    await new Promise((resolve) => setTimeout(resolve, 1100)); // its countdown ends, and with it its timer
    card.remove();
  } finally {
    restore();
  }
});

test('the chip and its dialog say whether the note was saved', () => {
  const saved = { id: 'x', tool: 'remember', ok: true, status: 'done', summary: 'Saved to memory: Tests', output: 'Saved for future chats in this project.', memory: { ...about, saved: true } };
  assert.equal(lookupChipText(saved), 'Saved to memory: Tests');
  assert.equal(lookupChipText({ ...saved, ok: false, summary: 'Not saved: you chose Deny' }), 'Note not saved (denied)');
  assert.equal(lookupTitle({ ...saved, ok: false }), 'Note for memory (not saved)');
  const restore = installDom();
  try {
    lookupDialog(saved);
    const text = document.body.textContent;
    assert.match(text, /Run just test\./);
    assert.match(text, /The model was told:/);
    assert.doesNotMatch(text, /If you save it/);
  } finally {
    restore();
  }
});

// ---- under a reply, What was sent, the meter ---------------------------------------------------

const record = { scopes: [{ id: PROJECT, name: 'owls' }], budget: 2400, message: '[Observatory] Notes', sentChars: 19, quiet: false,
  memories: [{ scope: PROJECT, scopeName: 'owls', id: '1', title: 'Tests', text: 'Run just test.', pinned: true },
    { scope: PROJECT, scopeName: 'owls', id: '2', title: 'Style', text: 'Short.', keywordMatch: true, embeddingMatch: true }] };

test('a reply lists the notes it used and opens each as it was sent', () => {
  const restore = installDom();
  try {
    assert.equal(memoryUsed(undefined), null);
    assert.equal(memoryUsed({ memories: [], note: 'No saved note matched this message.', quiet: true }), null, 'nothing worth saying');
    assert.match(memoryUsed({ memories: [], note: 'Memory was not used: another computer.', quiet: false }).textContent, /another computer/);
    const row = memoryUsed({ ...record, note: '1 pinned note did not fit.' });
    assert.equal(row.querySelector('summary').textContent, 'Memories used: 2');
    const items = row.querySelectorAll('button');
    assert.deepEqual(items.map((b) => b.textContent), ['Tests · owls · pinned', 'Style · owls · found by meaning and by keywords']);
    assert.match(row.textContent, /did not fit/);
    items[0].click();
    assert.equal(document.body.querySelector('.preview-text').textContent, 'Run just test.');
  } finally {
    restore();
  }
});

test('What was sent, the meter and backups count memory', () => {
  const view = sentView({ rounds: [], memory: record });
  assert.equal(view.memory.message, record.message);
  assert.deepEqual(view.memory.names, ['owls']);
  assert.equal(sentView({ rounds: [] }).memory, null);
  assert.equal(memoryUsedView(null), null);
  assert.ok(PART_LABELS.some(([key]) => key === 'memory'));
  const base = { chatId: 'a', model: 'm', draft: '', attachments: [], messages: [] };
  assert.notEqual(estimateKey({ ...base, memory: { about: true } }), estimateKey({ ...base, memory: { about: false } }));
  assert.match(countsText({ chats: 1, memory: 2, bytes: 1 }), /2 memory files/);
  assert.equal(storeRows({ stores: [{ store: 'memory', backup: 1, here: 0, added: 1 }] })[0].label, 'Memory');
});

// ---- "Remember this" -----------------------------------------------------------------------------

test('Remember this takes the selected part, or the whole reply, and is there only with a handler', () => {
  const restore = installDom();
  try {
    const asked = [];
    const handlers = { modelBlocker: () => null };
    const reply = { id: 'm1', role: 'assistant', content: 'The whole reply.' };
    const chat = { id: 'c1', title: 'A', messages: [{ id: 'q', role: 'user', content: 'Hi' }, reply] };
    const find = (view) => view.el.querySelectorAll('.msg-remember');
    assert.equal(find(new ChatView(structuredClone(chat), handlers)).length, 0);
    const view = new ChatView(structuredClone(chat), { ...handlers, remember: (_, msg, text) => asked.push([msg.id, text]) });
    const [b] = find(view);
    assert.equal(b.getAttribute('aria-label'), 'Remember this');
    b.click();
    const inside = view.el.querySelector('.msg-remember').parentNode;
    let selection = { isCollapsed: false, anchorNode: inside, focusNode: inside, toString: () => ' whole ' };
    window.getSelection = () => selection;
    b.dispatchEvent(new Event('pointerdown'));
    selection = { isCollapsed: true };
    b.click();
    b.click();
    assert.deepEqual(asked, [['m1', 'The whole reply.'], ['m1', 'whole'], ['m1', 'The whole reply.']]);
  } finally {
    restore();
  }
});

test('the button is hidden while memory is off, and the page saves with the reply’s ids', () => {
  const read = (p) => readFileSync(new URL(`../${p}`, import.meta.url), 'utf8');
  assert.match(read('css/tools.css'), /:root:not\(\[data-memory-on\]\) \.msg-remember \{ display: none; \}/);
  const page = read('js/pages/chat.js');
  assert.match(page, /toggleAttribute\('data-memory-on', memoryOn\(s\)\)/);
  assert.match(page, /memorySave\(\{ \.\.\.note, chatId, messageId: msg\.id \}\)/);
});

test('the form saves nothing until Save, and a refusal keeps what was typed', async () => {
  const restore = installDom();
  try {
    const calls = [];
    let refuse = true;
    const done = noteForm({
      title: 'Remember this', scopes: [scope(PROJECT, 'owls'), scope('about', 'About me')], note: { title: 'Tests', body: 'Run just test.' },
      save: async (v) => {
        calls.push(v);
        if (refuse) throw new Error('It looks like this holds a password.');
        return { id: '1' };
      },
    });
    const form = document.body.querySelector('form');
    const submit = () => form.dispatchEvent(new Event('submit', { cancelable: true }));
    assert.equal(calls.length, 0);
    form.querySelector('select').value = 'about';
    submit();
    await settle();
    assert.match(form.querySelector('.set-note-error').textContent, /holds a password/);
    assert.equal(form.querySelector('textarea').value, 'Run just test.');
    refuse = false;
    submit();
    await settle();
    assert.deepEqual(await done, { id: '1' });
    assert.deepEqual(calls[1], { scope: 'about', title: 'Tests', body: 'Run just test.' });
    const closed = noteForm({ title: 'New note', scopes: [scope('about', 'About me')], save: () => assert.fail('not saved') });
    document.body.querySelectorAll('dialog').at(-1).close();
    assert.equal(await closed, null);
  } finally {
    restore();
  }
});

// ---- Library › Memory ------------------------------------------------------------------------------

function tab(scopes, memory = {}, more = {}) {
  const saves = [];
  const calls = [];
  const panel = document.createElement('div');
  document.body.append(panel);
  const settings = {
    current: { memory: { ...MEMORY_DEFAULTS, ...memory } },
    save: async (changes) => {
      saves.push(changes);
      Object.assign(settings.current, changes);
    },
    api: {
      memoryList: async () => structuredClone({ scopes, damaged: [], maxTitle: 120, maxBody: 1200, ...more.list }),
      memoryPin: async (...a) => { calls.push(['pin', ...a]); },
      memoryDelete: async (...a) => { calls.push(['delete', ...a]); },
      memoryForget: async (...a) => { calls.push(['forget', ...a]); return 2; },
      memoryExport: async (id) => ({ path: `D:\\exports\\${id}.md` }),
      memoryImport: async () => ({ cancelled: true }),
      memorySave: async (n) => { calls.push(['save', n]); return { id: '9', ...n }; },
      ...more.api,
    },
  };
  return { panel, settings, saves, calls, page: buildMemoryTab(panel, settings) };
}

const dialog = () => document.body.querySelectorAll('dialog').at(-1);
const accept = () => dialog().querySelector('form').dispatchEvent(new Event('submit', { cancelable: true }));

test('every switch starts off, says its default and saves only itself; proposing needs project notes', async () => {
  const restore = installDom();
  try {
    const { panel, saves, settings, page } = tab([scope('about', 'About me')]);
    const boxes = panel.querySelectorAll('input').filter((i) => i.type === 'checkbox');
    assert.deepEqual(boxes.map((b) => [b.checked, b.disabled]), [[false, false], [false, false], [false, true]]);
    assert.equal(panel.querySelectorAll('.reset-default').filter((d) => /in use/.test(d.textContent)).length, 4);
    boxes[1].checked = true;
    boxes[1].dispatchEvent(new Event('change'));
    await settle();
    assert.deepEqual(saves[0], { memory: { ...MEMORY_DEFAULTS, project: true } });
    assert.equal(boxes[2].disabled, false);
    const number = panel.querySelectorAll('input').find((i) => i.type === 'number');
    number.value = '900';
    number.dispatchEvent(new Event('change'));
    await settle();
    assert.equal(saves[1].memory.answerTokens, 900);
    const reset = panel.querySelectorAll('.reset-btn').at(-1);
    assert.equal(reset.hidden, false);
    reset.click();
    await settle();
    assert.equal(saves[2].memory.answerTokens, 600);
    assert.equal(saves[2].memory.project, true);
    settings.current = null;
    page.sync();
    assert.ok(boxes.every((b) => b.disabled));
  } finally {
    restore();
  }
});

test('notes show their origin, use and flag; search, pin, delete, export and forget work', async () => {
  const restore = installDom();
  try {
    const opened = [];
    const t = tab([
      scope('about', 'About me', [note(1, 'Style', 'Short answers.', { flagged: true, lastUsedAt: '2026-12-24T10:00:00.000Z', usedIn: [{ id: 'c1', title: 'Build', at: '2026-12-24T10:00:00.000Z' }, { id: 'c2', title: null, at: '2026-12-23T10:00:00.000Z' }] })]),
      scope(PROJECT, 'owls', [note(2, 'Tests', '<b>just</b> test')]),
    ]);
    window.addEventListener('observatory:open-chat', (e) => opened.push(e.detail.id));
    await t.page.refresh();
    const [mine, owls] = t.panel.querySelectorAll('.know-item');
    assert.match(mine.textContent, /Reads like instructions/);
    assert.match(mine.textContent, /Written by you · 1 Dec 2026 · Last used 24 Dec 2026 · 2 chats/);
    assert.match(mine.textContent, /a chat that was deleted/);
    buttonNamed(mine, 'Build').click();
    assert.deepEqual(opened, ['c1']);
    assert.equal(owls.querySelector('.mem-note-body').textContent, '<b>just</b> test', 'text, never HTML');

    const search = t.panel.querySelector('.mem-search');
    search.value = 'just';
    search.dispatchEvent(new Event('input'));
    assert.deepEqual([mine.hidden, owls.hidden, owls.open], [true, false, true]);
    search.value = 'zebra';
    search.dispatchEvent(new Event('input'));
    assert.match(t.panel.querySelector('.know-empty').textContent, /No note has all of those words/);
    search.value = '';
    search.dispatchEvent(new Event('input'));

    buttonNamed(owls, 'Pin').click();
    await settle();
    assert.deepEqual(t.calls.at(-1), ['pin', PROJECT, 2, true]);
    buttonNamed(owls, 'Delete').click();
    assert.match(dialog().textContent, /“Tests” is deleted for good/);
    assert.equal(t.calls.length, 1, 'not before it is confirmed');
    accept();
    dialog().close();
    await settle();
    assert.deepEqual(t.calls.at(-1), ['delete', PROJECT, 2]);
    buttonNamed(owls, 'Export…').click();
    await settle();
    assert.match(owls.textContent, /Exported to D:\\exports/);
    buttonNamed(owls, 'Forget everything…').click();
    assert.match(dialog().textContent, /Forget everything for owls\?/);
    dialog().close();
    await settle();
    assert.equal(t.calls.at(-1)[0], 'delete', 'cancelled');
    buttonNamed(t.panel, 'Delete all…').click();
    accept();
    dialog().close();
    await settle();
    assert.deepEqual(t.calls.at(-1), ['forget', null]);
  } finally {
    restore();
  }
});

test('empty, unreadable, newer and damaged states say what to do', async () => {
  const restore = installDom();
  try {
    const empty = tab([scope('about', 'About me')]);
    await empty.page.refresh();
    assert.match(empty.panel.querySelector('.know-empty').textContent, /Nothing is remembered yet.*Settings › Developer/);
    assert.equal(buttonNamed(empty.panel, 'Delete all…').disabled, true);
    assert.equal(buttonNamed(empty.panel, 'Export…').disabled, true);

    const newer = tab([scope('about', 'About me', [], { state: 'newer', reason: 'Saved by a newer version.' })], {}, { list: { damaged: ['about.damaged-1.json'] } });
    await newer.page.refresh();
    assert.match(newer.panel.textContent, /Saved by a newer version\./);
    assert.match(newer.panel.textContent, /1 damaged file put aside.*about\.damaged-1\.json/);
    assert.equal(buttonNamed(newer.panel, 'Add a note').disabled, true);
    assert.equal(buttonNamed(newer.panel, 'Delete all…').disabled, false);

    const broken = tab([], {}, { api: { memoryList: async () => { throw new Error('The memory folder could not be listed.'); } } });
    await broken.page.refresh();
    assert.match(broken.panel.querySelector('.set-note-error').textContent, /could not be listed/);
    assert.equal(buttonNamed(broken.panel, 'New note').disabled, true);
  } finally {
    restore();
  }
});

test('a new note goes where it was asked for and an edit keeps its id', async () => {
  const restore = installDom();
  try {
    const t = tab([scope('about', 'About me'), scope(PROJECT, 'owls', [note(2, 'Tests', 'just test')]), scope('f'.repeat(24), 'old', [], { current: false })]);
    await t.page.refresh();
    buttonNamed(t.panel, 'New note').click();
    await settle();
    assert.equal(dialog().querySelectorAll('option').length, 2, 'not a project that is closed');
    const [title] = dialog().querySelectorAll('input');
    title.value = 'Rule';
    dialog().querySelector('textarea').value = 'Two reviews.';
    accept();
    await settle();
    assert.deepEqual(t.calls.at(-1), ['save', { scope: 'about', title: 'Rule', body: 'Two reviews.' }]);
    buttonNamed(t.panel, 'Edit').click();
    dialog().querySelector('textarea').value = 'just test all';
    accept();
    await settle();
    assert.deepEqual(t.calls.at(-1), ['save', { scope: PROJECT, title: 'Tests', body: 'just test all', id: 2 }]);
  } finally {
    restore();
  }
});
