// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// Review stage S1b: the one-time move of two folder settings out of localStorage, and the
// start-up fault text (DOM-free parts).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { MOVED_KEYS, acceptableFolder, moveLocalStorageFolders } from '../js/settings/migrate.js';
import { faultLines, startupStatus } from '../js/startup.js';

function memoryStorage(entries = {}) {
  const map = new Map(Object.entries(entries));
  return {
    getItem: (k) => (map.has(k) ? map.get(k) : null),
    removeItem: (k) => map.delete(k),
    keys: () => [...map.keys()],
  };
}

/** settings/store.js's shape: `current` and `save`, which the core checks. */
function fakeSettings(current, refuse = () => false) {
  const saves = [];
  return {
    saves,
    current,
    async save(change) {
      saves.push(change);
      const [key, value] = Object.entries(change)[0];
      if (refuse(value)) throw 'Use a full folder path, such as D:\\Ollama\\models';
      this.current = { ...this.current, [key]: value };
      return this.current;
    },
  };
}

test('the two old keys map to the two settings keys', () => {
  assert.deepEqual(MOVED_KEYS, [
    ['observatory.usage.modelsDir', 'modelsFolder'],
    ['observatory.import.path', 'localDataFolder'],
  ]);
});

test('old values are saved once and the old keys are removed', async () => {
  const storage = memoryStorage({
    'observatory.usage.modelsDir': 'D:\\Ollama\\models',
    'observatory.import.path': ' E:\\LOCAL\\data ',
    'observatory.theme': 'dark',
  });
  const settings = fakeSettings({ modelsFolder: '', localDataFolder: '' });
  const moved = await moveLocalStorageFolders(settings, storage);
  assert.deepEqual(moved, ['modelsFolder', 'localDataFolder']);
  assert.deepEqual(settings.saves, [
    { modelsFolder: 'D:\\Ollama\\models' },
    { localDataFolder: 'E:\\LOCAL\\data' },
  ]);
  assert.deepEqual(storage.keys(), ['observatory.theme'], 'other keys stay');
  // A second start finds nothing to move.
  assert.deepEqual(await moveLocalStorageFolders(settings, storage), []);
  assert.equal(settings.saves.length, 2);
});

test('a value already in the settings wins, and the old key still goes', async () => {
  const storage = memoryStorage({ 'observatory.usage.modelsDir': 'D:\\old' });
  const settings = fakeSettings({ modelsFolder: 'F:\\models', localDataFolder: '' });
  assert.deepEqual(await moveLocalStorageFolders(settings, storage), []);
  assert.equal(settings.saves.length, 0);
  assert.equal(settings.current.modelsFolder, 'F:\\models');
  assert.deepEqual(storage.keys(), []);
});

test('a value the core would refuse is dropped without a save, not retried', async () => {
  const storage = memoryStorage({ 'observatory.import.path': 'half typed' });
  const settings = fakeSettings({ modelsFolder: '', localDataFolder: '' });
  assert.deepEqual(await moveLocalStorageFolders(settings, storage), []);
  assert.equal(settings.saves.length, 0);
  assert.deepEqual(storage.keys(), []);
});

test('a failed save keeps the old key, and the next start moves it', async () => {
  const storage = memoryStorage({
    'observatory.usage.modelsDir': 'D:\\Ollama\\models',
    'observatory.import.path': 'E:\\LOCAL\\data',
  });
  const settings = fakeSettings({ modelsFolder: '', localDataFolder: '' }, () => true);
  assert.deepEqual(await moveLocalStorageFolders(settings, storage), []);
  assert.equal(settings.saves.length, 2, 'both were tried');
  assert.deepEqual(
    storage.keys(),
    ['observatory.usage.modelsDir', 'observatory.import.path'],
    'kept for the next start',
  );
  // Next start: the settings file can be written again.
  const next = fakeSettings({ modelsFolder: '', localDataFolder: '' });
  assert.deepEqual(await moveLocalStorageFolders(next, storage), ['modelsFolder', 'localDataFolder']);
  assert.equal(next.current.modelsFolder, 'D:\\Ollama\\models');
  assert.deepEqual(storage.keys(), []);
});

test('the folder check matches the core: full drive or share paths only', () => {
  for (const ok of ['D:\\Ollama\\models', 'e:/LOCAL/data', '\\\\server\\share\\models', '\\\\?\\C:\\x']) {
    assert.ok(acceptableFolder(ok), ok);
  }
  for (const bad of ['models', 'C:models', '\\models', 'D:\\a\0b', `D:\\${'a'.repeat(1000)}`]) {
    assert.ok(!acceptableFolder(bad), bad);
  }
});

test('nothing is touched while the settings could not be loaded', async () => {
  const storage = memoryStorage({ 'observatory.usage.modelsDir': 'D:\\Ollama\\models' });
  const settings = fakeSettings(null);
  assert.deepEqual(await moveLocalStorageFolders(settings, storage), []);
  assert.deepEqual(storage.keys(), ['observatory.usage.modelsDir'], 'tried again next start');
  assert.deepEqual(await moveLocalStorageFolders(fakeSettings({}), null), []);
});

test('the usage and data tabs no longer read localStorage for the folders', () => {
  for (const file of ['../js/settings/usage.js', '../js/settings/data.js']) {
    const text = readFileSync(new URL(file, import.meta.url), 'utf8');
    assert.ok(!/localStorage\s*[.[]/.test(text), file);
    for (const [oldKey] of MOVED_KEYS) assert.ok(!text.includes(oldKey), `${file}: ${oldKey}`);
  }
});

test('a fault reads as title, detail, where and the log folder', () => {
  const lines = faultLines({
    kind: 'chats',
    title: 'The chats folder is a file',
    detail: 'Move or rename the file. Nothing was deleted or changed.',
    path: 'C:\\data\\chats',
  }, 'C:\\data\\logs');
  assert.deepEqual(lines, {
    title: 'The chats folder is a file',
    detail: 'Move or rename the file. Nothing was deleted or changed.',
    path: 'C:\\data\\chats',
    log: 'The log is in C:\\data\\logs',
  });
  assert.deepEqual(faultLines(null, null), {
    title: 'Observatory could not start', detail: '', path: null, log: null,
  });
});

test('an older core without startup_status means no fault', async () => {
  const tauri = { core: { invoke: async () => { throw 'Command startup_status not found'; } } };
  assert.equal(await startupStatus(tauri), null);
  const ok = { core: { invoke: async (cmd) => (cmd === 'startup_status' ? { fatal: null, warnings: [] } : null) } };
  assert.deepEqual(await startupStatus(ok), { fatal: null, warnings: [] });
});

test('fault text goes in as text, never as HTML', () => {
  const text = readFileSync(new URL('../js/startup.js', import.meta.url), 'utf8');
  assert.ok(!/innerHTML|insertAdjacentHTML|outerHTML/.test(text));
});
