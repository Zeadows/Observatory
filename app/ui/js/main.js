// Entry point: starts the shell, then each page. Pages talk to the Rust core only through
// `window.__TAURI__` commands and events allowed in capabilities/default.json.

import './diag.js'; // first: listens for errors before any page code runs
import { startCloseGuard } from './leaveguard.js';
import { startShell, registerPage, addActions, setChatSource, navigate, setLabsVisible } from './shell.js';
import { startMonitor } from './pages/monitor.js';
import { startChat } from './pages/chat.js';
import { startSettings } from './pages/settings.js';
import { startLibrary, startLabs } from './pages/library.js';
import { startWorkflows } from './pages/workflows.js';
import { startModels } from './pages/models.js';
import { settingsApi, createSettings, applyCachedTheme } from './settings/store.js';
import { renderRoadmap } from './pages/roadmap.js';
import { runChatSelftest } from './selftest.js';
import { applyInterface, applyCachedInterface } from './settings/interface.js';
import { startLoadedCard } from './pages/loadedcard.js';
import { gameModeView } from './gamemodefmt.js';
import { startEventsCard } from './pages/eventscard.js';
import { startupStatus, showFatal, showWarnings } from './startup.js';
import { moveLocalStorageFolders } from './settings/migrate.js';
import { announce, startAnnouncer } from './announce.js';
import { plainError, failedTo } from './errorfmt.js';
import { syncErrorDetails } from './errorview.js';
import { createLocalAi } from './localai.js';
import { mountStatusChip } from './statuschip.js';
import { startAppMenu } from './appmenu.js';
import { startTitlebar } from './titlebar.js';
import { createSetup } from './setup/wizard.js';
import { createPulls, mountPullIndicator } from './setup/pulls.js';
import { runTour } from './setup/tour.js';
import { setupMode } from './setup/setupfmt.js';
import { startSetupNotice, startBackupReminder } from './setup/notices.js';
import { createUpdates, startUpdateNotice } from './updates.js';
import { setCommandAccess, setPlatform } from './platform.js';
import { startQuickTray } from './quicktray.js';
import { isMonitorWindow, startMonitorWindow, SPEED_EVENT } from './popout.js';
import { createMonitorWindow } from './monitorwindow.js';
import { createMonitorStrip } from './monitorstrip.js';
import { createLoadedSource } from './pages/loadedsource.js';
import { generationSpeed } from './genspeed.js';
import { interfaceOf } from './settings/interfacefmt.js';
import { toast } from './chat/dialog.js';
import { createAppearance } from './settings/appearanceapply.js';
import { createEditMode } from './editmode.js';

/** The pop-out Monitor window's label (monitor_window::LABEL in Rust). */
const POPOUT_LABEL = 'monitor';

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

/**
 * S10: the Monitor strip on the Chat page (Settings › Interface turns it on), sharing the
 * loaded-models source with the Monitor's card; and the speed sent to the pop-out Monitor.
 */
function startMonitorExtras(settings, monitorWindow, loadedSource) {
  const strip = createMonitorStrip({
    tauri,
    source: loadedSource,
    speed: generationSpeed,
    onPopOut: () => monitorWindow.open().catch((err) => showError(failedTo('open the pop-out Monitor', err))),
    onHide: async () => {
      try {
        await settings.save({ interface: { monitorStrip: false } });
        toast('Monitor strip hidden. Settings › Interface (or Ctrl+K) turns it back on.');
      } catch (err) {
        showError(failedTo('hide the Monitor strip', err));
      }
    },
  });
  document.querySelector('.chat-main > .chat-head')?.after(strip.el);
  let chatShown = false;
  const sync = () => {
    const on = interfaceOf(settings.current).monitorStrip;
    if (strip.el.hidden === on) strip.el.hidden = !on;
    strip.setActive(chatShown && on);
  };
  settings.onChange(sync);
  sync();
  // The pop-out gets the speed from here (it may not ask anything of the chats itself): on a
  // change, at most twice a second, and again every few seconds while it is open, so a window
  // opened after the last reply still shows it.
  let sendTimer = 0;
  const sendSpeed = () => {
    sendTimer = 0;
    const now = generationSpeed.current();
    if (!now || !monitorWindow.status?.open) return;
    Promise.resolve(tauri.event?.emitTo?.(POPOUT_LABEL, SPEED_EVENT, now)).catch(() => {});
  };
  generationSpeed.subscribe(() => { if (!sendTimer) sendTimer = setTimeout(sendSpeed, 500); });
  setInterval(sendSpeed, 3000);
  return {
    setChatShown(on) {
      chatShown = on;
      sync();
    },
    actions: [
      { id: 'monitor:popout', label: 'Monitor: pop out into its own window', hint: 'A small Monitor window you can keep on top while you chat',
        run: () => monitorWindow.open().catch((err) => showError(failedTo('open the pop-out Monitor', err))) },
      { id: 'monitor:strip', label: 'Monitor strip on Chat: show or hide', hint: 'GPU, VRAM, model and speed above the chat',
        run: () => settings.save({ interface: { monitorStrip: !interfaceOf(settings.current).monitorStrip } })
          .catch((err) => showError(failedTo('change the Monitor strip', err))) },
    ],
  };
}

/** S10: "Pop out" beside the Monitor's "Now" title. */
function mountPopOutButton(monitorWindow) {
  // S12a: the heading row is in index.html (with the freshness status); the button joins it.
  const head = document.querySelector('.monitor-now-head');
  if (!head) return;
  const b = document.createElement('button');
  b.type = 'button';
  b.className = 'btn btn-small monitor-popout-btn';
  b.textContent = 'Pop out';
  b.title = 'Open the Monitor in its own small window, which you can keep on top while you chat';
  b.addEventListener('click', () => monitorWindow.open().catch((err) => showError(failedTo('open the pop-out Monitor', err))));
  monitorWindow.subscribe((st) => {
    const text = st.open ? 'Bring pop-out to front' : 'Pop out';
    if (b.textContent !== text) b.textContent = text;
  });
  head.append(b);
}

async function start() {
  // S10: the pop-out Monitor window loads this same page with ?view=monitor and starts only
  // the Monitor (js/popout.js); it has its own, smaller capability.
  if (isMonitorWindow()) {
    await startMonitorWindow(tauri);
    return;
  }
  startAnnouncer(); // S6b: the two live regions exist before anything needs to speak
  applyCachedTheme(); // the last theme at once, before the settings arrive from the core
  applyCachedInterface(); // text size, density and send key, likewise
  // Asked before anything else: when the core could not open its data, no page starts and the
  // window explains why instead (lifecycle/startup.rs).
  const status = tauri?.core ? await startupStatus(tauri) : null;
  setPlatform(status?.platform); // S9: before any page words things for its system
  setCommandAccess(status?.commandAccess);
  // S12a: the window buttons first, so even a window that failed to start can be closed.
  try { startTitlebar(tauri, status?.platform ?? null); } catch (err) { console.error(err); }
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
  // Polish C: a close of the window with unsaved text is held by the core and asked about here.
  Promise.resolve(startCloseGuard({
    api: settings.api,
    listen: (name, fn) => tauri.event?.listen?.(name, fn),
  })).catch(() => {});
  settings.onChange((s) => {
    if (s) applyInterface(s);
    setLabsVisible(interfaceOf(s).showLabs, s?.interface?.labWorkflows !== false);
  });
  // S12b: the custom theme and custom CSS (settings/appearanceapply.js), and the "Edit
  // appearance" mode. Safe mode (Shift held at start, or --safe-mode) keeps both off.
  let appearance = null;
  let editMode = null;
  try {
    appearance = createAppearance({ settings, safeMode: status?.safe_mode === true, toast });
    editMode = createEditMode({ settings, appearance, navigate });
    addActions([{
      id: 'appearance:edit', label: 'Edit appearance', hint: 'Click any part of the window to change its colours and sizes',
      icon: ['M12 3a9 9 0 1 0 0 18c1.1 0 2-.9 2-2 0-.5-.2-1-.5-1.3-.3-.4-.5-.8-.5-1.3 0-1.1.9-2 2-2h2.4A4.6 4.6 0 0 0 22 9.8C22 5.9 17.5 3 12 3Z'],
      run: () => editMode.enter(),
    }]);
  } catch (err) {
    showError(`Your custom appearance could not be applied, so Observatory uses its normal look. ${plainError(err)}`);
  }
  const loaded = settings.load();
  // S8a: the Local AI control (top bar, Settings, setup) and the setup itself.
  let setup = null;
  let modelsPage = null;
  let chatPage = null;
  const openSetup = (step) => setup?.open(step ?? null);
  const localAi = createLocalAi(settings.api, {
    listen: (name, fn) => Promise.resolve(tauri.event?.listen?.(name, fn)).catch(() => null),
    openSetup,
  });
  // S12a: one status chip in the top bar (Local AI and what is loaded) and its panel. The
  // loaded-models source is shared with the Monitor strip and the Monitor's card (S10).
  const loadedSource = createLoadedSource(() => settings.api.loaded());
  mountStatusChip(document.querySelector('#status-chip'), document.querySelector('#status-panel'), {
    localAi,
    loaded: loadedSource,
    unload: (name) => settings.api.unload(name),
    openSetup,
    openSettings: () => navigate('settings', () => {
      document.querySelector('#settings-tab-general')?.click();
      document.querySelector('#local-ai-card')?.scrollIntoView({ block: 'start' });
    }),
    openMonitor: () => navigate('monitor'),
  });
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
    goModels: () => navigate('models', () => modelsPage?.openDiscover(true)),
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
  // S10: the pop-out Monitor window and the Monitor strip (one loaded-models source for the
  // strip and the Monitor's card).
  const monitorWindow = createMonitorWindow(tauri);
  monitorWindow.refresh().catch(() => {});
  let extras = null;
  try {
    extras = startMonitorExtras(settings, monitorWindow, loadedSource);
    addActions(extras.actions);
  } catch (err) {
    showError(`The Monitor strip did not start. ${plainError(err)} The Chat page works without it.`);
  }
  try {
    const chat = startChat(tauri, settings);
    chatPage = chat;
    registerPage('chat', {
      ...chat,
      setActive(on) {
        chat.setActive(on);
        extras?.setChatShown(on);
      },
    });
    addActions(chat.actions);
    setChatSource(chat.recentChats);
  } catch (err) {
    showError(PAGE_FAILED('Chat', err), { reload: true });
  }
  // S18a: quick ask and the tray (the box itself is quick.html).
  addActions(startQuickTray({
    api: settings.api,
    listen: (name, fn) => tauri.event?.listen?.(name, fn),
    settings,
    openChat: (id) => chatPage?.openChat(id),
    chatsChanged: (id) => chatPage?.chatChanged(id),
  }).actions);
  const library = startLibrary(settings, { pulls });
  window.addEventListener('observatory:open-knowledge', () => navigate('library', library.showKnowledge));
  registerPage('library', library);
  addActions(library.actions);
  startLabs(settings, { openWorkflows: () => navigate('workflows') });
  try {
    const workflows = startWorkflows(tauri, settings);
    registerPage('workflows', workflows);
    addActions(workflows.actions);
  } catch (err) {
    showError(PAGE_FAILED('Workflows', err), { reload: true });
  }
  let settingsPage = null;
  try {
    const page = startSettings(settings, {
      localAi, openSetup, updates, monitorWindow, appearance, openEditMode: () => editMode?.enter(),
    });
    settingsPage = page;
    registerPage('settings', page);
    addActions(page.actions);
  } catch (err) {
    showError(PAGE_FAILED('Settings', err), { reload: true });
  }
  try {
    modelsPage = startModels(settings, {
      localAi, pulls, loadedSource, openSetup,
      openGeneration: (name) => navigate('settings', () => settingsPage?.openGeneration(name)),
    });
    registerPage('models', modelsPage);
    addActions([
      { id: 'models:discover', label: 'Models: discover new models', hint: 'Search the Ollama and Hugging Face catalogs',
        route: 'models', run: () => modelsPage.openDiscover() },
      { id: 'models:unload', label: 'Models: unload a model', hint: 'Free the memory Ollama is using',
        route: 'models', run: () => modelsPage.openInstalled() },
    ]);
  } catch (err) {
    showError(PAGE_FAILED('Models', err), { reload: true });
  }
  startAppMenu(settings);
  const gameNotice = document.querySelector('#game-notice');
  const gameMonitor = document.querySelector('#game-monitor');
  const showGameMode = (status, trigger, serverKept) => {
    const view = gameModeView(status, trigger, serverKept === true);
    if (!view) return;
    const { active, detail } = view;
    if (gameNotice.textContent !== detail && active) gameNotice.textContent = detail;
    gameNotice.hidden = !active;
    if (gameMonitor.textContent !== detail) gameMonitor.textContent = detail;
    gameMonitor.hidden = false;
  };
  let gameEventReceived = false;
  Promise.resolve(tauri.event?.listen?.('game-mode', ({ payload }) => {
    gameEventReceived = true;
    showGameMode(payload?.status, payload?.trigger, payload?.server_kept);
  })).then(() => settings.api.telemetry()).then((sample) => {
    if (!gameEventReceived) showGameMode(sample.game_mode, sample.game_trigger, sample.game_server_kept);
  }).catch(() => {});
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
  // Once: the two folder settings move from localStorage into settings.json.
  let storage = null;
  try { storage = window.localStorage; } catch { /* no storage: nothing to move */ }
  await moveLocalStorageFolders(settings, storage).catch(() => []);
  // Asked once: the core says whether this is a self-test run (never true for the owner).
  const mode = (await tauri.core.invoke('selftest_mode').catch(() => null)) ?? { chat: false };
  const monitor = await startMonitor(tauri, { onError: showError, autoReport: !mode.chat });
  mountPopOutButton(monitorWindow);
  // The "Loaded models" card refreshes only while the Monitor is shown.
  const loadedCard = startLoadedCard(settings.api, undefined, { source: loadedSource });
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
