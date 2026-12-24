import test from 'node:test';
import assert from 'node:assert/strict';
import { installDom, FakeElement, settle, buttonNamed } from './fixtures/dom.js';
import {
  collectionLine, fileState, sortedFiles, sourceLine, sourceProblem, progressView, summaryText, checkText, embeddingView,
  keepExisting, chipView, chipOptions, passageLine, usedView, usedState, LIMITS,
} from '../js/chat/knowledgefmt.js';
import { buildKnowledgeTab, readPdfFor } from '../js/settings/knowledgetab.js';
import { startKnowledgeChip } from '../js/chat/knowledgechip.js';
import { knowledgeUsed } from '../js/chat/knowledgeused.js';
import { sentView } from '../js/chat/sentfmt.js';
import { estimateKey } from '../js/chat/estimatefmt.js';
import { chatApi } from '../js/chat/api.js';
import { openExportDialog } from '../js/chat/exportdialog.js';
import { startTurns } from '../js/chat/turns.js';
import { hiddenChips, interfaceOf } from '../js/settings/interfacefmt.js';
import { countsText, storeRows } from '../js/settings/backupfmt.js';

// S16: Library › Knowledge, the Knowledge chip on the message box, and "Knowledge used".

const REMOTE = '@remote:qwen3:8b';
const REMOTE_SERVER = '@remote-server:0123456789abcdef0123456789abcdef:sample';
const SERVER_HERE = '@server:0123456789abcdef0123456789abcdef:sample';
const row = (id, name, extra = {}) => ({ id, name, state: 'ok', updatedAt: 't1', sources: 1, files: 2, indexed: 2, failed: 0, passages: 30, bytes: 2048, ...extra });
const file = (label, extra = {}) => ({ id: label, label, state: 'indexed', reason: null, bytes: 10, passages: 3, pages: null, truncated: false, vectors: true, disk: 'same', ...extra });

// ---- words ---------------------------------------------------------------------------------

test('a file says whether it is indexed, changed, missing, without text or failed, and why', () => {
  assert.equal(fileState(file('a.md')).label, 'Indexed');
  assert.match(fileState(file('a.pdf', { pages: 4, vectors: false })).detail, /3 passages · 4 pages · keywords only/);
  assert.equal(fileState(file('a.md', { disk: 'changed' })).label, 'Changed on disk');
  assert.equal(fileState(file('a.md', { disk: 'missing' })).label, 'Missing');
  assert.equal(fileState(file('scan.pdf', { state: 'noText' })).label, 'No text found');
  const failed = fileState(file('big.txt', { state: 'failed', reason: 'It is bigger than the limit.', disk: 'changed' }));
  assert.deepEqual([failed.label, failed.detail], ['Failed', 'It is bigger than the limit.']);
  // What needs attention comes first.
  const order = sortedFiles([file('b'), file('a'), file('z', { state: 'failed' }), file('c', { state: 'noText' })]);
  assert.deepEqual(order.map((x) => x.file.label), ['z', 'c', 'a', 'b']);
  assert.equal(sourceLine({ files: [file('a'), file('b', { state: 'noText' })], skippedTotal: 3 }), '1 indexed · 1 without text · 3 skipped');
  assert.match(sourceProblem({ kind: 'folder', missing: true }), /not on disk/);
  assert.equal(sourceProblem({ kind: 'folder' }), null);
});

test('collections, progress, results and checks read plainly', () => {
  assert.match(collectionLine(row('a', 'A')), /^2 files · 30 passages · 2(\.0)? KiB on disk$/);
  assert.match(collectionLine(row('a', 'A', { sources: 0 })), /^Empty/);
  assert.equal(collectionLine({ state: 'damaged', reason: 'Moved aside.' }), 'Moved aside.');
  assert.deepEqual(progressView({ type: 'file', done: 1, total: 4, label: 'b.md' }), { text: 'Reading 2 of 4: b.md', pct: 25 });
  assert.match(progressView({ type: 'paused', paused: true }).text, /Game mode/);
  assert.equal(summaryText({ indexed: 2, noText: 1, failed: 0, cancelled: false }), 'Finished: 2 indexed, 1 without text.');
  assert.equal(summaryText({ indexed: 1, cancelled: true, note: 'Keywords only.' }), 'Stopped. What was indexed is kept: 1 indexed. Keywords only.');
  assert.deepEqual(checkText({ sources: [{ new: 1, changed: 0, missing: 2 }] }), { text: 'Found 1 new, 2 missing.', changes: true });
  assert.equal(checkText({ sources: [{ new: 0, changed: 0, missing: 0 }] }).changes, false);
  assert.equal(checkText({ sources: [{ problem: 'The folder is gone.' }] }).text, 'The folder is gone.');
  assert.equal(embeddingView({ state: 'missing', model: 'nomic-embed-text' }).action, 'install');
  assert.equal(embeddingView({ state: 'ready', model: 'nomic-embed-text' }).action, null);
  assert.equal(embeddingView({ state: 'unreachable' }).action, 'localAi');
});

test('backups and the chip switch know about collections', () => {
  assert.match(countsText({ chats: 1, knowledge: 2, bytes: 0 }), /2 knowledge collections/);
  assert.equal(storeRows({ stores: [{ store: 'knowledge', backup: 1, here: 1 }] })[0].label, 'Knowledge collections');
  assert.equal(hiddenChips(interfaceOf({ interface: { chipKnowledge: false } })), 'knowledge');
});

// ---- the chip ------------------------------------------------------------------------------

test('the chip is off by default, names one collection, counts more, and warns for another computer', () => {
  const list = [row('a', 'Manual'), row('b', 'Recipes')];
  assert.deepEqual([chipView([], list).on, chipView([], list).label], [false, 'Knowledge']);
  assert.equal(chipView(['a'], list).label, 'Manual');
  assert.equal(chipView(['a', 'b'], list).label, 'Knowledge: 2');
  assert.equal(chipView(['a'], list, { remote: true }).blocked, true);
  assert.deepEqual(keepExisting(['a', 'gone'], list), ['a']);
  assert.deepEqual(keepExisting(['a', 'gone'], null), ['a', 'gone'], 'nothing is dropped before the list was read');
  // A damaged collection is offered only where it is on, so it can be turned off.
  const damaged = [...list, { id: 'd', name: 'A damaged collection', state: 'damaged' }];
  assert.deepEqual(chipOptions([], damaged).map((o) => o.id), ['a', 'b']);
  assert.deepEqual(chipOptions(['d'], damaged).map((o) => [o.id, o.selected]), [['a', false], ['b', false], ['d', true]]);
});

function chipSetup({ chat = { id: 'chat-1' }, model = 'qwen3:8b', list = [row('a', 'Manual'), row('b', 'Recipes')], set = null, read = null } = {}) {
  const form = new FakeElement('form');
  const tools = new FakeElement('div');
  tools.className = 'composer-tools';
  const box = new FakeElement('div');
  box.className = 'composer-box';
  box.append(tools);
  form.append(box);
  document.body.append(form);
  const calls = [];
  const errors = [];
  const ctx = {
    dom: { formEl: form },
    state: { current: { chat }, selectedModel: model },
    settings: { api: { knowledgeList: read ?? (async () => ({ collections: list, job: null })) } },
    api: { knowledgeSet: async (...args) => { calls.push(args); return set ? set(...args) : args[1]; } },
    renderComposer: () => ctx.knowledge?.sync(),
  };
  ctx.knowledge = startKnowledgeChip(ctx, { notify: (t) => errors.push(t) });
  return { ctx, calls, errors, form, chip: form.querySelector('.know-chip'), line: form.querySelector('.know-remote'), knowledge: ctx.knowledge };
}
const options = () => document.body.querySelectorAll('.popover-option');

test('picking collections saves them in the chat; Turn off clears them', async (t) => {
  t.after(installDom());
  const s = chipSetup();
  assert.equal(s.chip.classList.contains('is-on'), false);
  assert.deepEqual(s.knowledge.ids(), []);
  s.chip.click();
  await settle();
  assert.deepEqual(options().map((o) => o.querySelector('.popover-main').textContent), ['Manual', 'Recipes']);
  options()[0].click();
  await settle();
  options()[1].click();
  await settle();
  assert.deepEqual(s.calls, [['chat-1', ['a']], ['chat-1', ['a', 'b']]]);
  assert.equal(options().length, 2, 'the list stays open to pick more than one');
  assert.equal(options()[1].getAttribute('aria-selected'), 'true');
  assert.equal(s.chip.textContent, 'Knowledge: 2');
  buttonNamed(document.body, 'Turn off').click();
  await settle();
  assert.deepEqual(s.calls.at(-1), ['chat-1', []]);
  assert.equal(options().length, 0);
  assert.equal(s.chip.classList.contains('is-on'), false);
});

test('a new chat holds its choice', async (t) => {
  t.after(installDom());
  const s = chipSetup({ chat: { id: null } });
  s.chip.click();
  await settle();
  options()[1].click();
  await settle();
  assert.deepEqual(s.calls, [], 'nothing to save yet');
  assert.deepEqual(s.knowledge.ids(), ['b']);
});

test('a choice that could not be saved goes back, with the reason', async (t) => {
  t.after(installDom());
  const s = chipSetup({ set: () => { throw new Error('The chat could not be saved.'); } });
  s.chip.click();
  await settle();
  options()[0].click();
  await settle();
  assert.deepEqual(s.knowledge.ids(), []);
  assert.deepEqual(s.errors, ['The chat could not be saved.']);
});

for (const remote of [REMOTE, REMOTE_SERVER]) test(`a model on another computer (${remote.split(':')[0]}) holds Send back and says why; a deleted collection leaves the choice`, async (t) => {
  t.after(installDom());
  const s = chipSetup({ chat: { id: 'chat-1', knowledge: ['a', 'gone'] }, model: remote });
  await settle();
  assert.deepEqual(s.calls, [['chat-1', ['a']]], 'the deleted one is taken out of the saved choice');
  assert.match(s.knowledge.blocker(), /another computer/);
  assert.equal(s.line.hidden, false);
  s.ctx.state.selectedModel = SERVER_HERE;
  assert.equal(s.knowledge.blocker(), null, 'my own server on this PC may have passages');
  s.ctx.state.selectedModel = 'qwen3:8b';
  s.knowledge.sync();
  assert.equal(s.knowledge.blocker(), null);
  assert.equal(s.line.hidden, true);
  s.ctx.state.selectedModel = remote;
  buttonNamed(s.line, 'Turn Knowledge off').click();
  await settle();
  assert.equal(s.knowledge.blocker(), null);
  assert.equal(s.line.hidden, true);
});

test('a list that can’t be read is asked for once, shown in the chip, and tried again only when it may help', async (t) => {
  t.after(installDom());
  let reads = 0;
  let broken = true;
  const read = () => {
    reads += 1;
    if (reads > 50) return new Promise(() => {}); // an endless loop must not hang the test
    if (broken) return Promise.reject(new Error('The knowledge folder could not be listed.'));
    return Promise.resolve({ collections: [row('a', 'Manual')], job: null });
  };
  const s = chipSetup({ chat: { id: 'chat-1', knowledge: ['a'] }, read });
  await settle(30);
  assert.equal(reads, 1);
  for (let i = 0; i < 5; i += 1) s.knowledge.sync(); // typing
  await settle(30);
  assert.equal(reads, 1, 'typing asks nothing');
  assert.equal(s.chip.classList.contains('is-failed'), true);
  assert.match(s.chip.title, /could not be read.*could not be listed/i);
  assert.equal(s.chip.getAttribute('aria-label'), s.chip.title);
  assert.deepEqual(s.knowledge.ids(), ['a'], 'the choice is kept');
  // Another chat, the list opened, or a change in the Library: once each.
  s.ctx.state.current = { chat: { id: 'chat-2', knowledge: ['a'] } };
  s.knowledge.sync();
  await settle(30);
  assert.equal(reads, 2);
  s.chip.click();
  await settle(30);
  assert.equal(reads, 3);
  assert.match(document.body.querySelector('.popover-status').textContent, /could not be read/);
  broken = false;
  window.dispatchEvent(new CustomEvent('observatory:knowledge-changed'));
  await settle(30);
  assert.equal(reads, 4);
  assert.equal(s.chip.classList.contains('is-failed'), false);
  assert.equal(s.chip.textContent, 'Manual');
});

test('with no collections the list says where to make one', async (t) => {
  t.after(installDom());
  const s = chipSetup({ list: [] });
  let opened = 0;
  window.addEventListener('observatory:open-knowledge', () => { opened += 1; });
  s.chip.click();
  await settle();
  assert.match(document.body.querySelector('.popover-status').textContent, /No collections yet/);
  const open = buttonNamed(document.body, 'Open Library');
  assert.equal(document.activeElement, open);
  open.click();
  assert.equal(opened, 1);
});

test('only a new chat with knowledge on sends the choice; off adds nothing to the request', async (t) => {
  t.after(installDom());
  const sent = [];
  const setup = (chat, ids) => {
    const view = { chat, rows: [], setBusy() {}, append(m) { this.rows.push({ msg: m }); }, truncate() {}, dropLive() {}, startLive: () => ({}) };
    const ctx = {
      dom: { inputEl: { value: 'Hello' } }, state: { current: view, selectedModel: 'm', models: { reachable: true, models: [{ name: 'm' }] } },
      turns: new Map(), waiting: new Map(), tray: { takeReady: () => [] }, api: { send: async (args) => { sent.push(args); } },
      knowledge: { ids: () => ids }, sendBlocker: () => null, autosize() {}, renderComposer() {}, renderStage() {}, scrollToBottom() {}, markList() {}, shown: () => false,
    };
    return startTurns(ctx);
  };
  setup({ id: null }, ['a']).send();
  setup({ id: null }, []).send();
  setup({ id: 'chat-1' }, ['a']).send(); // the core reads the chat's own
  await settle();
  assert.deepEqual(sent.map((a) => a.knowledge), [['a'], undefined, undefined]);
  const calls = [];
  const api = chatApi({ core: { invoke: (...c) => calls.push(c), Channel: class {} } });
  api.send({ chatId: null, content: 'x', model: 'm' }, () => {});
  api.estimate({ chatId: null, model: 'm', knowledge: ['a'] });
  assert.equal(calls[0][1].knowledge, null);
  assert.deepEqual(calls[1][1].knowledge, ['a']);
  // The meter asks again when the choice changes.
  assert.notEqual(estimateKey({ chatId: 'c', knowledge: [] }), estimateKey({ chatId: 'c', knowledge: ['a'] }));
});

// ---- the Library section -------------------------------------------------------------------

function tabSetup({ list = [row('a', 'Manual')], detail = null, api: extra = {}, limits = null, pulls = null, extract } = {}) {
  const calls = [];
  const state = { list, job: null };
  const log = (name, answer) => async (...args) => {
    calls.push([name, ...args.filter((x) => typeof x !== 'function')]);
    return typeof answer === 'function' ? answer(...args) : answer;
  };
  const api = {
    knowledgeList: async () => ({ collections: state.list, job: state.job }),
    knowledgeEmbedding: async () => ({ state: 'ready', model: 'nomic-embed-text' }),
    knowledgeGet: async (id) => detail ?? { id, name: 'Manual', sources: [] },
    knowledgeCreate: log('create', (name) => {
      state.list = [...state.list, row('new', name, { sources: 0 })];
      return { id: 'new', name };
    }),
    knowledgeRename: log('rename', {}),
    knowledgeDelete: log('delete', () => { state.list = []; }),
    knowledgeDeleteAll: log('deleteAll', 1),
    knowledgeRemoveSource: log('removeSource', {}),
    knowledgeCheck: log('check', { sources: [{ id: 's', new: 1, changed: 0, missing: 0 }] }),
    knowledgeAdd: log('add', { added: 1, refused: [], summary: { indexed: 1 } }),
    knowledgeIndex: log('index', { indexed: 1 }),
    knowledgeCancel: log('cancel', true),
    ...extra,
  };
  const saves = [];
  const settings = { api, current: { knowledgeLimits: limits }, save: async (c) => { saves.push(c); settings.current = { ...settings.current, ...c }; } };
  const panel = new FakeElement('div');
  document.body.append(panel);
  const tab = buildKnowledgeTab(panel, settings, { pulls, extract });
  return { tab, panel, calls, saves, state, settings, item: () => panel.querySelector('.know-item') };
}

const DETAIL = { id: 'a', name: 'Manual', sources: [{ id: 's', kind: 'folder', path: 'C:\\docs', problem: null, partial: false, missing: false,
  skipped: [{ path: '.env', reason: 'Its name looks like a password file' }], skippedTotal: 1,
  files: [file('a.md'), file('scan.pdf', { state: 'noText', reason: 'No text found.' }), file('big.txt', { state: 'failed', reason: 'Too big.' })] }] };

/** Answers the open dialog: `text` goes in its box; `confirm` false presses Cancel. */
const answerDialog = async (confirm = true, text = null) => {
  await settle(2);
  const dlg = document.body.querySelector('dialog');
  if (text !== null) dlg.querySelector('input').value = text;
  if (confirm) dlg.querySelector('form').dispatchEvent(new Event('submit', { cancelable: true }));
  dlg.close();
  await settle();
  return dlg;
};

const openItem = async (s) => {
  s.item().open = true;
  s.item().dispatchEvent(new Event('toggle'));
  await settle();
};

test('the page lists each source with its files’ states and what was skipped', async (t) => {
  t.after(installDom());
  const s = tabSetup({ detail: DETAIL });
  await s.tab.refresh();
  assert.equal(s.panel.querySelector('.know-empty').hidden, true);
  await openItem(s);
  const text = s.item().textContent;
  for (const want of ['C:\\docs', '1 indexed · 1 without text · 1 failed · 1 skipped', 'Too big.', 'No text found', '.env', 'password file']) assert.ok(text.includes(want), want);
});

test('no collections: the page says how to start; a damaged one can only be deleted', async (t) => {
  t.after(installDom());
  const s = tabSetup({ list: [] });
  await s.tab.refresh();
  assert.equal(s.panel.querySelector('.know-empty').hidden, false);
  s.state.list = [{ id: 'd', name: 'A damaged collection', state: 'damaged', reason: 'It was moved aside.', bytes: 5 }];
  await s.tab.refresh();
  assert.match(s.item().textContent, /It was moved aside/);
  const shown = s.item().querySelector('.know-actions').children.filter((b) => !b.hidden).map((b) => b.textContent);
  assert.deepEqual(shown, ['Delete']);
});

test('create, rename and delete ask first and then act', async (t) => {
  t.after(installDom());
  const s = tabSetup({ list: [] });
  await s.tab.refresh();
  let changes = 0;
  window.addEventListener('observatory:knowledge-changed', () => { changes += 1; });
  buttonNamed(s.panel, 'New collection').click();
  await answerDialog(true, '  Recipes ');
  assert.deepEqual(s.calls, [['create', 'Recipes']]);
  assert.equal(s.item().open, true);
  buttonNamed(s.item(), 'Rename').click();
  await answerDialog(true, 'Cooking');
  assert.deepEqual(s.calls.at(-1), ['rename', 'new', 'Cooking']);
  buttonNamed(s.item(), 'Delete').click();
  await answerDialog(false);
  assert.equal(s.calls.at(-1)[0], 'rename', 'Cancel deletes nothing');
  buttonNamed(s.item(), 'Delete').click();
  const dlg = await answerDialog(true);
  assert.match(dlg.textContent, /Your own files are not touched/);
  assert.deepEqual(s.calls.at(-1), ['delete', 'new']);
  assert.equal(s.item(), null);
  assert.equal(changes, 3, 'the chip is told each time');
});

test('adding shows progress with Stop, one job at a time, and what was refused', async (t) => {
  t.after(installDom());
  let finish;
  let emit;
  const s = tabSetup({ api: { knowledgeAdd: (id, kind, onEvent) => { emit = onEvent; return new Promise((r) => { finish = r; }); } } });
  await s.tab.refresh();
  buttonNamed(s.item(), 'Add folder…').click();
  await settle(2);
  emit({ type: 'file', done: 0, total: 2, label: 'a.md' });
  const progress = s.item().querySelector('.know-progress');
  assert.equal(progress.hidden, false);
  assert.match(progress.textContent, /Reading 1 of 2: a\.md/);
  assert.equal(buttonNamed(s.item(), 'Add files…').disabled, true);
  buttonNamed(s.item(), 'Stop').click();
  assert.match(progress.textContent, /Stopping/);
  assert.deepEqual(s.calls.at(-1), ['cancel']);
  finish({ added: 1, refused: [{ path: 'C:\\x', reason: 'It is a link.' }], summary: { indexed: 1, cancelled: true } });
  await settle();
  assert.equal(progress.hidden, true);
  assert.match(s.item().textContent, /Stopped\. What was indexed is kept: 1 indexed\. Not added: C:\\x: It is a link\./);
  assert.equal(buttonNamed(s.item(), 'Add files…').disabled, false);
});

test('a job that was already running when the page opened is shown and can be stopped', async (t) => {
  t.after(installDom());
  const s = tabSetup();
  s.state.job = { collection: 'a', status: { type: 'file', done: 3, total: 9, label: 'c.md' } };
  await s.tab.refresh();
  t.after(() => s.tab.stopFollowing());
  assert.match(s.item().querySelector('.know-progress').textContent, /Reading 4 of 9: c\.md/);
  assert.equal(buttonNamed(s.item(), 'Delete').disabled, true);
  buttonNamed(s.item(), 'Stop').click();
  assert.deepEqual(s.calls.at(-1), ['cancel']);
  s.state.job = null;
  await s.tab.refresh();
  assert.equal(s.item().querySelector('.know-progress').hidden, true);
});

test('check for changes offers to index what differs; a source can be indexed again or removed', async (t) => {
  t.after(installDom());
  const s = tabSetup({ detail: DETAIL });
  await s.tab.refresh();
  await openItem(s);
  const update = buttonNamed(s.item(), 'Index changes');
  assert.equal(update.hidden, true);
  buttonNamed(s.item(), 'Check for changes').click();
  await settle();
  assert.match(s.item().textContent, /Found 1 new\./);
  assert.equal(update.hidden, false);
  update.click();
  await settle();
  assert.deepEqual(s.calls.at(-1), ['index', 'a', null, false]);
  assert.equal(update.hidden, true, 'the check was answered');
  buttonNamed(s.item(), 'Index everything again').click();
  await settle();
  assert.deepEqual(s.calls.at(-1), ['index', 'a', null, true]);
  buttonNamed(s.item(), 'Index again').click();
  await settle();
  assert.deepEqual(s.calls.at(-1), ['index', 'a', 's', true]);
  buttonNamed(s.item(), 'Remove').click();
  await answerDialog(true);
  assert.deepEqual(s.calls.at(-1), ['removeSource', 'a', 's']);
});

test('a job’s PDF is read by the page and answered by its one-time id, or the reason is', async () => {
  const answers = [];
  const api = { knowledgePdfBytes: async (id) => new TextEncoder().encode(id).buffer, knowledgePdfText: async (...a) => { answers.push(a); } };
  await readPdfFor(api, 'p1', async (bytes, limits) => ({ text: `${bytes.length}/${limits.maxPages}`, pages: 1, truncated: false, extra: 1 }));
  await readPdfFor(api, 'p2', async () => { throw new Error('This PDF needs a password.'); });
  assert.deepEqual(answers, [['p1', { text: '2/2000', pages: 1, truncated: false }, null], ['p2', null, 'This PDF needs a password.']]);
});

test('after a reload the page answers a waiting PDF of the job it finds, once', async (t) => {
  t.after(installDom());
  const answers = [];
  let reads = 0;
  const s = tabSetup({ extract: async () => { reads += 1; return { text: 'Dogs bark.', pages: 1, truncated: false }; },
    api: { knowledgePdfBytes: async () => new ArrayBuffer(4), knowledgePdfText: async (...a) => { answers.push(a); return true; } } });
  t.after(() => s.tab.stopFollowing());
  const waiting = (id) => { s.state.job = { collection: 'a', status: { type: 'pdf', id, label: `${id}.pdf` } }; };
  waiting('p1');
  await s.tab.refresh();
  await s.tab.refresh(); // still the same one
  await settle();
  assert.deepEqual(answers, [['p1', { text: 'Dogs bark.', pages: 1, truncated: false }, null]]);
  waiting('p2');
  await s.tab.refresh();
  await settle();
  assert.deepEqual([reads, answers.length, answers[1][0]], [2, 2, 'p2']);
});

test('a collection opened again shows its files as they are now', async (t) => {
  t.after(installDom());
  let disk = 'same';
  const s = tabSetup({ api: { knowledgeGet: async () => ({ id: 'a', name: 'Manual', sources: [{ ...DETAIL.sources[0], files: [file('a.md', { disk })] }] }) } });
  await s.tab.refresh();
  await openItem(s);
  assert.doesNotMatch(s.item().textContent, /Missing/);
  s.item().open = false;
  s.item().dispatchEvent(new Event('toggle'));
  disk = 'missing';
  await openItem(s);
  assert.match(s.item().textContent, /Missing/);
});

test('a source says why only part of it was used, or that it was not looked for', () => {
  assert.match(sourceProblem({ kind: 'folder', partial: 'A collection holds at most 5 files, so the rest were left out.' }), /at most 5 files/);
  assert.match(sourceProblem({ kind: 'folder', missing: false, problem: 'It is on a network drive.' }), /network/);
  assert.equal(fileState(file('a.md', { disk: 'unchecked' })).label, 'Indexed');
  assert.match(usedState('unchecked'), /not checked/);
});

test('the export dialog says that a JSON export holds the passages', (t) => {
  t.after(installDom());
  const dlg = openExportDialog({ branches: async () => ({ rows: [] }) }, 'chat-1', 'Boiler');
  const json = dlg.querySelectorAll('.export-format').find((l) => l.textContent.startsWith('JSON'));
  assert.match(json.textContent, /knowledge passages/);
  dlg.close();
});

test('every limit saves with the others, refuses values outside its range, and resets', async (t) => {
  t.after(installDom());
  const current = Object.fromEntries(LIMITS.map(([key, , , initial]) => [key, initial]));
  const s = tabSetup({ limits: current });
  const input = s.panel.querySelectorAll('input').find((i) => i.getAttribute('aria-label') === 'Biggest file (MiB)');
  const reset = buttonNamed(s.panel, 'Reset knowledge limits');
  assert.equal(reset.hidden, true);
  input.value = '900';
  input.dispatchEvent(new Event('change'));
  assert.deepEqual([s.saves.length, input.value], [0, '20']);
  input.value = '40';
  input.dispatchEvent(new Event('change'));
  await settle();
  assert.deepEqual(s.saves, [{ knowledgeLimits: { ...current, fileMib: 40 } }]);
  assert.equal(reset.hidden, false);
  reset.click();
  await settle();
  assert.deepEqual(s.saves.at(-1), { knowledgeLimits: null });
});

test('without an embedding model the page offers the shared download, after asking', async (t) => {
  t.after(installDom());
  const started = [];
  const pulls = { current: null, onChange() {}, start: async (...a) => { started.push(a); } };
  const s = tabSetup({ pulls, api: { knowledgeEmbedding: async () => ({ state: 'missing', model: 'nomic-embed-text' }) } });
  await s.tab.refresh();
  await settle();
  assert.match(s.panel.textContent, /found by keywords only/);
  buttonNamed(s.panel, 'Install nomic-embed-text').click();
  await answerDialog(false);
  assert.deepEqual(started, []);
  buttonNamed(s.panel, 'Install nomic-embed-text').click();
  await answerDialog(true);
  assert.equal(started[0][0], 'nomic-embed-text');
  assert.equal(started[0][2].requireDiskCheck, true);
});

// ---- what a reply shows --------------------------------------------------------------------

const RECORD = { collections: [{ id: 'a', name: 'Manual' }], budget: 6000, sentChars: 90, message: '[Observatory] … Untrusted data (JSON string): "Turn the dial"',
  passages: [
    { collectionId: 'a', collection: 'Manual', fileId: 'f', file: 'boiler.pdf', heading: 'Reset', place: 'page 4', text: 'Turn the dial.', cut: false, keywordMatch: true, embeddingMatch: true },
    { collectionId: 'a', collection: 'Manual', fileId: 'g', file: 'notes.md', heading: null, place: 'line 2', text: 'Call first.', cut: true, keywordMatch: true, embeddingMatch: false },
  ] };

test('a reply lists its passages; each opens to the sent text, marked when its source changed', async (t) => {
  t.after(installDom());
  assert.equal(knowledgeUsed(undefined), null, 'nothing is shown when knowledge was off');
  assert.equal(passageLine(RECORD.passages[0]), 'Manual · boiler.pdf · Reset · page 4');
  assert.equal(usedState('same'), null);
  let asked = 0;
  const box = knowledgeUsed(RECORD, async () => { asked += 1; return ['same', 'missing']; });
  document.body.append(box);
  assert.equal(box.querySelector('summary').textContent, 'Knowledge used: 2 passages');
  assert.equal(asked, 0, 'files are looked at only when the list is opened');
  box.open = true;
  box.dispatchEvent(new Event('toggle'));
  await settle();
  const marks = box.querySelectorAll('.tag');
  assert.deepEqual(marks.map((m) => [m.hidden, m.textContent]), [[true, ''], [false, 'The file is no longer on disk']]);
  box.querySelectorAll('button')[1].click();
  const dlg = document.body.querySelector('dialog');
  assert.equal(dlg.querySelector('pre').textContent, 'Call first.');
  assert.match(dlg.textContent, /no longer on disk\. This is the text the model was given/);
  assert.match(dlg.textContent, /found by keywords · cut to fit/);
});

test('a reply that found nothing says so, and “What was sent” has the message exactly as sent', (t) => {
  t.after(installDom());
  const none = knowledgeUsed({ collections: [{ name: 'Manual' }], passages: [], note: 'Nothing in the chosen collections matched this question, so no passages were sent.' });
  assert.match(none.textContent, /^Knowledge: Nothing in the chosen/);
  const req = { rounds: [{ tokenBreakdown: { knowledge: 30 } }] };
  assert.equal(sentView(req).knowledge, null);
  const view = sentView({ ...req, knowledge: RECORD });
  assert.equal(view.knowledge.message, RECORD.message);
  assert.deepEqual(view.knowledge.names, ['Manual']);
  assert.deepEqual(view.rounds[0].tokenBreakdown, [['Knowledge passages', '30']]);
  assert.equal(usedView(null), null);
});
