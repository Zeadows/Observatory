// The app's settings as one shared object: loaded once at start, saved through the Rust core,
// and announced to every page that listens (theme, chat, settings). Commands and shapes are
// those of docs/architecture/2026-12-09-phase2c-chat-contract.md (section 2d-1).

import { themeOf, THEME_IDS } from './prefs.js';

export function modelCatalogKey(settings) {
  const remote = settings?.remoteOllama;
  const server = settings?.compatibleServer;
  return JSON.stringify([remote?.address, remote?.only === true, remote?.approved === false,
    server?.address, server?.approved === false]);
}

/** Coalesce refreshes until the server configuration changes. Ignore invalidated responses. */
export function createCatalogRefresh(load, receive) {
  let current = null;
  return {
    invalidate() { current = null; },
    refresh() {
      if (current) return current;
      const request = load().then((result) => {
        if (current === request) receive(result);
      }).finally(() => {
        if (current === request) current = null;
      });
      current = request;
      return request;
    },
  };
}

const THEME_KEY = 'observatory.theme';

/** The settings and model commands. Rejections are plain-English strings from Rust. */
export function settingsApi(tauri) {
  const invoke = (cmd, args) => tauri.core.invoke(cmd, args);
  return {
    get: () => invoke('settings_get'),
    /** A partial update ({ theme }, { systemPrompt }, ...); resolves the cleaned settings. */
    save: (changes) => invoke('settings_save', { changes }),
    saveRemoteOllama: (config) => invoke('remote_ollama_save', { config }),
    /** Stage 7: your own server ({ address, contextLength? }, a workspace change, or null). */
    saveCompatibleServer: (config) => invoke('compatible_server_save', { config }),
    /** Polish C: the page holds unsaved text, so a close of the window asks first. */
    setCloseGuard: (unsaved) => invoke('close_guard_set', { unsaved }),
    /** Closes the main window, once that text was saved or discarded; `quit` ends Observatory
     *  even when closing would keep it in the tray. */
    closeWindow: (quit = false) => invoke('close_guard_close', { quit }),
    // ---- S18a: the tray, Quit and quick ask (the contract's "Stage S18a" section) ----
    /** { keepRunning, shown, problem }. */
    trayStatus: () => invoke('tray_status'),
    /** Resolves the status; on again tries a missing icon once more. */
    traySet: (on) => invoke('tray_set', { on }),
    /** The answer to the first close: 'hide', 'quit' or 'stay'. */
    trayFirstClose: (answer) => invoke('tray_first_close', { answer }),
    /** Ends Observatory, whatever the tray setting says (asks about unsaved text first). */
    quit: () => invoke('app_quit'),
    /** { on, shortcut, defaultShortcut, registered, problem, unsupported, note }. */
    quickAskSettings: () => invoke('quick_ask_settings'),
    quickAskSet: (on) => invoke('quick_ask_set', { on }),
    /** '' for none; rejects, changing nothing, when it is not allowed or something else holds it. */
    quickAskShortcut: (shortcut) => invoke('quick_ask_shortcut', { shortcut }),
    quickAskOpen: () => invoke('quick_ask_open'),
    /** { model, think?, options?, reset? }; resolves the cleaned settings. */
    saveModel: (prefs) => invoke('settings_save_model', { prefs }),
    /** { reachable, version, models: ModelInfo[], error }. */
    models: () => invoke('chat_models'),
    /** LOCAL's model details (camelCase). */
    details: (name) => invoke('models_details', { name }),
    /** [{ name, size, sizeVram, contextLength, expiresAt }]. */
    loaded: () => invoke('models_loaded'),
    unload: (name) => invoke('models_unload', { name }),
    installedModels: () => invoke('models_installed'),
    saveFit: (change) => invoke('models_fit_save', { change }),
    deleteModel: (name) => invoke('models_delete', { name }),
    testModel: (name, onEvent, context = null) => {
      const onStarted = new tauri.core.Channel();
      onStarted.onmessage = onEvent;
      return invoke('models_test', { name, onStarted, context });
    },
    cancelModelTest: () => invoke('models_test_cancel'),
    discoverModels: (query) => invoke('models_discover', { query }),
    /** { version, log_dir }: the app's version and the folder holding its log files. */
    appInfo: () => invoke('app_info'),
    /** Shows one of Observatory's own folders (or the measured models folder) in Explorer. */
    openFolder: (path) => invoke('open_folder', { path }),
    /** The newest telemetry sample (the Settings page reads the graphics card's memory). */
    telemetry: () => invoke('telemetry_snapshot'),
    // ---- Usage and Data (2d-5) ----
    /** Disk space and per-model totals; `fresh` measures now. The models folder is the saved
     *  `modelsFolder` setting (Ollama's default when empty). */
    usage: (fresh) => invoke('usage_get', { fresh }),
    // ---- S3: backup, restore and the trash (contract doc, section "Stage S3") ----
    /** { automaticBackups, pendingRestore, trashDays, emptyConfirm }. */
    backupStatus: () => invoke('backup_status'),
    /** Opens the system folder dialog (in Rust); { cancelled: true } or the verified backup. */
    backupCreate: () => invoke('backup_create'),
    /** Opens the folder dialog, checks the backup; { cancelled: true } or the dry-run report. */
    restoreCheck: () => invoke('restore_check'),
    /**
     * Stages the backup the last check passed, for the next start. `manifest` is that check's
     * manifestSha256: the core refuses if the backup is no longer what the owner saw (a hash,
     * not a path). Resolves the pending restore.
     */
    restoreStage: (manifest) => invoke('restore_stage', { manifest }),
    /** { cancelled }: whether a staged restore was dropped. */
    restoreCancel: () => invoke('restore_cancel'),
    /** { items: [{ id, chatId, title, deletedAt, daysLeft, messages, uploads, bytes }], days, folder }. */
    trashList: () => invoke('trash_list'),
    /** { chatId }; refused (with the reason) when a chat with that id is here. */
    trashRestore: (id) => invoke('trash_restore', { id }),
    trashDelete: (id) => invoke('trash_delete', { id }),
    /** { restored, refused: ["title: reason"] }. */
    trashRestoreAll: () => invoke('trash_restore_all'),
    /** `confirm` must be "EMPTY TRASH". { deleted }. */
    trashEmpty: (confirm) => invoke('trash_empty', { confirm }),
    // ---- M3: Undo records and workspace search vectors (data/recovery.rs) ----
    /** Sizes per workspace folder: { checkpoints, vectors, inBackups, confirmUnavailable }. */
    recovery: () => invoke('recovery_get'),
    /** Deletes the caches of commands (Linux): { cleared: false } when a running one delays it. */
    commandCachesClear: () => invoke('command_caches_clear'),
    /** Rust shows a native confirmation first; rejects with "Nothing was deleted." on Cancel. */
    recoveryCleanCheckpoints: (folder) => invoke('recovery_clean_checkpoints', { folder }),
    recoveryCleanVectors: (id) => invoke('recovery_clean_vectors', { id }),
    // ---- 2d-3/4: skills and Developer mode (see the contract doc, section 2d-3/4) ----
    /** Every skill, CORE.md, the switches and what skills cost per message. */
    skills: () => invoke('skills_list'),
    /** { entries }: the newest 100 loads, refusals and changes. */
    skillsAudit: () => invoke('skills_audit'),
    /** Exactly one of { enabled }, { skill: {name, on} }, { group: {name, on} }, { reset: true }. */
    skillsSwitch: (change) => invoke('skills_switch', { change }),
    /** { name, group, description, body, originalName? }. */
    skillsSave: (skill) => invoke('skills_save', { skill }),
    /** { name, confirm }: confirm repeats the name. */
    skillsDelete: (request) => invoke('skills_delete', { request }),
    /** { text }: replaces CORE.md. */
    skillsCore: (core) => invoke('skills_core', { core }),
    /** { path } → { settings, added }. */
    devFolderAdd: (folder) => invoke('dev_folder_add', { folder }),
    /** { path } → { settings }. */
    devFolderRemove: (folder) => invoke('dev_folder_remove', { folder }),
    /** No path: the allowed folders. Otherwise { path, parent, entries, more }. */
    devBrowse: (path) => invoke('dev_browse', path ? { path } : {}),
    /** { path, pdf? } → { attachment }. */
    devAttach: (file) => invoke('dev_attach', { file }),
    /** A PDF's bytes (ArrayBuffer), for the page to read its text. */
    devPdfBytes: (path) => invoke('dev_pdf_bytes', { path }),
    // ---- permissions (S2b; the contract's "Stage S2b" section) ----
    /** The permission state for a chat (null = the next new chat); `settings` inside to adopt. */
    permissionSetMode: (chatId, mode, useDefault = false) =>
      invoke('permission_set_mode', { chatId: chatId ?? null, mode, default: useDefault }),
    permissionRevokeTestTrust: (project) => invoke('permission_revoke_test_trust', { project }),
    setChatEffort: (chatId, effort) => invoke('chat_set_effort', { chatId: chatId ?? null, effort }),
    permissions: (chatId) => invoke('permissions_get', { chatId: chatId ?? null }),
    /** `target` 'chat' or 'default'. Raising shows a native confirmation first (Rust). */
    permissionSetProfile: (chatId, profile, target) =>
      invoke('permission_set_profile', { chatId: chatId ?? null, profile, target }),
    /** "Ask before each lookup"; turning it off is a raise (native confirmation). */
    permissionSetAsk: (ask, chatId) => invoke('permission_set_ask', { ask, chatId: chatId ?? null }),
    /** H2: the edit approval ('askEach', 'oncePerTask', 'allowInFolder'); asking less is confirmed natively. */
    permissionCommandRules: (expected, rules) => invoke('permission_command_rules', { expected, rules }),
    permissionSetEditApproval: (approval, chatId) =>
      invoke('permission_set_edit_approval', { approval, chatId: chatId ?? null }),
    /** Removes one saved "always" rule (as listed in `rules`). */
    permissionRuleRemove: (rule, chatId) => invoke('permission_rule_remove', { rule, chatId: chatId ?? null }),
    /** Removes every saved rule. */
    permissionRulesReset: (chatId) => invoke('permission_rules_reset', { chatId: chatId ?? null }),
    // ---- D20: plug-ins (the contract's "Stage D20" section). Each resolves the plug-in state. ----
    plugins: (chatId) => invoke('mcp_get', { chatId: chatId ?? null }),
    /** `kind` 'program' | 'script' | 'folder'. The file window opens in Rust; { path } (null = cancelled). */
    pluginPick: (kind) => invoke('mcp_pick', { kind }),
    /** { id?, name, path, script, args, env, timeoutSecs }. Saved switched off; what runs is confirmed again. */
    pluginSave: (plugin) => invoke('mcp_save', { chatId: null, plugin }),
    /** `action` 'enable' (native confirmation) | 'disable' | 'stop' | 'check' | 'resetTools' | 'remove'. */
    pluginAction: (id, action) => invoke('mcp_action', { chatId: null, id, action }),
    /** `setting` 'off' | 'ask' | 'allow' (native confirmation), `kind` as in the state's `kinds`. */
    pluginTool: (id, tool, { setting = null, kind = null, fingerprint = null }) => invoke('mcp_set_tool', { chatId: null, id, tool, setting, kind, fingerprint }),
    pluginDefinition: (id, tool) => invoke('mcp_tool_definition', { id, tool }),
    pluginChat: (chatId, id, on) => invoke('mcp_set_chat', { chatId: chatId ?? null, id, on }),
    /** Deletes every chat; `confirm` must be "DELETE ALL". { deleted }. */
    chatsDeleteAll: (confirm) => invoke('chats_delete_all', { confirm }),
    /** S1a: chat files the list left out. { folder, damagedFolder, files: [{file, reason, bytes, modified}] }. */
    chatsDamaged: () => invoke('chats_damaged'),
    /** S1a: moves one damaged chat file into chats\damaged (never deletes). { path, folder }. */
    chatMoveAside: (file) => invoke('chat_move_aside', { file }),
    // ---- S8a: Local AI and the setup (the contract's "Stage S8a" section) ----
    /** { state, owner, cacheType, version, reason, note, unloaded }. Also sent as the `local-ai` event. */
    localAiStatus: () => invoke('local_ai_status'),
    /** On: starts Ollama (or finds it already running). Resolves at once, often `starting`. */
    localAiStart: () => invoke('local_ai_start'),
    /** Off: unloads models, then stops only an Ollama that Observatory started. */
    localAiStop: () => invoke('local_ai_stop'),
    /** { ollama: {installed, path, foundBy, running, version, owner}, models: {folder, source, freeBytes}, otherApps, canInstallOllama }. */
    setupCheck: () => invoke('setup_check'),
    /**
     * Ollama downloads `name` (checked again in Rust). `expectedBytes` (the curated size) is
     * checked against the free space first. `onEvent` gets progress: { status, completed, total }.
     * Resolves { outcome: 'completed' | 'cancelled', name }.
     */
    modelsPull: (name, expectedBytes, onEvent = () => {}, { requireDiskCheck = false } = {}) => {
      const ch = new tauri.core.Channel();
      ch.onmessage = onEvent;
      return invoke('models_pull', { name, expectedBytes: expectedBytes ?? null, requireDiskCheck, onProgress: ch });
    },
    // ---- S16: knowledge collections (the contract's "Stage S16" section) ----
    /** { collections: [{ id, name, state, reason, files, passages, bytes, … }], job }. */
    knowledgeList: () => invoke('knowledge_list'),
    /** One collection with its sources and each file's state now. */
    knowledgeGet: (id) => invoke('knowledge_get', { id }),
    /** { state: 'ready' | 'off' | 'cloud' | 'missing' | 'unreachable', model, note }. */
    knowledgeEmbedding: () => invoke('knowledge_embedding'),
    knowledgeCreate: (name) => invoke('knowledge_create', { name }),
    knowledgeRename: (id, name) => invoke('knowledge_rename', { id, name }),
    knowledgeDelete: (id) => invoke('knowledge_delete', { id }),
    /** Resolves how many were deleted. */
    knowledgeDeleteAll: () => invoke('knowledge_delete_all'),
    /** Opens the system dialog (in Rust) for 'file' or 'folder', then indexes. Null: cancelled. */
    knowledgeAdd: (id, kind, onEvent = () => {}) => {
      const ch = new tauri.core.Channel();
      ch.onmessage = onEvent;
      return invoke('knowledge_add', { id, kind, onEvent: ch });
    },
    knowledgeRemoveSource: (id, source) => invoke('knowledge_remove_source', { id, source }),
    /** Indexes one source, or every one (null): `all` files again, or only what changed. */
    knowledgeIndex: (id, source, all, onEvent = () => {}) => {
      const ch = new tauri.core.Channel();
      ch.onmessage = onEvent;
      return invoke('knowledge_index', { id, source: source ?? null, all, onEvent: ch });
    },
    /** { sources: [{ id, new, changed, missing, problem }] }; reads no file. */
    knowledgeCheck: (id) => invoke('knowledge_check', { id }),
    /** Resolves whether a job was running. */
    knowledgeCancel: () => invoke('knowledge_cancel'),
    /** The bytes (ArrayBuffer) of the PDF a job asked about, by its one-time id. */
    knowledgePdfBytes: (id) => invoke('knowledge_pdf_bytes', { id }),
    knowledgePdfText: (id, pdf, error) => invoke('knowledge_pdf_text', { id, pdf, error }),
    // ---- H7: memory (the contract's "Stage H7" section) ----
    /** { scopes: [{ id, kind, name, folder, state, reason, current, memories }], damaged, maxTitle, maxBody }. */
    memoryList: () => invoke('memory_list'),
    /** Saves a new note, or with an `id` an edited one: { scope, id?, title, body }. */
    memorySave: (note) => invoke('memory_save', { note }),
    memoryPin: (scope, id, pinned) => invoke('memory_pin', { scope, id, pinned }),
    memoryDelete: (scope, id) => invoke('memory_delete', { scope, id }),
    /** Deletes a scope's notes (null: all of them). Resolves how many. */
    memoryForget: (scope) => invoke('memory_forget', { scope }),
    /** Opens the system dialog (in Rust). Resolves { path } or { cancelled: true }. */
    memoryExport: (scope) => invoke('memory_export', { scope }),
    /** Opens the system dialog (in Rust). Resolves { added, double, flagged, refused } or { cancelled: true }. */
    memoryImport: (scope, confirm = null) => invoke('memory_import', { scope, confirm }),
    /** Resolves whether a download was running. */
    modelsPullCancel: () => invoke('models_pull_cancel'),
    // ---- S8b: installing Ollama, signature checks, updates (the contract's "Stage S8b") ----
    /**
     * Downloads Ollama's installer from ollama.com, checks its signature (Ollama Inc.) and runs
     * it, visible, for this Windows user. `onEvent` gets { phase: 'downloading' | 'checking' |
     * 'installing', received, total }. Resolves { outcome: 'installed' | 'not-installed' |
     * 'cancelled', exitCode, check } (`check` is a fresh setupCheck).
     */
    ollamaInstall: (onEvent = () => {}) => {
      const ch = new tauri.core.Channel();
      ch.onmessage = onEvent;
      return invoke('ollama_install', { onProgress: ch });
    },
    /** Stops the installer download. Resolves whether one was running. */
    ollamaInstallCancel: () => invoke('ollama_install_cancel'),
    /** "Allow an unsigned Ollama": on shows a Windows confirmation first. Resolves the settings. */
    localAiAllowUnsigned: (allow) => invoke('local_ai_allow_unsigned', { allow }),
    /** { state, mode, disclosed, current, release: {version, notes, date} | null, received, total, reason, checkedAt, host }. Also the `updates` event. */
    updatesStatus: () => invoke('updates_status'),
    /** "Check for updates now" (works in every mode). Resolves the status. */
    updatesCheck: () => invoke('updates_check'),
    /** Downloads the update found; `onEvent` gets { received, total }. Resolves the status. */
    updatesDownload: (onEvent = () => {}) => {
      const ch = new tauri.core.Channel();
      ch.onmessage = onEvent;
      return invoke('updates_download', { onProgress: ch });
    },
    /** Stops a running update download. Resolves whether one was running. */
    updatesCancel: () => invoke('updates_cancel'),
    /** "Restart and update": Observatory closes and the installer runs in update mode. */
    updatesInstall: () => invoke('updates_install'),
    /** Opens one of the setup's outside links (js/setup/links.js) in the browser, after the core's checks. */
    openExternal: (url) => invoke('open_external', { url }),
    /** { first_run, ... }: what start-up found (the setup opens on a first run). */
    startupStatus: () => invoke('startup_status'),
    // ---- S12b: profiles, and theme and profile files (the contract's "Stage S12b") ----
    /** { builtIn: [{ id, name, description, tip, settings }] }. */
    appearanceProfiles: () => invoke('appearance_profiles'),
    /** `profile`: { builtIn: id } or a saved profile. { name, tip, changes: [{ key, label, from, to }], undo }. */
    profilePreview: (profile) => invoke('appearance_profile_preview', { profile }),
    /** Applies it; { settings, changes, undo }. Saving `undo` puts back what it changed. */
    profileApply: (profile) => invoke('appearance_profile_apply', { profile }),
    /** `kind` 'theme' | 'profile'. The folder dialog opens in Rust; { cancelled } or { path, folder, name }. */
    appearanceExport: (kind, item) => invoke('appearance_export', { kind, item }),
    /** The file dialog opens in Rust; { cancelled } or { kind, item, warnings } (checked; nothing saved). */
    appearanceImport: (kind) => invoke('appearance_import', { kind }),
  };
}

/** Sets `data-theme` on <html> ("system" removes it, so the system colours apply). */
export function applyTheme(theme) {
  setThemeAttribute(theme);
  try { localStorage.setItem(THEME_KEY, theme); } catch { /* preference only */ }
}

/** S12b: `data-theme` for a theme id (dark, light or a preset); anything else is "system". */
export function setThemeAttribute(theme) {
  const root = document.documentElement;
  if (theme !== 'system' && THEME_IDS.includes(theme)) {
    if (root.dataset.theme !== theme) root.dataset.theme = theme;
  } else if ('theme' in root.dataset) delete root.dataset.theme;
}

/** Applies the theme saved last time at once, before the settings arrive from Rust. */
export function applyCachedTheme() {
  let theme = null;
  try { theme = localStorage.getItem(THEME_KEY); } catch { /* preference only */ }
  setThemeAttribute(theme);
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
    /** Takes settings another command returned (skills switches, allowed folders). */
    adopt: (s) => (s && typeof s === 'object' ? set(s) : current),
    /** Calls `fn(settings)` after every change. Returns an unsubscribe function. */
    onChange(fn) {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
  };
}
