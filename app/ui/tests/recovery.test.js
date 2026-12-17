// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// Settings › Data › Undo records and search vectors (review M3), DOM-free parts.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import {
  RECOVERY_EXPLAIN, checkpointsHelp, storeSummary, storeStatus, folderLabel, checkpointDetail, vectorDetail,
  checkpointsCleaned, vectorsCleaned, VECTORS_HELP,
} from '../js/settings/recoveryfmt.js';

const read = (f) => readFileSync(fileURLToPath(new URL(`../js/${f}`, import.meta.url)), 'utf8');

test('the card says these are kept apart from chats and left out of backups', () => {
  assert.match(RECOVERY_EXPLAIN, /Deleting a chat or emptying the trash leaves them here/);
  assert.match(RECOVERY_EXPLAIN, /Backups don’t include them/);
  assert.match(RECOVERY_EXPLAIN, /Undo isn’t available for changes made before/);
  assert.match(checkpointsHelp({ maxBytes: 256 * 1024 * 1024, maxReplies: 300 }), /300 replies are kept; the oldest go first/);
  assert.match(read('settings/backup.js'), /Undo records and workspace search vectors are not included/);
});

test('folder rows give size, replies, dates and say when a folder left the list', () => {
  assert.equal(storeSummary(0, [], 'No Undo records saved.'), 'No Undo records saved.');
  assert.match(storeSummary(2048, [{}, {}], ''), /· 2 folders$/);
  assert.equal(folderLabel({ folder: null }), 'A folder no longer in your workspace list');
  assert.equal(folderLabel({ folder: 'C:\\p' }), 'C:\\p');
  const d = checkpointDetail({
    folder: 'C:\\p', inList: false, bytes: 1024, replies: 2, writing: 1,
    oldest: '2026-12-01T10:00:00Z', newest: '2026-12-03T10:00:00Z',
  });
  assert.match(d, /changes from 2 replies/);
  assert.match(d, /01\/12\/2026 to 03\/12\/2026/);
  assert.match(d, /not in your workspace list now/);
  assert.match(d, /1 change still being saved \(kept\)/);
  assert.doesNotMatch(vectorDetail({ folder: 'C:\\p', inList: true, bytes: 10 }), /not in your workspace list/);
});

test('cleanup results are plain and the page never deletes without the core', () => {
  assert.match(checkpointsCleaned({ replies: 3, bytes: 2048, keptWriting: 0, failed: 0 }), /^Deleted Undo records of 3 replies/);
  assert.match(checkpointsCleaned({ replies: 1, bytes: 1, keptWriting: 1, failed: 0 }), /1 record was still being saved and kept/);
  assert.equal(vectorsCleaned({ bytes: 0 }), 'Those search vectors were already gone.');
  // A removed empty file is removed, not "already gone".
  assert.equal(vectorsCleaned({ bytes: 0, removed: true }), 'Deleted search vectors (0 bytes).');
  assert.equal(vectorsCleaned({ bytes: 0, removed: false }), 'Those search vectors were already gone.');
  const page = read('settings/recovery.js');
  // The confirmation is Rust's native dialog: the page sends only the folder or the file id.
  assert.doesNotMatch(page, /confirmDialog|typedConfirmDialog|__TAURI__|innerHTML/);
  const store = read('settings/store.js');
  assert.match(store, /recoveryCleanCheckpoints: \(folder\) => invoke\('recovery_clean_checkpoints', \{ folder \}\)/);
  assert.match(store, /recoveryCleanVectors: \(id\) => invoke\('recovery_clean_vectors', \{ id \}\)/);
  const mock = readFileSync(fileURLToPath(new URL('../../preview/mock.js', import.meta.url)), 'utf8');
  for (const c of ['recovery_get', 'recovery_clean_checkpoints', 'recovery_clean_vectors']) {
    assert.match(mock, new RegExp(`case '${c}'`), c);
  }
});

test('a store that could not be read never looks empty, and an incomplete one says so', () => {
  assert.equal(storeStatus({ unreadable: true, bytes: null, workspaces: [] }, 'No Undo records saved.'),
    'Couldn’t read this folder, so what it holds and its size aren’t known.');
  assert.equal(storeStatus({ unreadable: false, bytes: 0, workspaces: [] }, 'No Undo records saved.'), 'No Undo records saved.');
  assert.match(storeStatus({ unreadable: false, problem: 'x', bytes: 10, workspaces: [{}] }, ''), /· incomplete$/);
  assert.match(read('settings/recovery.js'), /showNote\(undo\.problem, c\.problem/);
  assert.match(VECTORS_HELP, /A search already running when you delete them may save them again/);
});

test('rows name replies shared with other folders and interrupted writes; results say what went', () => {
  const d = checkpointDetail({ folder: 'C:\\p', inList: true, bytes: 10, replies: 2, shared: 1, interrupted: 1 });
  assert.match(d, /1 reply also changed other folders/);
  assert.match(d, /1 reply stopped while saving a file/);
  const r = checkpointsCleaned({ replies: 2, bytes: 10, keptWriting: 0, changed: 1, failed: 1, otherFolders: ['C:\\q'] });
  assert.match(r, /Undo for their changes in 1 other folder went with them\./);
  assert.match(r, /1 record changed or was replaced while you were deciding, so it was kept\./);
  assert.match(r, /files Observatory didn’t write were left alone/);
  // F11: partial deletions are reported apart from failures.
  const p = checkpointsCleaned({ replies: 0, bytes: 0, keptWriting: 0, changed: 2, partial: 1, failed: 0 });
  assert.match(p, /2 records changed or were replaced while you were deciding, so they were kept\./);
  assert.match(p, /1 record was only partly deleted: Undo for it is gone/);
  assert.doesNotMatch(p, /couldn’t be deleted;/);
});
