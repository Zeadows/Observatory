import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import {
  branchTreeRows, branchTreeHasChoice, branchTreeMove, branchFilesNotice, readSeenCommands, saveSeenCommands,
} from '../js/chat/branchfmt.js';
import { wireReplyControls } from '../js/chat/render.js';
import { replaySteps, replayMove, replayStepName, canReplay } from '../js/chat/replayfmt.js';
import { chatMarkdown } from '../js/chat/exportfmt.js';
import { startTurns } from '../js/chat/turns.js';

// S15: chat branches and replay (docs/architecture/2026-12-24-branching-and-replay.md).

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8');

/** The rows chat_branches sends for: a question, then two replies, the first followed by two edits. */
const ROWS = [
  { id: 'q1', parent: null, depth: 0, index: 1, count: 1, shown: true, role: 'user', text: 'First question', messages: 1, changes: 0 },
  { id: 'a1', parent: 0, depth: 1, index: 1, count: 2, shown: false, role: 'assistant', text: '## Reply one', messages: 1, changes: 2 },
  { id: 'q2', parent: 1, depth: 2, index: 1, count: 2, shown: false, role: 'user', text: 'Next', messages: 2, changes: 0 },
  { id: 'q3', parent: 1, depth: 2, index: 2, count: 2, shown: false, role: 'user', text: 'Next, edited', messages: 3, changes: 1 },
  { id: 'a2', parent: 0, depth: 1, index: 2, count: 2, shown: true, role: 'assistant', text: 'Reply two', messages: 1, changes: 0 },
];

test('tree rows say who, which version, how long and what is still on disk', () => {
  const rows = branchTreeRows(ROWS);
  assert.deepEqual(rows.map((r) => r.level), [1, 2, 3, 3, 2]);
  assert.equal(rows[0].name, 'You: First question. 1 message. Shown now');
  assert.equal(rows[1].title, 'Reply: Reply one');
  assert.equal(rows[1].meta, 'Version 1 of 2 · 1 message · 2 file changes not undone');
  assert.equal(rows[3].meta, 'Version 2 of 2 · 3 messages · 1 file change not undone');
  assert.equal(rows[1].name.includes('Shown now'), false);
  // Nothing to choose: no tree (the panel's empty state), and bad answers never throw.
  assert.equal(branchTreeHasChoice(rows), true);
  assert.equal(branchTreeHasChoice(branchTreeRows(ROWS.slice(0, 1))), false);
  for (const bad of [null, undefined, {}, [null, {}, { id: 3 }]]) assert.deepEqual(branchTreeRows(bad), []);
  const odd = branchTreeRows([{ id: 'x', parent: 7, text: null }]);
  assert.deepEqual([odd[0].parent, odd[0].level, odd[0].title], [null, 1, 'Reply: (no text)']);
});

test('the tree moves with the arrow keys as a tree does', () => {
  const rows = branchTreeRows(ROWS);
  const from = (i, key) => branchTreeMove(rows, i, key);
  assert.equal(from(0, 'ArrowDown'), 1);
  assert.equal(from(4, 'ArrowDown'), null);
  assert.equal(from(0, 'ArrowUp'), null);
  assert.equal(from(3, 'ArrowLeft'), 1, 'to the row it follows');
  assert.equal(from(0, 'ArrowLeft'), null);
  assert.equal(from(1, 'ArrowRight'), 2, 'to the first row after it');
  assert.equal(from(4, 'ArrowRight'), null);
  assert.equal(from(2, 'Home'), 0);
  assert.equal(from(2, 'End'), 4);
  assert.equal(from(2, 'a'), null);
});

test('files another version left on disk are named, with Undo or the reason', () => {
  assert.equal(branchFilesNotice(null), null);
  assert.equal(branchFilesNotice({ replies: [], more: 0, commands: 0 }), null);
  const reply = {
    messageId: 'a1', question: 'Fix it', canUndo: true, reason: null,
    files: [
      { path: 'C:\\p\\app.py', to: null, kind: 'modify' },
      { path: 'C:\\p\\app.py', to: null, kind: 'modify' },
      { path: 'C:\\p\\new.py', to: null, kind: 'create' },
      { path: 'C:\\p\\old.py', to: 'C:\\p\\lib\\old2.py', kind: 'move' },
    ],
  };
  const n = branchFilesNotice({ replies: [reply], more: 0, commands: 1 });
  // It is read from the saved records, not from the disk, so it doesn't claim more.
  assert.equal(n.title, 'Files on disk may include changes from another version of this chat (3 files)');
  assert.match(n.text, /Switching versions never changes files\. Another version also ran 1 command\./);
  assert.deepEqual(n.replies[0].files.map((f) => `${f.name} ${f.words}`), ['app.py changed', 'new.py added', 'old.py moved to old2.py']);
  assert.equal(n.replies[0].reason, '');
  const kept = branchFilesNotice({ replies: [{ ...reply, canUndo: false, reason: 'Changed later.' }], more: 0, commands: 1 });
  assert.equal(kept.replies[0].reason, 'Changed later.');
  assert.notEqual(kept.key, n.key, 'a closed notice comes back when there is something new to say');
  // Commands only: said without claiming any file changed.
  const ran = branchFilesNotice({ replies: [], more: 0, commands: 2 });
  assert.match(ran.title, /ran 2 commands/);
  assert.match(ran.text, /may include/);
  // Plug-in calls that may change files count like commands.
  const plug = branchFilesNotice({ replies: [], more: 0, commands: 0, pluginCalls: 1, commandReplies: ['a'] });
  assert.match(plug.title, /ran 1 plug-in call$/);
  assert.equal(branchFilesNotice({ replies: [], more: 0, commands: 0, pluginCalls: 1, commandReplies: ['a'] }, ['a']), null);
  assert.match(branchFilesNotice({ replies: [reply], more: 0, commands: 2, pluginCalls: 1 }).text, /2 commands and 1 plug-in call\. Undo can’t put back what a command or a plug-in changed/);
});

// ---- replay ------------------------------------------------------------------------------------

test('replay names a plug-in’s step, its approval and how it ended, with nothing hidden', () => {
  const plugin = { server: 'Library', tool: 'search', kind: 'read', outcome: 'ok', durationMs: 5, bytes: 3 };
  const lookup = { id: 'l1', tool: 'mcp__lib__search', plugin, args: { q: 'owls' }, ok: true, status: 'done', output: 'Owl' };
  const round = { textTo: 0, thinkingTo: 0, permissions: [{ lookupId: 'l1', decision: 'ask', answer: 'once', reason: 'plug-in' }],
    results: [{ tool: 'mcp__lib__search', lookupId: 'l1' }, { tool: 'mcp__lib__other', limit: 'not run', head: 'over the limit' }] };
  const { steps } = replaySteps({ role: 'assistant', content: 'Done.', lookups: [lookup], request: { rounds: [round, { textTo: 5, thinkingTo: 0, results: [] }] } });
  assert.deepEqual(steps.slice(1, 4).map((s) => s.title), ['Asked before: search (Library)', 'search (Library)', 'Not run: other (lib)']);
  assert.match(steps[2].note, /Library › search: answered in 5 ms/);
  assert.match(readFileSync(new URL('../js/chat/branchpanel.js', import.meta.url), 'utf8'), /l\.plugin \? visible\(l\.output/);
});

const lookup = (id, tool, more = {}) => ({ id, tool, status: 'done', ok: true, args: { path: 'a.txt' }, summary: `${tool} ${id}`, output: 'out', textAt: 0, ...more });
const change = (over = {}) => ({ kind: 'modify', path: 'C:\\p\\a.txt', applied: true, undone: false, task: 'r', steps: [1], diff: { text: '@@ -1 +1 @@\n-a\n+b', added: 1, removed: 1 }, ...over });

/** An agent reply over three requests: read; edit (asked) and a command; then the answer. */
function agentReply() {
  const texts = ['I will look.', '\n\nNow I change it.', '\n\nDone.'];
  const thoughts = ['Think 1. ', 'Think 2. ', 'Think 3.'];
  const end = (list, i) => list.slice(0, i + 1).join('').length;
  return {
    id: 'r', role: 'assistant', model: 'm', content: `${texts.join('')}\n\nNot verified: no tests ran.`, thinking: thoughts.join(''),
    lookups: [
      lookup('l1', 'read_file', { textAt: end(texts, 0) }),
      lookup('l2', 'edit_file', { textAt: end(texts, 1), change: change(), permission: { decision: 'ask', reason: 'Edits are asked.' } }),
      lookup('l3', 'run_command', { textAt: end(texts, 1), command: { program: 'cargo', args: ['test'], launched: true, exitCode: 0 } }),
      lookup('l4', 'run_command', { textAt: end(texts, 1), command: { program: 'cargo', args: ['check'], launched: true, exitCode: 1 } }),
    ],
    agent: { stop: 'notVerified', statusLine: 'Not verified: no tests ran.', verification: [{ kind: 'codeCheck', lookupId: 'l4' }] },
    request: {
      totalMs: 4200,
      rounds: [
        { textTo: end(texts, 0), thinkingTo: end(thoughts, 0), results: [{ tool: 'read_file', lookupId: 'l1' }], permissions: [{ lookupId: 'l1', decision: 'allow' }] },
        {
          textTo: end(texts, 1), thinkingTo: end(thoughts, 1), retries: [{ attempt: 1 }],
          results: [{ tool: 'edit_file', lookupId: 'l2' }, { tool: 'run_command', lookupId: 'l3' }, { tool: 'delete', limit: 'not run', head: 'Too many calls.' }],
          permissions: [{ lookupId: 'l2', decision: 'ask', answer: 'once', reason: 'Edits are asked.' }],
        },
        { textTo: end(texts, 2), thinkingTo: end(thoughts, 2), results: [], permissions: [] },
      ],
    },
  };
}

test('replay puts thinking, text, approvals, tools and checks in the order they happened', () => {
  const { steps, notes } = replaySteps(agentReply(), { state: 'ok', steps: [] });
  assert.deepEqual(notes, []);
  assert.deepEqual(steps.map((s) => s.kind), [
    'start', 'thinking', 'text', 'tool',
    'note', 'thinking', 'text', 'approval', 'change', 'command', 'note', 'command',
    'thinking', 'text', 'checks', 'end',
  ]);
  assert.deepEqual(steps.filter((s) => s.kind === 'thinking').map((s) => s.text), ['Think 1.', 'Think 2.', 'Think 3.']);
  assert.deepEqual(steps.filter((s) => s.kind === 'text').map((s) => s.text), ['I will look.', 'Now I change it.', 'Done.']);
  const asked = steps.find((s) => s.kind === 'approval');
  assert.equal(asked.text, 'You allowed it once.');
  assert.equal(asked.reason, 'Edits are asked.');
  assert.match(steps[10].title, /^Not run: Delete/);
  assert.equal(steps[11].lookup.id, 'l4', 'a check Observatory ran is placed by its text');
  assert.deepEqual(steps[14].lines, ['Fast code check: cargo check: exit 1', 'Not verified: no tests ran.']);
  assert.equal(steps[15].text, 'Not verified · Took 4.2 s');
});

test('replay says what an incomplete record leaves out', () => {
  // Saved before requests recorded where they ended: thinking once, steps by their place in the text.
  const old = agentReply();
  for (const r of old.request.rounds) { delete r.textTo; delete r.thinkingTo; }
  const before = replaySteps(old, { state: 'ok', steps: [] });
  assert.equal(before.steps.filter((s) => s.kind === 'thinking').length, 1);
  assert.equal(before.steps[1].text, 'Think 1. Think 2. Think 3.');
  assert.deepEqual(before.steps.filter((s) => s.lookup).map((s) => s.lookup.id), ['l1', 'l2', 'l3', 'l4']);
  assert.match(before.notes.join(' '), /all of its thinking is shown once/);
  // No request record at all.
  const none = agentReply();
  delete none.request;
  assert.match(replaySteps(none).notes[0], /no request record/);
  // The answer to an ask that isn't recorded is not made up.
  assert.match(replaySteps(none).steps.find((s) => s.kind === 'approval').text, /answer itself was not recorded/);
  // Only the summary was kept, a record cut short, and Undo records that are gone or damaged.
  const summary = agentReply();
  summary.request = { totalMs: 1, trimmed: 'Only the summary is kept.' };
  assert.match(replaySteps(summary).notes[0], /Only a summary/);
  const cut = agentReply();
  cut.request.trimmed = 'the starts of files were left out.';
  assert.match(replaySteps(cut).notes[0], /shortened: the starts of files/);
  const gone = replaySteps(agentReply(), { state: 'gone', steps: [] });
  assert.match(gone.notes[0], /Undo records of this reply were cleaned up/);
  assert.match(gone.steps.find((s) => s.kind === 'change').note, /can’t be undone/);
  assert.match(replaySteps(agentReply(), { state: 'damaged', steps: [] }).notes[0], /can’t be read/);
  // Changes undone since, refused steps, stopped replies, and nonsense.
  const undone = agentReply();
  undone.lookups[1].change = change({ undone: true });
  undone.stopped = true;
  const u = replaySteps(undone).steps;
  assert.equal(u.find((s) => s.kind === 'change').note, 'This change was undone later.');
  assert.match(u.at(-1).text, /^Stopped/);
  for (const bad of [null, {}, { lookups: 'x', request: 3, agent: null }]) {
    assert.deepEqual(replaySteps(bad).steps.map((s) => s.kind), ['start', 'end']);
  }
});

test('the scrubber steps with the keyboard and names each step', () => {
  assert.equal(replayMove(0, 5, 'ArrowRight'), 1);
  assert.equal(replayMove(4, 5, 'ArrowRight'), null);
  assert.equal(replayMove(0, 5, 'ArrowLeft'), null);
  assert.equal(replayMove(2, 5, 'Home'), 0);
  assert.equal(replayMove(2, 5, 'End'), 4);
  assert.equal(replayMove(2, 5, 'x'), null);
  assert.equal(replayStepName([{ title: 'A' }, { title: 'Thinking' }], 1), 'Step 2 of 2: Thinking');
  assert.equal(canReplay(agentReply()), true);
  assert.equal(canReplay({ role: 'assistant', content: 'hi' }), false);
  assert.equal(canReplay({ role: 'user', lookups: [{}] }), false);
});

test('replay and the tree can only read: no command there runs or changes anything', () => {
  const src = read('../js/chat/branchpanel.js');
  const calls = [...src.matchAll(/\bapi\.(\w+)/g)].map((m) => m[1]);
  assert.deepEqual([...new Set(calls)].sort(), ['branchFiles', 'branches', 'replay']);
  assert.equal(src.includes('innerHTML'), false);
  assert.equal(read('../js/chat/replayfmt.js').includes('invoke'), false);
});

// ---- export ------------------------------------------------------------------------------------

test('a Markdown export has the conversation shown, and other versions only when asked', () => {
  const m = (role, content) => ({ role, content });
  const chat = { title: 'T', model: 'm', messages: [m('user', 'First question'), m('assistant', 'Reply two')] };
  const content = [[m('user', 'First question')], [m('assistant', 'Reply one')], [m('user', 'Next')], [m('user', 'Next, edited')], [m('assistant', 'Reply two')]];
  const branches = ROWS.map((r, i) => ({ ...r, content: content[i] }));
  const plain = chatMarkdown(chat);
  assert.equal(plain.includes('Reply one'), false);
  assert.equal(chatMarkdown(chat, { branches: null }), plain);
  assert.equal(chatMarkdown(chat, { branches: branches.filter((r) => r.shown) }), plain, 'nothing hidden, nothing added');
  const all = chatMarkdown(chat, { branches });
  assert.ok(all.startsWith(plain.trimEnd()));
  assert.match(all, /# Other versions/);
  assert.match(all, /# Version 1 of 2, after “First question”\n\n## m\n\nReply one/);
  assert.match(all, /# Version 2 of 2, after “Reply one”/);
  for (const once of ['Reply one', 'Next, edited', 'Reply two']) {
    assert.equal(all.split(`\n${once}\n`).length, 2, `${once} is written once`);
  }
});

// ---- the page -----------------------------------------------------------------------------------

function pageStub(messages, api) {
  const saved = globalThis.document;
  const node = () => ({
    children: [], dataset: {}, classList: { add() {}, remove() {}, toggle() {} }, style: {},
    append() {}, remove() {}, setAttribute() {}, addEventListener() {}, querySelector: () => null, contains: () => false,
  });
  globalThis.document = { createElement: node, createElementNS: node, getElementById: () => null, querySelector: () => null, body: node(), activeElement: null };
  const log = [];
  const view = {
    chat: { id: 'c', messages }, rows: [], busy: false, el: node(), versions: {},
    setBusy(v) { this.busy = v; }, truncate(i) { log.push(`truncate ${i}`); }, restore() { log.push('restore'); },
    dropLive() {}, startLive: () => ({}), refresh() {}, load(list) { this.chat.messages = list; log.push(`load ${list.length}`); },
  };
  const ctx = {
    dom: { inputEl: { value: '' } }, turns: new Map(), waiting: new Map(), api,
    state: { current: view, selectedModel: 'm', models: { reachable: true, models: [{ name: 'm' }] } },
    renderComposer() {}, renderStage() {}, scrollToBottom() {}, markList() {}, shown: () => false, renderMeter() {}, updateJump() {},
    refreshList() {}, keepRowAt() {}, rowOffset: () => 0, scrollToMessage: (_, id) => log.push(`scroll ${id}`),
    devBar: { refresh: () => log.push('permissions') }, branches: { sync: () => log.push('sync') },
  };
  return { view, ctx, log, restore: () => { globalThis.document = saved; } };
}

test('Try again on an earlier reply names it; on the last one it answers the last question', async (t) => {
  const messages = [{ id: 'q1', role: 'user' }, { id: 'a1', role: 'assistant' }, { id: 'q2', role: 'user' }, { id: 'a2', role: 'assistant' }];
  const calls = [];
  const page = pageStub(messages, { regenerate: async (a) => { calls.push(a.messageId); } });
  t.after(page.restore);
  const turns = startTurns(page.ctx);
  turns.regenerate(page.view, messages[1]);
  assert.deepEqual([calls, page.log], [['a1'], ['truncate 1']]);
  page.ctx.turns.clear();
  page.view.busy = false;
  turns.regenerate(page.view, messages[3]);
  assert.deepEqual(calls, ['a1', null]);
});

test('showing a branch loads it, follows the permissions that ended, and waits for a running reply', async (t) => {
  const asked = [];
  const page = pageStub([{ id: 'q1', role: 'user' }], {
    showBranch: async (chat, id) => {
      asked.push(id);
      return { chat: { messages: [{ id: 'q0' }, { id }] }, versions: {}, permissionsNote: 'You will be asked again.' };
    },
  });
  t.after(page.restore);
  const turns = startTurns(page.ctx);
  page.view.busy = true;
  await turns.showBranch(page.view, 'a9');
  assert.deepEqual(asked, [], 'nothing is asked of the core while a reply is running');
  page.view.busy = false;
  await turns.showBranch(page.view, 'a9');
  assert.deepEqual(asked, ['a9']);
  assert.deepEqual(page.log, ['load 2', 'scroll a9', 'sync', 'permissions']);
  assert.equal(page.view.busy, false);
});

test('the panel, its button and the notice are named, and every class has a rule', () => {
  const html = read('../index.html');
  assert.match(html, /id="chat-branches"[^>]*aria-controls="branch-panel"[^>]*hidden/);
  assert.match(html, /id="branch-panel" aria-label="Branches"[^>]*hidden/);
  assert.match(html, /id="chat-files-notice" role="region" aria-label="[^"]+" hidden/);
  const css = read('../css/virtual.css');
  for (const cls of ['branch-row', 'branch-row-meta', 'branch-row-now', 'replay-step', 'replay-scrubber', 'replay-detail', 'files-notice-reply', 'export-versions']) {
    assert.match(css, new RegExp(`\\.${cls}[ ,{>.:\\[]`), cls);
  }
  // The scrubber and the tree say where they are.
  const src = read('../js/chat/branchpanel.js');
  for (const part of ["'aria-valuetext'", "'role', 'tree'", "'aria-level'", "'aria-current', 'step'"]) assert.ok(src.includes(part), part);
});

test('commands of another version are mentioned once for each reply that ran them', () => {
  const kept = new Map();
  const storage = { getItem: (k) => kept.get(k) ?? null, setItem: (k, v) => kept.set(k, v) };
  const report = (...ids) => ({ replies: [], more: 0, commands: ids.length, commandReplies: ids });
  const next = (r) => {
    const n = branchFilesNotice(r, readSeenCommands(storage));
    if (n) saveSeenCommands(storage, n.commandReplies);
    return Boolean(n);
  };
  assert.equal(next(report('a')), true);
  assert.equal(next(report('a')), false, 'not again in a later session');
  assert.equal(next(report('b')), true, 'the other version, seen from the first one');
  assert.equal(next(report('a')), false);
  assert.equal(next(report('a', 'c')), true, 'a reply that ran a command since');
  // Files left on disk are said each time, whatever was mentioned before.
  const files = [{ path: 'C:\\p\\a.txt', to: null, kind: 'modify' }];
  assert.ok(branchFilesNotice({ ...report('a'), replies: [{ messageId: 'a', files, canUndo: true }] }, ['a']));
  // Nothing readable or writable is not an error; the list stays bounded.
  assert.deepEqual(readSeenCommands(null), []);
  assert.deepEqual(readSeenCommands({ getItem: () => '{' }), []);
  saveSeenCommands({ getItem: () => null, setItem() { throw new Error('full'); } }, ['a']);
  saveSeenCommands(storage, Array.from({ length: 600 }, (_, i) => `r${i}`));
  assert.equal(readSeenCommands(storage).length, 500);
  assert.equal(readSeenCommands(storage).at(-1), 'r599');
});

test('links and code buttons work wherever a reply is drawn, Replay included', () => {
  const on = {};
  const done = [];
  wireReplyControls({ addEventListener: (type, fn) => { on[type] = fn; } }, {
    onLink: (l) => done.push(['link', l.href]), onCopy: (text) => done.push(['copy', text]), onPreview: (text) => done.push(['preview', text]),
  });
  const link = { href: 'x' };
  const block = { querySelector: () => ({ textContent: 'code' }) };
  const target = (hits) => ({ closest: (sel) => hits[sel] ?? null });
  let stopped = 0;
  const event = (hits, more = {}) => ({ target: target(hits), preventDefault: () => { stopped++; }, ...more });
  on.click(event({ 'a.md-link': link }));
  on.click(event({ '[data-copy="code"]': {}, '.md-code': block }));
  on.click(event({ '[data-preview="code"]': {}, '.md-code': block }));
  on.click(event({}));
  on.keydown(event({ 'a.md-link': link }, { key: 'Enter' }));
  on.keydown(event({ 'a.md-link': link }, { key: 'a' }));
  assert.deepEqual(done, [['link', 'x'], ['copy', 'code'], ['preview', 'code'], ['link', 'x']]);
  assert.equal(stopped, 2, 'a link never navigates the window');
  // Every place that draws a whole reply wires them; Replay marks its links as following files read.
  for (const file of ['replyactions.js', 'side.js', 'branchpanel.js']) assert.match(read(`../js/chat/${file}`), /wireReplyControls\(\w+, \{/, file);
  assert.match(read('../js/chat/branchpanel.js'), /box\.dataset\.readFiles = '1'/);
  assert.match(read('../js/chat/replyactions.js'), /if \(link\.closest\('\[data-read-files\]'\)\) return true;/);
});

const settle = async () => { for (let i = 0; i < 20; i++) await new Promise((r) => { setTimeout(r, 0); }); };

test('after a late refusal the page shows what the file has', async (t) => {
  const messages = [{ id: 'q1', role: 'user' }, { id: 'a1', role: 'assistant' }, { id: 'q2', role: 'user' }, { id: 'a2', role: 'assistant' }];
  let file = [messages[0]]; // the branch was saved, then the reply could not start
  let reads = 0;
  const refuse = async () => { throw new Error('Could not start the reply'); };
  const page = pageStub(messages, {
    regenerate: refuse,
    edit: refuse,
    get: async () => { reads++; return { chat: { messages: file.slice() }, versions: { q1: {} } }; },
  });
  t.after(page.restore);
  Object.assign(page.view, { cancelEdit() {}, append() {} });
  const turns = startTurns(page.ctx);
  turns.regenerate(page.view, messages[1]);
  await settle();
  assert.equal(reads, 1);
  assert.deepEqual(page.view.chat.messages.map((m) => m.id), ['q1']);
  assert.deepEqual(page.log, ['truncate 1', 'restore', 'load 1', 'sync', 'permissions']);
  assert.equal(page.view.busy, false);
  // The same for Edit.
  page.log.length = 0;
  file = [{ id: 'q9', role: 'user' }];
  turns.editMessage(page.view, page.view.chat.messages[0], 'changed');
  await settle();
  assert.deepEqual(page.view.chat.messages.map((m) => m.id), ['q9']);
  // Refused before anything was saved: the conversation is as it was, and is not drawn again.
  page.log.length = 0;
  turns.editMessage(page.view, page.view.chat.messages[0], 'changed');
  await settle();
  assert.deepEqual(page.log, ['truncate 0', 'restore']);
});

test('Replay shows what limited a command, and why it may have failed', async (t) => {
  const saved = globalThis.document;
  t.after(() => { globalThis.document = saved; });
  class Node {
    constructor(tag = 'div') {
      Object.assign(this, { tag, children: [], on: {}, dataset: {}, style: {}, hidden: true });
      this.classList = { add() {}, remove() {}, toggle() {}, contains: () => false };
    }
    append(...items) { this.children.push(...items); }
    prepend(...items) { this.children.unshift(...items); }
    replaceChildren(...items) { this.children = items; }
    addEventListener(type, fn) { this.on[type] = fn; }
    setAttribute() {}
    removeAttribute() {}
    scrollIntoView() {}
    focus() {}
    contains() { return false; }
    querySelector() { return null; }
    all() { return [this, ...this.children.flatMap((c) => (c instanceof Node ? c.all() : []))]; }
  }
  const byName = {};
  globalThis.document = {
    createElement: (tag) => new Node(tag), createElementNS: (_, tag) => new Node(tag),
    querySelector: (sel) => (byName[sel] ??= new Node()), getElementById: () => null, addEventListener() {}, activeElement: null,
  };
  const sandbox = {
    writesLimited: true, writable: ['.'], ownFolders: ['temp', 'cache'], sharedFolders: ['/dev/shm'], skipped: [], gaps: ['services'],
    alsoBlocked: [], redirected: [], readsLimited: false, network: 'kernel', mechanism: 'Landlock ABI 4 + seccomp', reason: null, hint: 'The limits may be why.',
  };
  const message = {
    id: 'r', role: 'assistant', content: '',
    lookups: [{ id: 'l1', tool: 'run_command', ok: true, status: 'done', textAt: 0, summary: 'Exit code 1', command: { program: 'cargo', args: ['build'], launched: true, status: 'exited', exitCode: 1, sandbox } }],
  };
  const { startBranchPanel } = await import('../js/chat/branchpanel.js');
  const panel = startBranchPanel({ api: { replay: async () => ({ message, undo: { state: 'none' } }) }, state: { current: null } });
  await panel.openReplay({ chat: { id: 'c' }, ensure: () => null }, message);
  const body = byName['#branch-body'];
  const texts = () => body.all().map((n) => n.textContent);
  body.all().find((n) => n.className?.includes('replay-command')).on.click();
  assert.ok(texts().some((x) => x?.startsWith('The system kept its changes inside the project folder')));
  assert.ok(texts().includes('The limits may be why.'));
});
