// One-time move of two folder settings out of the page's localStorage into settings.json
// (review stage S1b, decision D13). The Ollama models folder (Settings › Usage) and the folder
// of an import that has since been removed used to live only in localStorage, outside the data
// folder, so no backup or reset reached them. Now the core keeps them (`modelsFolder`,
// `localDataFolder`; nothing reads the second one's folder). At start-up an old value is saved once, unless the settings already hold
// one. The old key is removed only when it is no longer needed: after a successful save, when
// the settings already hold a value, or when the value is one the core would never accept. A
// failed save keeps it, so the next start tries again.

/** [old localStorage key, settings key]. */
export const MOVED_KEYS = [
  ['observatory.usage.modelsDir', 'modelsFolder'],
  ['observatory.import.path', 'localDataFolder'],
];

const MAX_PATH_CHARS = 1000;

/**
 * Mirrors the core's folder check (data/usage.rs `check_folder`): a full Windows path (drive or
 * network share), at most 1000 characters, no NUL. A value that passes is one the core accepts,
 * so a failed save of it is a write problem worth retrying, not a refusal.
 */
export function acceptableFolder(text) {
  return (
    text.length <= MAX_PATH_CHARS &&
    !text.includes('\0') &&
    (/^[A-Za-z]:[\\/]/.test(text) || /^[\\/]{2}[^\\/]/.test(text))
  );
}

/**
 * Moves what is left in `storage` into `settings` (settings/store.js's shared object, already
 * loaded). Returns the settings keys that were saved. When the settings could not be loaded,
 * nothing is touched, so the move is tried again at the next start.
 */
export async function moveLocalStorageFolders(settings, storage) {
  const moved = [];
  if (!settings?.current || !storage) return moved;
  for (const [oldKey, key] of MOVED_KEYS) {
    let value = null;
    try { value = storage.getItem(oldKey); } catch { continue; }
    if (value === null) continue;
    const text = String(value).trim();
    if (text && acceptableFolder(text) && !settings.current[key]) {
      try {
        await settings.save({ [key]: text });
        moved.push(key);
      } catch {
        continue; // not written (for example the settings file is locked): keep it for next start
      }
    }
    try { storage.removeItem(oldKey); } catch { /* nothing more to do */ }
  }
  return moved;
}
