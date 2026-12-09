// Entry point: starts the shell, then each page. Pages talk to the Rust core only through
// `window.__TAURI__` commands and events allowed in capabilities/default.json.

import './diag.js'; // first: listens for errors before any page code runs
import { startShell, registerPage, addActions, setChatSource, navigate } from './shell.js';
import { startMonitor } from './pages/monitor.js';
import { startChat } from './pages/chat.js';
import { startSettings } from './pages/settings.js';
import { settingsApi, createSettings, applyCachedTheme } from './settings/store.js';
import { renderRoadmap } from './pages/roadmap.js';
import { runChatSelftest } from './selftest.js';
import { applyInterface, applyCachedInterface } from './settings/interface.js';
import { startLoadedCard } from './pages/loadedcard.js';
import { startEventsCard } from './pages/eventscard.js';
import { startupStatus, showFatal, showWarnings } from './startup.js';
import { moveLocalStorageFolders } from './settings/migrate.js';
import { announce, startAnnouncer } from './announce.js';
import { plainError } from './errorfmt.js';
import { syncErrorDetails } from './errorview.js';
import { createLocalAi, mountLocalAiButton } from './localai.js';
import { createSetup } from './setup/wizard.js';
import { createPulls, mountPullIndicator } from './setup/pulls.js';
import { runTour } from './setup/tour.js';
import { setupMode } from './setup/setupfmt.js';
import { startSetupNotice, startBackupReminder } from './setup/notices.js';
import { createUpdates, startUpdateNotice } from './updates.js';
import { setPlatform } from './platform.js';

const tauri = window.__TAURI__;

/**
 * The page-wide error banner (S6b wording rules: what happened, why, what to do). `message`
 * null clears it. `reload: true` adds a "Reload the window" button, for a page that failed to
 * start; the other pages keep working meanwhile.
 */
function showError(message, { reload = false } = {}) {
  const banner = document.querySelector('#error');
  if (!message) {
    banner.hidden = true;
    banner.replaceChildren();
    return;
  }
  const text = document.createElement('span');
  text.textContent = message;
  const parts = [text];
  if (reload) {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'btn btn-small';
    b.textContent = 'Reload the window';
    b.addEventListener('click', () => location.reload());
    parts.push(b);
  }
  if (banner.textContent !== message || banner.hidden) announce(message, { priority: 'assertive' });
  banner.replaceChildren(...parts);
  syncErrorDetails(text, message); // a message cut short gets "Show details"
  banner.hidden = false;
}

const PAGE_FAILED = (page, err) => `The ${page} page failed to start, so it is empty. ${plainError(err)} `
  + 'Reloading the window usually fixes it; your chats and settings are not affected.';

async function start() {
  startAnnouncer(); // S6b: the two live regions exist before anything needs to speak
  applyCachedTheme(); // the last theme at once, before the settings arrive from the core
  applyCachedInterface(); // text size, density and send key, likewise
  // Asked before anything else: when the core could not open its data, no page starts and the
  // window explains why instead (lifecycle/startup.rs).
  const status = tauri?.core ? await startupStatus(tauri) : null;
  setPlatform(status?.platform); // S9: before any page words things for its system
  if (status?.fatal) {
    showFatal(status);
    return;
  }
  renderRoadmap();
  startShell();
  if (!tauri?.core) {
    showError('Observatory core is not connected. Open this page through the Observatory app.');
    return;
  }
  showWarnings(status);
  // Settings and Chat first: they need no telemetry, so a Monitor failure must not take them
  // down. Loading the settings never throws (a failure is shown on the Settings page).
  const settings = createSettings(settingsApi(tauri));
  settings.onChange((s) => { if (s) applyInterface(s); });
  const loaded = settings.load();
  // S8a: the Local AI control (top bar, Settings, setup) and the setup itself.
  let setup = null;
  const openSetup = (step) => setup?.open(step ?? null);
  const localAi = createLocalAi(settings.api, {
    listen: (name, fn) => Promise.resolve(tauri.event?.listen?.(name, fn)).catch(() => null),
    openSetup,
  });
  mountLocalAiButton(document.querySelector('#local-ai'), localAi);
  localAi.refresh();
  // S8b: updates (the core checks at start-up, by the saved setting; the page only shows it).
  const updates = createUpdates(settings.api, {
    listen: (name, fn) => Promise.resolve(tauri.event?.listen?.(name, fn)).catch(() => null),
  });
  updates.refresh();
  // The running model download, shared by the setup and the top bar (Cancel works from both).
  const pulls = createPulls(settings.api);
  mountPullIndicator(document.querySelector('#pull-indicator'), pulls, { setupOpen: () => setup?.isOpen() ?? false });
  setup = createSetup({
    api: settings.api,
    settings,
    localAi,
    pulls,
    startTour: () => runTour({ navigate }),
    // "Try your first message": Chat, with a suggested message in the box (not sent).
    goChat: (prompt) => navigate('chat', () => {
      const input = document.querySelector('#chat-input');
      if (!input) return;
      if (prompt && !input.value.trim()) {
        input.value = prompt;
        input.dispatchEvent(new Event('input', { bubbles: true }));
      }
      input.focus();
    }),
  });
  // The chat page's banner asks for these (chat/models.js).
  window.addEventListener('observatory:open-setup', (e) => openSetup(e.detail?.step ?? null));
  window.addEventListener('observatory:local-ai-on', () => localAi.start());
  addActions([
    { id: 'local-ai:on', label: 'Local AI: turn on', hint: 'Start Ollama so chats can run', run: () => localAi.start() },
    { id: 'local-ai:off', label: 'Local AI: turn off', hint: 'Unload models and stop the Ollama Observatory started', run: () => localAi.stop() },
    { id: 'updates:check', label: 'Check for updates now', hint: 'Ask github.com once for a newer Observatory', run: () => updates.check() },
  ]);
  try {
    const chat = startChat(tauri, settings);
    registerPage('chat', chat);
    addActions(chat.actions);
    setChatSource(chat.recentChats);
  } catch (err) {
    showError(PAGE_FAILED('Chat', err), { reload: true });
  }
  try {
    const page = startSettings(settings, { localAi, openSetup, updates });
    registerPage('settings', page);
    addActions(page.actions);
  } catch (err) {
    showError(PAGE_FAILED('Settings', err), { reload: true });
  }
  await loaded;
  // S8a: on a first run the setup opens; a setup left open resumes; otherwise a notice offers it.
  const firstRun = status?.first_run === true;
  const mode0 = settings.current ? setupMode({ firstRun, settings: settings.current }) : 'none';
  startSetupNotice(document.querySelector('#setup-notice'), { settings, firstRun, openSetup, isSetupOpen: () => setup.isOpen() });
  startBackupReminder(document.querySelector('#backup-notice'), {
    settings,
    goBackup: () => navigate('settings', () => {
      document.querySelector('#settings-tab-data')?.click();
      document.querySelector('#settings-panel-data')?.scrollIntoView({ block: 'start' });
    }),
  });
  startUpdateNotice(document.querySelector('#update-notice'), {
    updates,
    settings,
    isSetupOpen: () => setup.isOpen(),
    goSettings: () => navigate('settings', () => {
      document.querySelector('#settings-tab-general')?.click();
      document.querySelector('#updates-card')?.scrollIntoView({ block: 'start' });
    }),
  });
  if (mode0 === 'wizard') setup.open('welcome');
  else if (mode0 === 'resume') setup.open();
  // Once: the models folder and LOCAL's folder move from localStorage into settings.json.
  let storage = null;
  try { storage = window.localStorage; } catch { /* no storage: nothing to move */ }
  await moveLocalStorageFolders(settings, storage).catch(() => []);
  // Asked once: the core says whether this is a self-test run (never true for the owner).
  const mode = (await tauri.core.invoke('selftest_mode').catch(() => null)) ?? { chat: false };
  const monitor = await startMonitor(tauri, { onError: showError, autoReport: !mode.chat });
  // The "Loaded models" card refreshes only while the Monitor is shown.
  const loadedCard = startLoadedCard(settings.api);
  // S5: the in-session event log (model loads, retries, errors, summaries), also only while shown.
  const eventsCard = startEventsCard((cmd, args) => tauri.core.invoke(cmd, args));
  registerPage('monitor', {
    ...monitor,
    setActive(on) {
      monitor.setActive(on);
      loadedCard.setActive(on);
      eventsCard.setActive(on);
    },
  });
  addActions(monitor.actions);
  if (mode.chat) runChatSelftest({ tauri, mode, monitor });
}

start().catch((err) => showError(`Observatory did not finish starting. ${plainError(err)} Reload the window to try again.`, { reload: true }));
