// One-time move of two folder settings out of the page's localStorage into settings.json
// (review stage S1b, decision D13). The Ollama models folder (Settings › Usage) and LOCAL's
// data folder (Settings › Data) used to live only in localStorage, outside the data folder, so
// no backup or reset reached them. Now the core keeps them (`modelsFolder`,
// `localDataFolder`). At start-up an old value is saved once, unless the settings already hold
// one, and the old key is removed either way, so localStorage is never read for them again.

/** [old localStorage key, settings key]. */
export const MOVED_KEYS = [
  ['observatory.usage.modelsDir', 'modelsFolder'],
  ['observatory.import.path', 'localDataFolder'],
];

/**
 * Moves what is left in `storage` into `settings` (settings/store.js's shared object, already
 * loaded). Returns the settings keys that were saved. When the settings could not be loaded,
 * nothing is touched, so the move is tried again at the next start. A value the core refuses
 * (not a full folder path) is dropped: the core would never use it.
 */
export async function moveLocalStorageFolders(settings, storage) {
  const moved = [];
  if (!settings?.current || !storage) return moved;
  for (const [oldKey, key] of MOVED_KEYS) {
    let value = null;
    try { value = storage.getItem(oldKey); } catch { continue; }
    if (value === null) continue;
    const text = String(value).trim();
    if (text && !settings.current[key]) {
      try {
        await settings.save({ [key]: text });
        moved.push(key);
      } catch { /* refused: not a usable folder path */ }
    }
    try { storage.removeItem(oldKey); } catch { /* nothing more to do */ }
  }
  return moved;
}
