// The app's settings as one shared object: loaded once at start, saved through the Rust core,
// and announced to every page that listens (theme, chat, settings). Commands and shapes are
// those of docs/architecture/2026-12-09-phase2c-chat-contract.md (section 2d-1).

import { themeOf } from './prefs.js';

const THEME_KEY = 'observatory.theme';

/** The settings and model commands. Rejections are plain-English strings from Rust. */
export function settingsApi(tauri) {
  const invoke = (cmd, args) => tauri.core.invoke(cmd, args);
  return {
    get: () => invoke('settings_get'),
    /** A partial update ({ theme }, { systemPrompt }, ...); resolves the cleaned settings. */
    save: (changes) => invoke('settings_save', { changes }),
    /** { model, think?, options?, reset? }; resolves the cleaned settings. */
    saveModel: (prefs) => invoke('settings_save_model', { prefs }),
    /** { reachable, version, models: ModelInfo[], error }. */
    models: () => invoke('chat_models'),
    /** LOCAL's model details (camelCase). */
    details: (name) => invoke('models_details', { name }),
    /** [{ name, size, sizeVram, contextLength, expiresAt }]. */
    loaded: () => invoke('models_loaded'),
    unload: (name) => invoke('models_unload', { name }),
    /** { version, log_dir }: the app's version and the folder holding its log files. */
    appInfo: () => invoke('app_info'),
    // ---- Usage and Data (2d-5) ----
    /** Disk space and per-model totals; `fresh` measures now, `modelsDir` null = Ollama's default. */
    usage: (fresh, modelsDir) => invoke('usage_get', { fresh, modelsDir }),
    /** { path, exists }: LOCAL's default data folder. Nothing inside it is read. */
    importDefaultPath: () => invoke('import_default_path'),
    /** A dry run: what an import would do, file by file. `winner`: 'observatory' | 'local'. */
    importPreview: (path, winner) => invoke('import_preview', { path, winner }),
    /** Imports for real; resolves the same report. */
    importRun: (path, winner) => invoke('import_run', { path, winner }),
  };
}

/** Sets `data-theme` on <html> ("system" removes it, so the system colours apply). */
export function applyTheme(theme) {
  const root = document.documentElement;
  if (theme === 'dark' || theme === 'light') root.dataset.theme = theme;
  else delete root.dataset.theme;
  try { localStorage.setItem(THEME_KEY, theme); } catch { /* preference only */ }
}

/** Applies the theme saved last time at once, before the settings arrive from Rust. */
export function applyCachedTheme() {
  let theme = null;
  try { theme = localStorage.getItem(THEME_KEY); } catch { /* preference only */ }
  if (theme === 'dark' || theme === 'light') document.documentElement.dataset.theme = theme;
}

/**
 * The shared settings. `current` is null until loaded (or when loading failed: then pages
 * use LOCAL's defaults and the Settings page offers to try again).
 */
export function createSettings(api) {
  const listeners = new Set();
  let current = null;
  let error = null;
  const set = (s) => {
    current = s;
    error = null;
    applyTheme(themeOf(s));
    for (const fn of listeners) {
      try { fn(s); } catch (err) { console.error(err); }
    }
    return s;
  };
  return {
    api,
    get current() { return current; },
    get error() { return error; },
    async load() {
      try {
        set(await api.get());
      } catch (err) {
        error = typeof err === 'string' ? err : String(err?.message ?? err);
        for (const fn of listeners) fn(current);
      }
      return current;
    },
    /** Rejects with the plain-English reason; nothing changes then. */
    save: async (changes) => set(await api.save(changes)),
    saveModel: async (prefs) => set(await api.saveModel(prefs)),
    /** Calls `fn(settings)` after every change. Returns an unsubscribe function. */
    onChange(fn) {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
  };
}
