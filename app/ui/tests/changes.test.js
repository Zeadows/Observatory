// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// H2: the page side of changes: the diff's lines, the ask card's words and buttons for a
// change, change chips and the reply's Changes row, undo results, the edit approval card, and
// the rules the modules keep (text nodes only, commands through the permission and chat APIs,
// the preview knows the new commands and modules).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import {
  diffRows, changeKindText, changeCountsText, changeAskTitle, changeAskRows, diffCutText, changeState, changeChipText,
  undoableSteps, replyChanges, undoResultText, changeFileRows, LARGE_DIFF_LINES,
} from '../js/chat/difffmt.js';
import {
  askScopeButtons, answeredText, decisionLine, indicatorText, editApprovalList, editApprovalOf, isEditRaise,
  FALLBACK_EDIT_APPROVALS, grantsWrite,
} from '../js/chat/permfmt.js';
import { TOOL_LABEL, refusedChipText } from '../js/chat/toolfmt.js';
import { roundView, toolUseRows } from '../js/chat/sentfmt.js';

const read = (p) => readFileSync(fileURLToPath(new URL(p, import.meta.url)), 'utf8');

const edit = (extra = {}) => ({
  id: 'l1', tool: 'edit_file', ok: true, summary: 'Edited app.py (+1 −1)', output: 'Edited app.py.', status: 'done',
  args: { path: 'app.py' },
  change: {
    kind: 'modify', path: 'D:\\proj\\app.py', to: null, overwrite: false, newFolders: [], note: null,
    diff: { text: '@@ -1,2 +1,2 @@\n a\n-b\n+B', added: 1, removed: 1, truncated: false },
    task: 'aaaaaaaaaaaaaaaa', steps: [3], applied: true, undone: false, ...extra,
  },
});

test('diff lines are split by kind, and a removed line starting with "--" stays a removed line', () => {
  assert.deepEqual(diffRows('@@ -1,3 +1,3 @@\n a\n-b\n+B\n--- c\n+++ d\n'), [
    { kind: 'hunk', text: '@@ -1,3 +1,3 @@' },
    { kind: 'ctx', text: ' a' },
    { kind: 'del', text: '-b' },
    { kind: 'add', text: '+B' },
    { kind: 'del', text: '--- c' },
    { kind: 'add', text: '+++ d' },
  ]);
  assert.deepEqual(diffRows('… (cut here; the reply keeps more)'), [{ kind: 'note', text: '… (cut here; the reply keeps more)' }]);
  assert.deepEqual(diffRows('@@ -1 +1 @@\r\n-x\r\n+y'), [
    { kind: 'hunk', text: '@@ -1 +1 @@' }, { kind: 'del', text: '-x' }, { kind: 'add', text: '+y' },
  ]);
  for (const bad of [null, undefined, 3, '', {}]) assert.deepEqual(diffRows(bad), []);
});

test('the ask card names the change, where it goes and what it adds', () => {
  const c = edit().change;
  assert.equal(changeAskTitle(c, 'Edit file'), 'Allow this change? Edit file app.py');
  assert.deepEqual(changeAskRows(c), [['Change', 'Edit · +1 −1'], ['File', 'D:\\proj\\app.py']]);
  const move = { kind: 'move', path: 'D:\\p\\a.txt', to: 'D:\\p\\b\\a.txt', newFolders: ['D:\\p\\b'], diff: { text: '' } };
  assert.deepEqual(changeAskRows(move), [
    ['Change', 'Move'], ['File', 'D:\\p\\a.txt'], ['Moves to', 'D:\\p\\b\\a.txt'], ['Also creates folder', 'D:\\p\\b'],
  ]);
  assert.equal(changeKindText({ kind: 'create', overwrite: true }), 'Replaces the whole file');
  assert.equal(changeKindText({ kind: 'nope' }), 'Change');
  assert.equal(changeCountsText({}), '');
  assert.equal(diffCutText({ diff: { truncated: true } }), 'The diff is long, so only part of it is shown.');
  assert.equal(diffCutText(c), '');
  assert.deepEqual(changeAskRows(null), []);
});

test('the ask card can show newline-only notes and warn about a cut diff', () => {
  const text = '\\ Removes the final newline.';
  assert.deepEqual(diffRows(text), [{ kind: 'note', text }]);
  assert.match(diffCutText({ diff: { truncated: true } }), /only part/);
});

test('a change is allowed once or for the reply, never for the chat or always', () => {
  const plain = askScopeButtons('edit_file', { kind: 'change', canTask: false, canChat: false, canAlways: false, folders: ['D:\\p'] });
  assert.deepEqual(plain.map((b) => b.scope), ['once']);
  assert.equal(plain[0].label, 'Allow');
  const once = askScopeButtons('edit_file', { kind: 'change', canTask: true, folders: ['D:\\p'] });
  assert.deepEqual(once.map((b) => b.scope), ['once', 'task']);
  assert.match(once[1].title, /moving, deleting and replacing a whole file still ask/);
  // A lookup keeps its own buttons.
  assert.deepEqual(askScopeButtons('read_file', { kind: 'lookup', folders: ['D:\\p'], canAlways: true }).map((b) => b.scope),
    ['once', 'chat', 'always']);
  assert.match(answeredText('task'), /for this reply/);
});

test('change chips: their state, text and the steps that can still be undone', () => {
  assert.equal(changeState(edit()), 'applied');
  assert.equal(changeChipText(edit(), 'x'), 'Edited app.py (+1 −1)');
  assert.deepEqual(undoableSteps(edit()), [3]);
  const undone = edit({ undone: true, undoneSteps: [3] });
  assert.equal(changeState(undone), 'undone');
  assert.equal(changeChipText(undone, 'x'), 'Edited app.py (+1 −1) (undone)');
  assert.deepEqual(undoableSteps(undone), []);
  const partly = edit({ steps: [3, 4], undoneSteps: [4] });
  assert.equal(changeState(partly), 'partly');
  assert.deepEqual(undoableSteps(partly), [3]);
  const refused = { ...edit({ applied: false }), ok: false, summary: 'Not run: you chose Deny' };
  assert.equal(changeState(refused), 'refused');
  assert.equal(changeChipText(refused, refusedChipText(refused)), 'Refused app.py (denied)');
  assert.deepEqual(undoableSteps(refused), []);
  assert.equal(refusedChipText({ tool: 'edit_file', args: { path: 'a.py' }, summary: 'Refused: old_text was not found in a.py.' }),
    'Refused a.py (text not found)');
  assert.equal(refusedChipText({ tool: 'move', args: { from: 'x/a.txt', to: 'b.txt' }, summary: 'Refused: x' }), 'Refused a.txt');
  for (const t of ['write_file', 'edit_file', 'create_folder', 'move', 'delete']) assert.ok(TOOL_LABEL[t], t);
});

test('the reply’s Changes row counts what can still be undone', () => {
  assert.equal(replyChanges({ lookups: [] }), null);
  assert.equal(replyChanges({ lookups: [{ tool: 'read_file', ok: true }] }), null);
  assert.equal(replyChanges({ lookups: [{ ...edit({ applied: false }) }] }), null, 'a refused change made nothing');
  assert.deepEqual(replyChanges({ lookups: [edit(), edit({ steps: [4] })] }), { count: 2, undoable: 2, text: '2 changes to your files' });
  assert.deepEqual(replyChanges({ lookups: [edit(), edit({ steps: [4], undone: true })] }),
    { count: 2, undoable: 1, text: '2 changes to your files, 1 undone' });
  assert.deepEqual(replyChanges({ lookups: [edit({ undone: true })] }), { count: 1, undoable: 0, text: '1 change to your files, all undone' });
});

test('the Changes list has one row per change made: letter, name, folder, counts, large', () => {
  assert.deepEqual(changeFileRows({ lookups: [] }), []);
  assert.deepEqual(changeFileRows({ lookups: [edit({ applied: false })] }), [], 'a refused change is not listed');
  const rows = changeFileRows({ lookups: [
    { tool: 'read_file', ok: true },
    edit(),
    edit({ kind: 'create', path: 'D:/proj/src/new.js', diff: { text: '', added: 250, removed: 0, truncated: false } }),
    edit({ kind: 'delete', path: 'old.txt', diff: { text: '', added: 0, removed: 3, truncated: true } }),
    edit({ kind: 'move', path: 'D:\\proj\\a.txt', to: 'D:\\proj\\b.txt', diff: null, undone: true }),
    edit({ overwrite: true, kind: 'modify' }),
  ] });
  assert.deepEqual(rows.map((r) => [r.letter, r.name, r.folder, r.counts, r.large, r.state]), [
    ['M', 'app.py', 'D:\\proj', '+1 −1', false, 'applied'],
    ['A', 'new.js', 'D:/proj/src', '+250 −0', true, 'applied'],
    ['D', 'old.txt', '', '+0 −3', true, 'applied'],
    ['R', 'a.txt', 'D:\\proj', '', false, 'undone'],
    ['M', 'app.py', 'D:\\proj', '+1 −1', false, 'applied'],
  ]);
  assert.equal(rows[3].letterTitle, 'Moved to D:\\proj\\b.txt');
  assert.equal(rows[4].letterTitle, 'Replaced');
  assert.equal(LARGE_DIFF_LINES, 200);
  // Drawn as collapsed rows with text nodes; the diff only when a row is opened.
  const chips = read('../js/chat/toolchips.js');
  assert.match(chips, /el\('details', 'change-file'\)/);
  assert.match(chips, /addEventListener\('toggle'/);
});

test('undo results keep Rust’s reasons for what was left alone', () => {
  assert.deepEqual(undoResultText({ undone: [2, 1], refused: [] }), { text: 'Undid 2 changes.', kind: 'ok' });
  assert.deepEqual(undoResultText({ undone: [], refused: [{ step: 1, reason: 'app.py was changed after this step.' }] }),
    { text: 'Nothing was undone. app.py was changed after this step.', kind: 'none' });
  assert.equal(undoResultText({ undone: [3], refused: [{ step: 1, reason: 'x.' }] }).kind, 'partial');
  assert.deepEqual(undoResultText(null), { text: 'Nothing was undone.', kind: 'none' });
});

test('edit approval: the list, the current one, raises, and the words around it', () => {
  assert.equal(editApprovalList(null), FALLBACK_EDIT_APPROVALS);
  assert.equal(editApprovalOf({ editApproval: 'nonsense' }).id, 'askEach', 'unknown is the safest');
  assert.equal(editApprovalOf({ editApproval: 'allowInFolder' }).id, 'allowInFolder');
  assert.equal(isEditRaise('askEach', 'oncePerTask'), true);
  assert.equal(isEditRaise('allowInFolder', 'askEach'), false);
  assert.equal(grantsWrite({ grants: ['read', 'write'] }), true);
  const perm = {
    profiles: [{ id: 'coding', label: 'Coding', summary: 'Files.', grants: ['read', 'write'], available: true }],
    chat: { id: 'c', profile: 'coding', approvals: [] }, workspace: ['D:\\p'], editApproval: 'askEach',
  };
  const t = indicatorText(perm).title;
  assert.match(t, /Can read and change 1 folder\./);
  assert.match(t, /Ask before each edit; moving, deleting and replacing a whole file are always asked\./);
  assert.match(decisionLine({ tool: 'delete', decision: 'ask', rule: 'alwaysConfirm', answer: 'once', profile: 'coding', scope: ['D:\\p'] }),
    /^Delete: asked \(moving, deleting and replacing a whole file are always asked; you allowed it once; Coding; 1 folder\)$/);
  assert.match(decisionLine({ tool: 'edit_file', decision: 'allow', rule: 'taskApproval' }), /you allowed changes for this reply/);
});

test('“What was sent” shows each change, its diff and checkpoint', () => {
  const view = roundView({
    toolsOffered: ['edit_file'], toolCalls: [{ name: 'edit_file', args: { path: 'app.py' } }],
    results: [{ tool: 'edit_file', lookupId: 'l1', status: 'done', chars: 14, head: 'Edited app.py.', change: edit().change }],
  }, 0, 1);
  assert.match(view.results[0].line, /^Edit file: returned · .* · changed D:\\proj\\app\.py \(\+1 −1\) · checkpoint step 3$/);
  assert.ok(view.results[0].change.diff.text);
  assert.deepEqual(toolUseRows({ profile: 'qwen4', thinking: 'off', budget: 10, changesUsed: 2, changesMax: 20 })
    .find(([k]) => k === 'Change calls'), ['Change calls', '2 of 20']);
});

test('the change modules never build HTML from text', () => {
  const files = ['../js/chat/difffmt.js', '../js/chat/diffview.js', '../js/chat/toolchips.js', '../js/chat/askcard.js',
    '../js/settings/editcard.js', '../js/chat/sentview.js'];
  for (const f of files) {
    const src = read(f);
    for (const bad of ['innerHTML', 'outerHTML', 'insertAdjacentHTML', 'document.write', 'createContextualFragment', "setAttribute('style'", '.style.', 'eval(', 'new Function']) {
      assert.equal(src.includes(bad), false, `${f} uses ${bad}`);
    }
  }
});

test('edit approval and undo go through their own commands', () => {
  assert.match(read('../js/settings/store.js'), /invoke\('permission_set_edit_approval', \{ approval, chatId: chatId \?\? null \}\)/);
  assert.match(read('../js/settings/editcard.js'), /permissionSetEditApproval\(id, null\)/);
  assert.doesNotMatch(read('../js/settings/editcard.js'), /save\(\{\s*editApproval/, 'never through settings_save');
  assert.match(read('../js/chat/api.js'), /invoke\('chat_undo', \{ chatId, messageId, step \}\)/);
  assert.match(read('../js/pages/chat.js'), /addEventListener\('observatory:undo'/);
  assert.match(read('../js/pages/chat.js'), /api\.undo\(chatId, messageId/);
  assert.match(read('../js/pages/settings.js'), /buildEditCard\(panels\.get\('developer'\), settings\)/);
  // The Changes row sits with the reply that made the changes.
  assert.match(read('../js/chat/view.js'), /changesBar\(msg\)/);
});

test('the preview knows the H2 commands and modules, in order', () => {
  const mock = read('../../preview/mock.js');
  for (const cmd of ['chat_undo', 'permission_set_edit_approval']) assert.match(mock, new RegExp(`case '${cmd}'`), cmd);
  const bundle = read('../../preview/bundle.py');
  const order = (m) => bundle.indexOf(`'js/${m}'`);
  for (const m of ['chat/difffmt.js', 'chat/diffview.js', 'settings/editcard.js']) assert.ok(order(m) > 0, m);
  assert.ok(order('chat/toolfmt.js') < order('chat/difffmt.js'));
  assert.ok(order('chat/difffmt.js') < order('chat/diffview.js'));
  assert.ok(order('chat/diffview.js') < order('chat/askcard.js'));
  assert.ok(order('chat/diffview.js') < order('chat/toolchips.js'));
  assert.ok(order('chat/permfmt.js') < order('settings/editcard.js'));
  assert.ok(order('settings/editcard.js') < order('pages/settings.js'));
  assert.ok(order('settings/toolprofilefmt.js') > 0);
  assert.ok(order('settings/toolprofilefmt.js') < order('settings/toolprofile.js'));
  assert.ok(order('settings/toolprofile.js') < order('pages/settings.js'));
});
