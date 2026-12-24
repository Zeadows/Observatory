// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// S6a: the virtualised chat list, windowed messages, find over placeholders and message versions.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import {
  ESTIMATE, listRows, estimateRow, offsetsOf, rowAt, windowOf, rangesWith, anchorAt, scrollFor, moveIndex,
} from '../js/chat/virtualfmt.js';
import { chatMarkdown } from '../js/chat/exportfmt.js';
import { WINDOW_MIN, estimateHeight, readsFiles, tailStart, stubLabel, workflowOrigin } from '../js/chat/msgwindow.js';
import { versionOf, versionLabel, versionName, versionNeighbour, versionKey, endVersions } from '../js/chat/versionfmt.js';
import { messagePieces, countMatches, findMatches } from '../js/chat/findfmt.js';
import { newTurn, applyEvent } from '../js/chat/stream.js';

const ui = join(dirname(fileURLToPath(import.meta.url)), '..');
const read = (p) => readFileSync(join(ui, p), 'utf8');

const groups = (sizes) => sizes.map((n, g) => ({
  label: `G${g}`,
  chats: Array.from({ length: n }, (_, i) => ({ id: `${g}-${i}`, title: `Chat ${g}-${i}` })),
}));

// ---- Virtual list maths ------------------------------------------------------------------

test('list rows: a heading per group, then its chats with their place in the group', () => {
  const rows = listRows(groups([2, 3]));
  assert.deepEqual(rows.map((r) => r.kind), ['group', 'chat', 'chat', 'group', 'chat', 'chat', 'chat']);
  assert.deepEqual(rows.filter((r) => r.kind === 'chat').map((r) => `${r.pos}/${r.size}`),
    ['1/2', '2/2', '1/3', '2/3', '3/3']);
  assert.equal(new Set(rows.map((r) => r.key)).size, rows.length, 'keys are unique');
  assert.deepEqual(listRows([]), []);
});

test('row heights are estimated until measured; offsets add up', () => {
  const rows = listRows(groups([2]));
  rows[2].chat.snippet = 'found here';
  assert.deepEqual(rows.map(estimateRow), [ESTIMATE.group, ESTIMATE.chat, ESTIMATE.snippet]);
  const off = offsetsOf(rows, estimateRow);
  assert.equal(off.length, 4);
  assert.equal(off[3], ESTIMATE.group + ESTIMATE.chat + ESTIMATE.snippet);
  assert.equal(rowAt(off, 0), 0);
  assert.equal(rowAt(off, ESTIMATE.group), 1);
  assert.equal(rowAt(off, 1e9), 2);
});

test('the window draws only rows near the view, even for 20,000 chats', () => {
  const rows = listRows(groups([20000]));
  const off = offsetsOf(rows, () => 40);
  const win = windowOf(off, 400000, 800, 600);
  assert.ok(win.end - win.start < 60, `drew ${win.end - win.start} rows`);
  assert.ok(off[win.start] <= 400000 - 600 && off[win.end] >= 400000 + 800 + 600 - 40);
  assert.deepEqual(windowOf(offsetsOf([], () => 40), 0, 500), { start: 0, end: 0 });
});

test('the focused row stays drawn: ranges merge the window and kept rows', () => {
  assert.deepEqual(rangesWith({ start: 10, end: 20 }, [500]), [[10, 20], [500, 501]]);
  assert.deepEqual(rangesWith({ start: 10, end: 20 }, [15, 20, -1]), [[10, 21]]);
  assert.deepEqual(rangesWith({ start: 0, end: 0 }, []), []);
});

test('scroll position survives a rebuild: anchored to a row, not a pixel', () => {
  const rows = listRows(groups([50]));
  const off = offsetsOf(rows, () => 40);
  const anchor = anchorAt(rows, off, 1010);
  assert.equal(anchor.delta, 10);
  // A new chat appears at the top: the anchored row moves down by one row.
  const more = listRows([{ label: 'G0', chats: [{ id: 'new' }, ...groups([50])[0].chats] }]);
  const off2 = offsetsOf(more, () => 40);
  assert.equal(scrollFor(anchor, more, off2), 1050);
  assert.equal(scrollFor({ key: 'c:gone', delta: 0 }, more, off2), null);
  assert.equal(anchorAt([], off2, 0), null);
});

test('keyboard movement skips headings and stops at both ends', () => {
  const rows = listRows(groups([2, 2]));   // 0:g 1:c 2:c 3:g 4:c 5:c
  assert.equal(moveIndex(rows, 2, 'ArrowDown'), 4);
  assert.equal(moveIndex(rows, 4, 'ArrowUp'), 2);
  assert.equal(moveIndex(rows, 1, 'ArrowUp'), 1);
  assert.equal(moveIndex(rows, 5, 'ArrowDown'), 5);
  assert.equal(moveIndex(rows, 4, 'Home'), 1);
  assert.equal(moveIndex(rows, 1, 'End'), 5);
  assert.equal(moveIndex(rows, 1, 'PageDown', 10), 5);
  assert.equal(moveIndex(rows, 5, 'PageUp', 2), 2);
  assert.equal(moveIndex(rows, 1, 'Enter'), -1);
  assert.equal(moveIndex(listRows([]), 0, 'ArrowDown'), -1);
});

test('the list keeps list semantics, a roving tab stop and its keys', () => {
  const src = read('js/chat/list.js');
  for (const s of ["'listitem'", "'aria-setsize'", "'aria-posinset'", "'role', 'list'", 'tabIndex', "'F2'", "'Delete'"]) {
    assert.ok(src.includes(s), `list.js keeps ${s}`);
  }
  assert.ok(!/innerHTML\s*=/.test(src), 'list.js never sets innerHTML');
});

// ---- Windowed messages -------------------------------------------------------------------

test('message heights are guessed from their text, files and status', () => {
  const short = estimateHeight({ role: 'user', content: 'hi' });
  const long = estimateHeight({ role: 'user', content: 'x'.repeat(900) });
  assert.ok(long > short);
  assert.ok(estimateHeight({ role: 'user', content: 'hi', attachments: [{ name: 'a' }] }) > short);
  assert.ok(estimateHeight({ role: 'assistant', content: 'a', error: 'x' })
    > estimateHeight({ role: 'assistant', content: 'a' }));
  assert.equal(estimateHeight(null), 60);
  assert.equal(WINDOW_MIN, 60);
});

test('placeholders keep the read-files mark of the message they stand for', () => {
  assert.equal(readsFiles({ role: 'user', attachments: [{ name: 'a.txt' }] }), true);
  assert.equal(readsFiles({ role: 'user', content: 'x' }), false);
  assert.equal(readsFiles({ role: 'assistant', lookups: [{}] }), true);
  assert.equal(readsFiles({ role: 'assistant' }), false);
  const src = read('js/chat/msgwindow.js');
  assert.ok(/if \(readsFiles\(msg\)\) el\.dataset\.readFiles = '1'/.test(src));
  assert.ok(!src.includes('aria-hidden'), 'placeholders stay reachable by a screen reader');
  assert.ok(src.includes("el.setAttribute('aria-label', stubLabel(msg, position));") && src.includes('el.tabIndex = -1;'),
    'placeholders are named and can take focus without adding a Tab stop');
  assert.ok(!/innerHTML|textContent\s*=/.test(src), 'placeholders never carry message text');
});

test('the drawn tail covers the last rows that fill the given height', () => {
  assert.equal(tailStart([100, 100, 100, 100], 250), 1);
  assert.equal(tailStart([100, 100], 1000), 0);
  assert.equal(tailStart([], 100), 0);
});

// ---- Find over placeholders --------------------------------------------------------------

test('a placeholder counts the same matches as its drawn message', () => {
  const msg = { role: 'assistant', thinking: 'think **alpha**', content: '# Alpha\n\n- alpha one\n- `alpha`\n\n| a | b |\n|---|---|\n| alpha | x |' };
  const pieces = messagePieces(msg);
  assert.ok(pieces.every((p) => !p.includes('**') && !p.includes('`')), 'Markdown marks are not text');
  assert.equal(countMatches(pieces, 'alpha'), 5);
  assert.equal(countMatches(messagePieces(msg, { reasoning: false }), 'alpha'), 4);
  assert.equal(countMatches(pieces, 'alpha', 2), 2, 'the cap holds');
  const user = { role: 'user', content: 'see alpha', attachments: [{ name: 'alpha.txt' }] };
  assert.deepEqual(messagePieces(user), ['alpha.txt', 'see alpha']);
  assert.deepEqual(messagePieces(null), []);
  assert.equal(findMatches('a b', 'a b').length, 1);
});

// ---- Versions ----------------------------------------------------------------------------

test('versions: label, accessible name and neighbours', () => {
  const versions = { m2: { index: 2, count: 3, ids: ['m1', 'm2', 'm3'] } };
  const v = versionOf(versions, 'm2');
  assert.equal(versionLabel(v), '2 / 3');
  assert.equal(versionName(v), 'Version 2 of 3');
  assert.equal(versionNeighbour(v, -1), 'm1');
  assert.equal(versionNeighbour(v, 1), 'm3');
  const first = versionOf({ m1: { index: 1, ids: ['m1', 'm2'] } }, 'm1');
  assert.equal(versionNeighbour(first, -1), null);
  assert.equal(versionKey(v), '2/3/m1,m2,m3');
  assert.equal(versionKey(null), '');
});

test('versions: missing or malformed info shows no control', () => {
  assert.equal(versionOf(null, 'a'), null);
  assert.equal(versionOf({}, 'a'), null);
  assert.equal(versionOf({ a: { ids: ['a'] } }, 'a'), null);
  assert.equal(versionOf({ a: { ids: 'a,b' } }, 'a'), null);
  assert.equal(versionOf({ a: { index: 9, ids: ['b', 'c'] } }, 'a'), null);
  assert.equal(versionOf({ a: { index: 9, ids: ['b', 'a'] } }, 'a').index, 2, 'a bad index falls back to the id');
});

test('the stream keeps the versions map from start and saved', () => {
  const t = newTurn();
  assert.equal(t.versions, null);
  const v1 = { a: { index: 2, count: 2, ids: ['x', 'a'] } };
  applyEvent(t, { type: 'start', chat: { id: 'c' }, versions: v1 }, 1);
  assert.deepEqual(t.versions, v1);
  applyEvent(t, { type: 'saved', message: { id: 'r' }, chat: { id: 'c' }, versions: 'bad' }, 2);
  assert.deepEqual(t.versions, v1, 'a malformed map is ignored');
  const v2 = {};
  applyEvent(t, { type: 'saved', message: { id: 'r' }, chat: { id: 'c' }, versions: v2 }, 3);
  assert.equal(t.versions, v2);
});

test('switching versions calls the registered command; the previewer knows it', () => {
  assert.ok(read('js/chat/api.js').includes("invoke('chat_version_switch', { chatId, messageId })"));
  assert.ok(read('../preview/mock.js').includes("case 'chat_version_switch'"));
  const view = read('js/chat/view.js');
  assert.ok(view.includes("'msg-versions'") || view.includes('msg-versions'), 'the control is drawn');
  assert.ok(view.includes('versionName'), 'the control has an accessible name');
});

// ---- Wiring ------------------------------------------------------------------------------

test('the new modules are bundled for the previewer in dependency order', () => {
  const order = read('../preview/bundle.py').match(/ORDER = \[([^\]]*)\]/s)[1];
  const at = (m) => order.indexOf(`'js/${m}'`);
  for (const m of ['chat/virtualfmt.js', 'chat/msgwindow.js', 'chat/versionfmt.js', 'selftest-history.js']) {
    assert.ok(at(m) >= 0, `${m} is bundled`);
  }
  assert.ok(at('chat/virtualfmt.js') < at('chat/list.js'));
  assert.ok(at('chat/msgwindow.js') < at('chat/view.js'));
  assert.ok(at('chat/versionfmt.js') < at('chat/view.js'));
  assert.ok(at('selftest-history.js') < at('selftest.js'));
});

test('the S6a stylesheet is linked and the shell hides only pages', () => {
  assert.ok(/<link rel="stylesheet" href="css\/virtual\.css">/.test(read('index.html')));
  const shell = read('js/shell.js');
  assert.ok(shell.includes("querySelectorAll('.page[data-page]')"),
    'navigation hides pages only (.content carries data-page too)');
});

// ---- After the S6b merge -----------------------------------------------------------------

test('pages find their own root: no loose [data-page] lookups (.content carries it too)', () => {
  for (const f of ['js/pages/monitor.js', 'js/pages/chat.js', 'js/pages/settings.js', 'js/shell.js']) {
    const src = read(f);
    assert.ok(!/\$\(\s*'\[data-page/.test(src) && !/querySelector(All)?\(\s*'\[data-page/.test(src),
      `${f} uses .page[data-page=…]`);
  }
});

test('the preview mock never gives two things the same id', () => {
  const src = read('../preview/mock.js');
  const pad = src.match(/const hex = \(n\) => seq\.toString\(16\)\.padStart\(n, '(.)'\);/);
  assert.ok(pad, 'the id maker is where the test expects it');
  const ids = new Set();
  for (let seq = 1; seq <= 25000; seq++) ids.add(seq.toString(16).padStart(24, pad[1]));
  assert.equal(ids.size, 25000);
});

test('S6a moments go through the shared announcer, once and keyed (no own live regions)', () => {
  const turns = read('js/chat/turns.js');
  assert.ok(!turns.includes('TODO(S6b)'));
  assert.ok(turns.includes("announce(`Showing ${versionName(v).toLowerCase()}.`, { key: 'chat-version' })"));
  const find = read('js/chat/find.js');
  assert.ok(!find.includes("'aria-live'"), 'the find counter speaks through announce, not its own region');
  assert.ok(find.includes("announce(text, { key: 'chat-find' })") && find.includes('paint({ speak: !quiet })'),
    'quiet re-counts while a reply streams are not spoken');
  const list = read('js/chat/list.js');
  assert.ok(list.includes("{ key: 'chat-search' }") && list.includes('asked !== spokenQuery'), 'a search count is said once');
  assert.equal(versionName({ index: 2, count: 3 }).toLowerCase(), 'version 2 of 3');
});

test('chat error cards use the plain wording and "Show details" for cut errors', () => {
  const view = read('js/chat/view.js');
  assert.ok(view.includes('const said = plainError(msg.error);') && view.includes('syncErrorDetails(t, said);'));
});

// ---- After the S6a review ----------------------------------------------------------------

test('placeholders say which message they are and how to load it, never its text', () => {
  assert.equal(stubLabel({ role: 'user', content: 'secret' }, 12), 'Message 12, from you, not loaded yet. Move here to load it.');
  assert.equal(stubLabel({ role: 'assistant' }, null), 'Message, from the assistant, not loaded yet. Move here to load it.');
  const view = read('js/chat/view.js');
  assert.ok(view.includes("el.addEventListener('focus', () => {") && view.includes('const full = this.#hydrate(row);'),
    'focusing a placeholder draws it and moves focus onto the message');
});

test('a reply kept by an unfinished regenerate is offered after the last message', () => {
  const versions = { end: { after: 'u2', ids: ['a2', 'b2'] } };
  assert.deepEqual(endVersions(versions, 'u2'), ['a2', 'b2']);
  assert.equal(endVersions(versions, 'other'), null, 'only right after the message it belongs to');
  assert.deepEqual(endVersions({ end: { after: null, ids: ['a'] } }, null), ['a']);
  for (const bad of [null, {}, { end: null }, { end: { after: 'u2', ids: [] } }, { end: { after: 'u2', ids: 'a2' } },
    { end: { after: 'u2', ids: [3] } }]) {
    assert.equal(endVersions(bad, 'u2'), null);
  }
  assert.equal(versionOf(versions, 'end'), null, "never read as a message's versions");
  const view = read('js/chat/view.js');
  assert.ok(view.includes("'Show the earlier reply'") && view.includes('ids[ids.length - 1], 0)'));
  assert.ok(read('js/chat/turns.js').includes("announce('The earlier reply is shown again.', { key: 'chat-version' })"));
});

test('saved versions that could not be read show one line; dropped views stop observing', () => {
  const chat = read('js/pages/chat.js');
  assert.ok(chat.includes('const views = new ViewCache();'));
  for (const s of ['old.dispose?.();', 'this.get(id)?.dispose?.();', 'for (const view of this.values()) view.dispose?.();']) {
    assert.ok(chat.includes(s), s);
  }
  const view = read('js/chat/view.js');
  assert.ok(view.includes('view.setVersionsNotice(reply.versionsNotice ?? null);') && chat.includes('view = viewFrom(makeView, reply, view);'));
  assert.ok(view.includes('this.io?.disconnect();') && view.includes('if (this.disposed) return null;'));
  assert.ok(view.includes("div('chat-versions-notice-text', String(text))"), 'the notice is text, never HTML');
});

test('S17: text a workflow put in the chat says so, and its links ask first', () => {
  const msg = { role: 'assistant', content: 'x', fromWorkflow: { name: ' Weekly\nnotes ' } };
  assert.equal(workflowOrigin(msg), 'From the workflow “Weekly notes”');
  assert.equal(workflowOrigin({ fromWorkflow: {} }), 'From a workflow');
  assert.equal(workflowOrigin({ role: 'assistant' }), '');
  assert.equal(readsFiles(msg), true);
  assert.match(stubLabel(msg, 2), /from a workflow/);
  assert.match(chatMarkdown({ title: 'T', messages: [msg] }), /## From the workflow “Weekly notes”/);
});
