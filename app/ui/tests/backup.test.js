// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// S3: Settings › Data › "Back up and restore" and "Trash" (settings/backupfmt.js), and that
// those modules follow the page rules (text nodes only, no inline styles, no path ever sent for a backup or restore).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import {
  countsText, backupDoneText, storeRows, chatChanges, restoreHeadline, restoreChangesAnything,
  pendingText, daysLeftText, trashDetail, restoreAllText, trashExplain, keptAside,
} from '../js/settings/backupfmt.js';

const dir = fileURLToPath(new URL('../js/', import.meta.url));
const read = (f) => readFileSync(`${dir}${f}`, 'utf8');

const COUNTS = { chats: 12, uploads: 1, skills: 2, trash: 0, files: 40, bytes: 3_250_000 };

test('a finished backup says what it holds and that it was verified', () => {
  assert.equal(countsText(COUNTS), '12 chats · 1 attached file · 2 skills · 3.1 MiB');
  assert.equal(countsText({ ...COUNTS, chats: 1, uploads: 0, skills: 0, trash: 2 }), '1 chat · 2 chats in the trash · 3.1 MiB');
  const text = backupDoneText({ name: 'Observatory-backup-20261209-143205', counts: COUNTS, skipped: [] });
  assert.match(text, /^Backed up 12 chats .* to Observatory-backup-20261209-143205\. Verified: every file was read back/);
  assert.doesNotMatch(text, /left out/);
  assert.match(backupDoneText({ name: 'b', counts: COUNTS, skipped: [{ path: 'skills/x', reason: 'link' }] }), /1 item was left out/);
});

const REPORT = {
  folder: 'D:\\Backups\\Observatory-backup-20261201-090000', createdAt: '2026-12-01T09:00:00.000Z', appVersion: '0.1.0', kind: 'pre-import',
  counts: COUNTS,
  stores: [
    { store: 'chats', backup: 12, here: 14, same: 9, replaced: 2, added: 1, removed: 3 },
    { store: 'settings', backup: 1, here: 1, same: 1, replaced: 0, added: 0, removed: 0 },
  ],
  chats: {
    replaced: { total: 2, items: [{ id: 'a', title: 'One' }, { id: 'b', title: '' }] },
    added: { total: 1, items: [{ id: 'c', title: 'Back' }] },
    removed: { total: 25, items: Array.from({ length: 20 }, (_, i) => ({ id: `r${i}`, title: `Gone ${i}` })) },
  },
};

test('a restore check reads as what would change, store by store and chat by chat', () => {
  assert.match(restoreHeadline(REPORT), /^Automatic backup \(before an import\) from 1 Dec 2026, \d\d:\d\d, made by Observatory 0\.1\.0: 12 chats/);
  const rows = storeRows(REPORT);
  assert.deepEqual(rows[0], { label: 'Chats', text: '12 files in the backup, 14 here: 2 replaced, 1 added, 3 removed, 9 unchanged', changes: true });
  assert.deepEqual(rows[1], { label: 'Settings', text: '1 file in the backup, 1 here: 1 unchanged', changes: false });
  const groups = chatChanges(REPORT);
  assert.deepEqual(groups.map((g) => g.heading), [
    '2 chats replaced by the backup’s version', '1 chat brought back (not here now)', '25 chats removed (not in the backup)',
  ]);
  assert.deepEqual(groups[0].titles, ['One', '(untitled)']);
  assert.equal(groups[2].titles.length, 20);
  assert.equal(groups[2].more, 5);
  assert.equal(restoreChangesAnything(REPORT), true);
  assert.equal(restoreChangesAnything({ stores: [{ store: 'chats', same: 3 }] }), false);
  assert.deepEqual(chatChanges({ chats: {} }), []);
});

test('files that are not data are listed as kept by the restore, not removed', () => {
  assert.equal(keptAside(REPORT), null);
  assert.equal(keptAside({ keptAside: { total: 0, items: [] } }), null);
  const one = keptAside({ keptAside: { total: 1, items: ['chats/notes.txt'] } });
  assert.equal(one.heading, '1 other file in these folders is not Observatory’s data: kept in the restore\\kept folder, not removed');
  assert.deepEqual(one.files, ['chats/notes.txt']);
  assert.equal(one.more, 0);
  const many = keptAside({ keptAside: { total: 22, items: Array.from({ length: 20 }, (_, i) => `uploads/x${i}.md`) } });
  assert.match(many.heading, /^22 other files in these folders are not/);
  assert.equal(many.more, 2);
});

test('a staged restore says when it happens and that the data is backed up first', () => {
  assert.equal(pendingText(null), '');
  const t = pendingText({ createdAt: '2026-12-01T09:00:00.000Z', files: 64 });
  assert.match(t, /^A restore is ready: the backup from 1 Dec 2026/);
  assert.match(t, /64 files/);
  assert.match(t, /backed up automatically first/);
  assert.match(t, /Close and reopen Observatory/);
});

test('trash items show the days left, what they hold and the retention', () => {
  assert.equal(daysLeftText(30), '30 days left');
  assert.equal(daysLeftText(1), '1 day left');
  assert.equal(daysLeftText(0), 'Removed for good at the next start');
  assert.equal(daysLeftText(undefined), 'Removed for good at the next start');
  const d = trashDetail({ deletedAt: '2026-12-06T10:00:00.000Z', messages: 1, uploads: 2, bytes: 2048 });
  assert.match(d, /^Deleted 6 Dec 2026, \d\d:\d\d · 1 message · 2 attached files · 2(\.0)? KiB$/);
  assert.doesNotMatch(trashDetail({ deletedAt: 'x', messages: 3, uploads: 0, bytes: 9 }), /attached/);
  assert.equal(restoreAllText({ restored: 2, refused: [] }), '2 chats restored.');
  assert.equal(restoreAllText({ restored: 0, refused: ['Kept: already here.'] }), '0 chats restored. 1 chat was not: Kept: already here.');
  assert.match(trashExplain(30), /for 30 days/);
  assert.match(trashExplain(30), /never replaces a chat that is here now/);
});

test('the S3 modules build no HTML from text and no inline styles', () => {
  for (const f of ['settings/backup.js', 'settings/trash.js', 'settings/backupfmt.js', 'settings/datafmt.js', 'chat/exportdialog.js']) {
    const src = read(f);
    for (const bad of ['innerHTML', 'outerHTML', 'insertAdjacentHTML', 'document.write', 'createContextualFragment', "setAttribute('style'", '.style.']) {
      assert.equal(src.includes(bad), false, `${f} uses ${bad}`);
    }
  }
});

test('backup, restore and export never send a path: the core opens the folder dialog', () => {
  const store = read('settings/store.js');
  assert.match(store, /backupCreate: \(\) => invoke\('backup_create'\)/);
  assert.match(store, /restoreCheck: \(\) => invoke\('restore_check'\)/);
  // Staging sends only the check's manifest hash, never a path.
  assert.match(store, /restoreStage: \(manifest\) => invoke\('restore_stage', \{ manifest \}\)/);
  assert.match(read('settings/backup.js'), /api\.restoreStage\(r\.manifestSha256\)/);
  assert.match(store, /trashEmpty: \(confirm\) => invoke\('trash_empty', \{ confirm \}\)/);
  const api = read('chat/api.js');
  assert.match(api, /choose \? \{ choose: true \} : \{\}/);
  for (const f of ['settings/backup.js', 'settings/trash.js']) {
    assert.doesNotMatch(read(f), /__TAURI__|plugin:dialog|plugin:fs/, f);
  }
});

test('emptying the trash needs the words typed; one item asks first; the texts say "trash"', () => {
  const trash = read('settings/trash.js');
  assert.match(trash, /EMPTY_TRASH_CONFIRM = 'EMPTY TRASH'/);
  assert.match(trash, /typedConfirmDialog\(/);
  assert.match(trash, /title: 'Delete permanently\?'/);
  assert.match(read('settings/chatdata.js'), /moved to the trash/);
  assert.match(read('chat/list.js'), /moves to the trash/);
});

test('the preview bundle and mock know the new modules and commands', () => {
  const bundle = readFileSync(fileURLToPath(new URL('../../preview/bundle.py', import.meta.url)), 'utf8');
  const start = bundle.indexOf('ORDER = [');
  const order = bundle.slice(start, bundle.indexOf(']', start));
  const at = (m) => order.indexOf(`'js/${m}'`);
  for (const m of ['settings/backupfmt.js', 'settings/backup.js', 'settings/trash.js']) assert.ok(at(m) > 0, m);
  assert.ok(at('settings/backupfmt.js') < at('settings/backup.js'));
  assert.ok(at('settings/chatdata.js') < at('settings/trash.js'), 'trash.js uses chatdata.js');
  assert.ok(at('settings/trash.js') < at('pages/settings.js'));
  const mock = readFileSync(fileURLToPath(new URL('../../preview/mock.js', import.meta.url)), 'utf8');
  for (const c of ['backup_status', 'backup_create', 'restore_check', 'restore_stage', 'restore_cancel', 'trash_list', 'trash_restore',
    'trash_delete', 'trash_restore_all', 'trash_empty']) {
    assert.match(mock, new RegExp(`case '${c}'`), c);
  }
});
