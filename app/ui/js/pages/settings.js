// Settings page: LOCAL's Settings window (public/js/settings/{general,model,generation,ui}.js)
// as an Observatory page with four tabs: General (custom instructions, about), Model
// (default model and a link to Models), Generation (thinking and sampling per
// model), Interface (settings/uitab.js), Developer (settings/devtab.js), Usage
// (disk space and totals) and Data (backups, trash, deleting chats).
//
// Live-view rule: every tab is built once; loading a model's details or a new settings object
// only rewrites the text, values and states that changed.

import { toast, confirmDialog, unsavedDialog } from '../chat/dialog.js';
import { setLeaveGuard, unsavedChanged } from '../leaveguard.js';
import { embeddingOnly } from '../chat/modelpick.js';
import { svgIcon } from '../icons.js';
import { startUsageTab } from '../settings/usage.js';
import { errorText, isRemoteId, isServerId, modelLabel, modelDisplayName, modelsFromReply } from '../chat/chatfmt.js';
import {
  THEMES, MAX_PROMPT, FIELDS, thinkFor, optionsFor, recommended, recLine, formatOption,
  inputBounds, cleanOptionInput, sameAsRecommended, contextNote, thinkingHelp,
} from '../settings/prefs.js';
import { button, card, row, toggle, note, showNote, resetButton } from '../settings/ui.js';
import { $, el, setText, setHidden } from '../dom.js';
import { pathButtons, openFolder } from '../settings/paths.js';
import { buildDevTab } from '../settings/devtab.js';
import { resetLine } from '../settings/resetrow.js';
import { buildUiTab } from '../settings/uitab.js';
import { buildAppearanceTab } from '../settings/appearancetab.js';
import { buildProfilesTab } from '../settings/profilestab.js';
import { buildAskCard } from '../settings/askcard.js';
import { buildEditCard } from '../settings/editcard.js';
import { buildPermRulesCard } from '../settings/permrules.js';
import { buildChatData } from '../settings/chatdata.js';
import { buildDataHealth } from '../settings/datahealth.js';
import { buildBackup } from '../settings/backup.js';
import { buildRecovery } from '../settings/recovery.js';
import { buildTrash } from '../settings/trash.js';
import { navigate } from '../shell.js';
import { buildSettingsSearch } from '../settings/search.js';
import { buildLocalAiCard } from '../settings/localaicard.js';
import { buildUpdatesCard } from '../settings/updatescard.js';
import { buildQuickAskCard } from '../settings/quickaskcard.js';
import { buildTrayCard } from '../settings/traycard.js';
import { buildGenFacts } from '../settings/genfacts.js';
import { buildServerCard, buildWorkspaceAccess } from '../settings/servercard.js';
import { serverContextText, serverFactsText, serverFieldNote } from '../settings/serverfmt.js';
import { buildEffortCard } from '../settings/effortcard.js';
import { buildToolProfileCard } from '../settings/toolprofile.js';
import { createCatalogRefresh, modelCatalogKey } from '../settings/store.js';
import { fitEstimate, noEstimateReason, contextFitNote } from '../settings/genfactsfmt.js';
import { cacheFor } from '../chat/fit.js';

const TAB_KEY = 'settings.tab';
const TABS = [
  { id: 'general', label: 'General', icon: ['M4 7h9', 'M17 7h3', 'M4 17h3', 'M11 17h9', 'M15 5a2 2 0 1 1 0 4a2 2 0 1 1 0-4z', 'M9 15a2 2 0 1 1 0 4a2 2 0 1 1 0-4z'] },
  { id: 'model', label: 'Model', icon: ['M8 8h8v8H8Z', 'M10 3v3M14 3v3M10 18v3M14 18v3M3 10h3M3 14h3M18 10h3M18 14h3'] },
  { id: 'generation', label: 'Generation', icon: ['M4 17a8 8 0 1 1 16 0', 'M12 17l4-5', 'M12 17h.01'] },
  // S12b: Appearance (settings/appearancetab.js) and Profiles (settings/profilestab.js)
  { id: 'appearance', label: 'Appearance', icon: ['M12 3a9 9 0 1 0 0 18c1.1 0 2-.9 2-2 0-.5-.2-1-.5-1.3-.3-.4-.5-.8-.5-1.3 0-1.1.9-2 2-2h2.4A4.6 4.6 0 0 0 22 9.8C22 5.9 17.5 3 12 3Z', 'M7.5 11.5h.01', 'M10 7.5h.01', 'M15 7.5h.01'] },
  { id: 'profiles', label: 'Profiles', icon: ['M4 6h16', 'M4 12h16', 'M4 18h10', 'M18 16l2 2-2 2'] },
  { id: 'interface', label: 'Interface', icon: ['M3 5h18v12H3z', 'M8 21h8', 'M12 17v4'] },
  // 2d-3/4: settings/skillstab.js and settings/devtab.js
  { id: 'developer', label: 'Developer', icon: ['M8 8l-4 4 4 4', 'M16 8l4 4-4 4', 'M13.5 5l-3 14'] },
  // 2d-5 (settings/usage.js); Data holds backups, trash and deleting chats
  { id: 'usage', label: 'Usage', icon: ['M4 20V10', 'M10 20V4', 'M16 20v-7', 'M22 20H2'] },
  { id: 'data', label: 'Data', icon: ['M4 6c0-1.7 3.6-3 8-3s8 1.3 8 3-3.6 3-8 3-8-1.3-8-3Z', 'M4 6v12c0 1.7 3.6 3 8 3s8-1.3 8-3V6', 'M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3'] },
];
const DEFAULT_TAB = 'general';
function savedTab() {
  try {
    const t = localStorage.getItem(TAB_KEY);
    return TABS.some((x) => x.id === t) ? t : null;
  } catch { return null; }
}

/** Rebuilds a select's options only when the list of names changed. */
function fillSelect(select, names, { label = (n) => n, missing = null, why = 'unavailable', empty = 'No models installed' } = {}) {
  const want = [...(missing && !names.includes(missing) ? [missing] : []), ...names];
  const key = JSON.stringify([want.map((name) => [name, label(name)]), missing, why, empty]);
  if (select.dataset.key !== key) {
    select.dataset.key = key;
    const options = want.map((n) => new Option(n === missing && !names.includes(n) ? `${modelDisplayName(n)} (${why})` : label(n), n));
    if (!options.length) options.push(new Option(empty, ''));
    select.replaceChildren(...options);
  }
  select.disabled = !names.length;
}

/**
 * Starts the Settings page. `settings` is the shared store (settings/store.js). Returns
 * { setActive(bool), actions } for the shell.
 */
export function startSettings(settings, {
  localAi = null, openSetup = () => {}, updates = null, monitorWindow = null, appearance = null, openEditMode = () => {},
} = {}) {
  const api = settings.api;
  // .page: the shell also writes data-page on .content, which comes first in the document.
  const page = $('.page[data-page="settings"]');
  const tabsEl = $('#settings-tabs');
  const panelsEl = $('#settings-panels');

  let active = false;
  let tab = savedTab() ?? DEFAULT_TAB;
  const emptyCatalog = { reachable: null, models: [], error: null };
  let models = emptyCatalog;
  let catalogKey = modelCatalogKey(settings.current);
  let modelsLoading = false;
  let requestedModel = null;
  let genModel = null; // the model the Generation tab shows
  const details = new Map(); // model → details, read fresh each time the page opens
  const current = () => settings.current;

  // ---- page-level problem: settings could not be read --------------------------------------
  const problem = el('div', 'error-banner settings-problem');
  problem.setAttribute('role', 'alert');
  problem.hidden = true;
  const problemText = el('span');
  const problemRetry = button('Try again', 'btn btn-small');
  problemRetry.addEventListener('click', () => settings.load());
  problem.append(problemText, problemRetry);
  panelsEl.append(problem);

  // ---- tabs ----------------------------------------------------------------------------------
  const tabButtons = new Map();
  const panels = new Map();
  for (const t of TABS) {
    const b = button('', 'settings-tab');
    b.id = `settings-tab-${t.id}`;
    b.setAttribute('role', 'tab');
    b.setAttribute('aria-controls', `settings-panel-${t.id}`);
    b.append(svgIcon(t.icon), el('span', '', t.label));
    b.addEventListener('click', () => showTab(t.id, { focus: false }));
    tabsEl.append(b);
    tabButtons.set(t.id, b);
    const panel = el('div', 'settings-panel');
    panel.id = `settings-panel-${t.id}`;
    panel.setAttribute('role', 'tabpanel');
    panel.setAttribute('aria-labelledby', b.id);
    panel.hidden = true;
    panelsEl.append(panel);
    panels.set(t.id, panel);
  }
  tabsEl.addEventListener('keydown', (e) => {
    const keys = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 };
    if (!(e.key in keys) && e.key !== 'Home' && e.key !== 'End') return;
    e.preventDefault();
    const i = TABS.findIndex((t) => t.id === tab);
    const next = e.key === 'Home' ? 0 : e.key === 'End' ? TABS.length - 1 : (i + keys[e.key] + TABS.length) % TABS.length;
    showTab(TABS[next].id, { focus: true });
  });

  // S6b: the search box over every tab (settings/search.js). Ctrl+F or "/" focuses it.
  const search = buildSettingsSearch({
    page, tabsEl, panels, tabs: TABS, isActive: () => active, showTab: (id) => showTab(id),
  });

  function showTab(id, { focus = false } = {}) {
    search?.end(); // opening a tab (a click, the palette, a link) ends a search
    tab = TABS.some((t) => t.id === id) ? id : DEFAULT_TAB;
    for (const [tid, b] of tabButtons) {
      const on = tid === tab;
      b.setAttribute('aria-selected', String(on));
      b.tabIndex = on ? 0 : -1;
      setHidden(panels.get(tid), !on);
    }
    if (focus) tabButtons.get(tab).focus();
    revealTab();
    try { localStorage.setItem(TAB_KEY, tab); } catch { /* preference only */ }
    if (active) refreshTab();
  }

  // When the tabs are one scrolling row (a narrow window), keep the open one in view.
  function revealTab() {
    requestAnimationFrame(() => tabButtons.get(tab)?.scrollIntoView({ block: 'nearest', inline: 'nearest' }));
  }

  // ---- Skills and Developer (their own modules) --------------------------------------------

  const devTab = buildDevTab(panels.get('developer'), settings, {
    details: () => details.get(current()?.model) ?? null,
  });
  const askCard = buildAskCard(panels.get('developer'), settings);
  const editCard = buildEditCard(panels.get('developer'), settings);
  const rulesCard = buildPermRulesCard(panels.get('developer'), settings);
  // ---- Interface (its own module): theme, text, keys, reasoning, shortcuts ------------------
  const openTab = (id, then) => {
    showTab(id);
    then?.();
  };
  const uiTab = buildUiTab(panels.get('interface'), settings, { openTab, monitorWindow });
  // S12b: Appearance and Profiles (only when the appearance runtime started).
  const appearanceTab = appearance
    ? buildAppearanceTab(panels.get('appearance'), settings, { appearance, openEditMode, openTab })
    : null;
  const profilesTab = buildProfilesTab(panels.get('profiles'), settings, { openTab });

  // ---- General: custom instructions ------------------------------------------------------
  const general = panels.get('general');
  const skillsLink = card(general, 'Skills', 'Manage your skills and standing rules in Library.');
  const openSkills = button('Open Skills in Library');
  openSkills.addEventListener('click', () => navigate('library', () => document.querySelector('#library-skills-title')?.focus()));
  skillsLink.append(openSkills);

  const monitorPrefs = card(general, 'Monitor');
  const contextPrefs = card(general, 'Chat context');
  const generalSwitches = [
    ['autoCompact', 'Automatically compact older messages', 'Before a local request uses more than about 80% of the context, summarise older turns. The two newest turns and all original messages are kept.', contextPrefs],
    ['workspaceEmbeddingCpu', 'Run workspace embeddings on the CPU', 'Leave graphics memory available to the chat model during workspace search.', contextPrefs],
    ['gameMode', 'Game mode', 'Pause chat work between steps when a full-screen app or heavy graphics activity is detected. While a server of your own on this PC writes a reply, only a full-screen app or the program in front counts, because the server itself keeps the graphics card busy. Detection is available on Windows.'],
    ['gameModeUnload', 'Unload models in Game mode', 'Free graphics memory after active model requests finish. Models load again when needed. Only Ollama\'s models can be unloaded.'],
  ].map(([key, label, description, group = monitorPrefs]) => {
    const setting = row(group, label, description);
    let saving = false;
    const save = async (on) => {
      saving = true;
      sync(current());
      try {
        await settings.save({ [key]: on });
      } catch (err) {
        toast(errorText(err), { kind: 'error' });
      } finally {
        saving = false;
        sync(current());
      }
    };
    const control = toggle(label, save);
    const reset = resetLine(label, 'On', () => save(true));
    setting.text.append(reset.el);
    setting.control.append(control.el);
    function sync(s) {
      control.input.checked = s?.[key] !== false;
      control.input.disabled = !s || saving;
      reset.sync(control.input.checked);
    }
    return sync;
  });
  const energyRow = row(monitorPrefs, 'Electricity price per kWh',
    'Optional. Enter the rate in your local currency to estimate the cost of GPU energy used during a reply.');
  const energyRate = el('input', 'set-number num');
  energyRate.type = 'number';
  energyRate.min = '0';
  energyRate.max = '10000';
  energyRate.step = 'any';
  energyRate.placeholder = 'Off';
  energyRate.setAttribute('aria-label', 'Electricity price per kWh');
  energyRow.control.append(energyRate);
  async function saveEnergyRate(value) {
    energyRate.disabled = true;
    try {
      await settings.save({ energyCostPerKwh: value });
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    } finally {
      syncEnergyRate(current());
    }
  }
  const energyReset = resetLine('electricity price', 'Off', () => saveEnergyRate(null));
  energyRow.text.append(energyReset.el);
  function syncEnergyRate(s) {
    const rate = s?.energyCostPerKwh;
    const valid = Number.isFinite(rate) && rate >= 0 && rate <= 10000;
    if (document.activeElement !== energyRate) energyRate.value = valid ? String(rate) : '';
    energyRate.disabled = !s;
    energyReset.sync(!valid);
  }
  energyRate.addEventListener('change', () => {
    if (!energyRate.reportValidity()) return;
    saveEnergyRate(energyRate.value === '' ? null : energyRate.valueAsNumber);
  });
  const ci = card(general, 'Custom instructions',
    'Sent to the model at the start of every chat as its system prompt. For example: "Answer in British English. Keep replies short."');
  const promptEl = el('textarea', 'set-textarea');
  promptEl.rows = 7;
  promptEl.maxLength = MAX_PROMPT;
  promptEl.placeholder = 'No custom instructions';
  promptEl.spellcheck = true;
  promptEl.setAttribute('aria-label', 'Custom instructions');
  const promptBar = el('div', 'set-bar');
  const promptCount = el('span', 'set-help num');
  const promptRevert = button('Undo changes');
  const promptSave = button('Save', 'btn btn-primary');
  // Saved shows as plain text, not as a button that looks clickable.
  const promptSaved = el('span', 'set-help set-saved', 'Saved');
  const promptUnsaved = el('span', 'set-unsaved', 'Unsaved changes');
  promptUnsaved.id = 'prompt-unsaved';
  promptBar.append(promptCount, promptSaved, promptUnsaved, promptRevert, promptSave);
  ci.append(promptEl, promptBar);
  let savedPrompt = '';
  let promptSaving = null; // the save in progress
  const promptDirty = () => promptEl.value !== savedPrompt;

  function syncPrompt() {
    const n = promptEl.value.length;
    setText(promptCount, `${n.toLocaleString('en-GB')} / ${MAX_PROMPT.toLocaleString('en-GB')} characters`);
    const dirty = promptDirty();
    promptSave.disabled = !dirty || Boolean(promptSaving) || !current();
    setText(promptSave, promptSaving ? 'Saving…' : 'Save');
    setHidden(promptSave, !dirty && !promptSaving);
    setHidden(promptSaved, dirty || promptSaving || !current());
    setHidden(promptRevert, !dirty || Boolean(promptSaving));
    setHidden(promptUnsaved, !dirty);
    promptEl.classList.toggle('is-unsaved', dirty);
    if (dirty) promptEl.setAttribute('aria-describedby', promptUnsaved.id);
    else promptEl.removeAttribute('aria-describedby');
    unsavedChanged();
  }

  /** Resolves true once the box's text is the saved text. */
  function savePrompt() {
    if (promptSaving) return promptSaving.then(() => !promptDirty());
    if (!promptDirty() || !current()) return Promise.resolve(!promptDirty());
    const value = promptEl.value;
    promptSaving = settings.save({ systemPrompt: value }).then(() => {
      savedPrompt = value;
      toast('Custom instructions saved. They apply from your next message.');
      return true;
    }, (err) => {
      toast(errorText(err), { kind: 'error' });
      return false;
    }).finally(() => {
      promptSaving = null;
      syncPrompt();
    });
    syncPrompt();
    return promptSaving;
  }

  function discardPrompt() {
    promptEl.value = savedPrompt;
    syncPrompt();
  }

  /** Back to the box, wherever on the page the owner was. */
  function editPrompt() {
    showTab('general');
    promptEl.focus();
  }

  // Polish C: leaving Settings or closing the window with unsaved text asks first.
  setLeaveGuard('settings', {
    dirty: promptDirty,
    async ask() {
      const choice = await unsavedDialog({
        title: 'Save your custom instructions?',
        message: 'The text in Settings > General has unsaved changes.',
      });
      if (choice === 'discard') {
        discardPrompt();
        return true;
      }
      if (choice === 'save' && (await savePrompt())) return true;
      editPrompt();
      return false;
    },
  });
  promptEl.addEventListener('input', syncPrompt);
  promptEl.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      savePrompt();
    }
  });
  promptSave.addEventListener('click', savePrompt);
  promptRevert.addEventListener('click', () => {
    discardPrompt();
    promptEl.focus();
  });

  // S8a: Local AI (On/Off and its two switches), Run setup again, Find your own model.
  const localAiCard = localAi ? buildLocalAiCard(general, settings, localAi, { openSetup }) : null;
  // S18a: quick ask and the tray, both off by default.
  const quickAskCard = buildQuickAskCard(general, api);
  const trayCard = buildTrayCard(general, api);
  // S8b: updates (mode, what a check sends, Check for updates now, Restart and update).
  const updatesCard = updates ? buildUpdatesCard(general, settings, updates) : null;

  // About: where the log lives, with Open folder (Explorer, through the core's folder check)
  // and Copy path.
  const aboutApp = card(general, 'About Observatory');
  const aboutTitle = aboutApp.querySelector('h3');
  aboutTitle.tabIndex = -1;
  const logRow = row(aboutApp, 'Log folder',
    'Start-ups, errors and how long each chat reply took are written here. Your messages and replies never are. Each file is capped at 1 MiB; the two older ones are kept.');
  logRow.row.classList.add('set-row-wide');
  const logPath = el('div', 'set-path', 'Looking up…');
  const logButtons = pathButtons(api, { what: 'the log folder' });
  const logLine = el('div', 'path-line');
  logLine.append(logPath, logButtons.el);
  logRow.control.append(logLine);
  let logDir = null;
  const versionRow = row(aboutApp, 'Version');
  const versionText = el('div', 'set-help num', '');
  versionRow.control.append(versionText);
  api.appInfo().then((info) => {
    setText(logPath, info.log_dir);
    logPath.dataset.logDir = info.log_dir; // marks it as read (the self-test looks for it)
    logDir = info.log_dir;
    logButtons.set(info.log_dir);
    setText(versionText, info.version);
  }).catch(() => {
    setText(logPath, 'Not available');
  });

  // ---- Model: default model, about it, loaded models ------------------------------------------
  const modelPanel = panels.get('model');
  const pick = card(modelPanel, 'Model',
    'Choose from this PC’s Ollama and the connections turned on below. Your choice applies from the next message.');
  const pickRow = row(pick, 'Default model', 'New chats and Side Chat use it. A chat you open keeps the model it last used.');
  pickRow.row.classList.add('set-row-wide');
  const modelSelect = el('select', 'set-select');
  modelSelect.setAttribute('aria-label', 'Default model');
  pickRow.control.append(modelSelect);
  const pickNote = note(pick);
  const pickRetryBar = el('div', 'set-bar');
  const pickRetry = button('Try again');
  pickRetry.addEventListener('click', () => refreshModels());
  pickRetryBar.append(pickRetry);
  pickRetryBar.hidden = true;
  pick.append(pickRetryBar);

  modelSelect.addEventListener('change', async () => {
    const name = modelSelect.value;
    if (!name || name === current()?.model) return;
    modelSelect.disabled = true;
    try {
      await settings.save({ model: name });
      toast(`New chats will use ${modelDisplayName(name)}.`);
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
    modelSelect.disabled = !models.models.length;
    syncModelPanel();
  });

  const library = card(modelPanel, 'Model library',
    'See installed models, free their memory, run a local test or find a new model.');
  const openModels = button('Open Models');
  openModels.addEventListener('click', () => navigate('models'));
  library.append(openModels);

  const remote = card(modelPanel, 'Ollama on another computer',
    'The selected computer receives chats and attachments. Workspace access starts off and needs separate approval. Use a trusted network. HTTP does not encrypt the connection.');
  const remoteForm = el('form', 'set-card-form remote-ollama-form');
  remote.append(remoteForm);
  const addressRow = row(remoteForm, 'Ollama address',
    'Enter an HTTP or HTTPS server address and port. You’ll confirm each new address.');
  addressRow.row.classList.add('set-row-wide');
  const address = el('input', 'set-select');
  address.type = 'url';
  address.required = true;
  address.maxLength = 512;
  address.placeholder = 'http://192.168.1.20:11434';
  address.setAttribute('aria-label', 'Ollama address');
  address.autocomplete = 'off';
  address.spellcheck = false;
  addressRow.control.append(address);
  const onlyRow = row(remoteForm, 'Model sources', 'This setting applies to model selection for Chat and Side Chat.');
  const sources = el('select', 'set-select');
  sources.setAttribute('aria-label', 'Model sources');
  sources.append(new Option('Both computers', 'both'), new Option('Only the other computer', 'remote'));
  onlyRow.control.append(sources);
  const remoteBar = el('div', 'set-bar');
  const saveRemote = button('Save Ollama address', 'btn btn-primary');
  saveRemote.type = 'submit';
  const resetRemote = resetLine('Ollama on another computer', 'Off, this computer only', () => updateRemote(null));
  remoteBar.append(resetRemote.el, saveRemote);
  remoteForm.append(remoteBar);
  const remoteAccess = buildWorkspaceAccess(remote, (workspaceCapability, allow) => updateRemote({ address: savedAddress, workspaceCapability, allow }));
  const remoteNote = note(remote);
  let addressSaving = false;
  let savedAddress;
  let savedSources;
  function syncRemote(s) {
    const config = s?.remoteOllama;
    const nextAddress = config?.address ?? '';
    const nextSources = config?.only ? 'remote' : 'both';
    if (savedAddress !== nextAddress || savedSources !== nextSources) {
      address.value = nextAddress;
      sources.value = nextSources;
    }
    savedAddress = nextAddress;
    savedSources = nextSources;
    resetRemote.sync(!config);
    address.disabled = sources.disabled = !s || addressSaving;
    saveRemote.disabled = !s || addressSaving || !address.value.trim()
      || (config?.approved === true && address.value.trim() === savedAddress && sources.value === savedSources);
    setText(saveRemote, addressSaving ? 'Saving…' : config?.approved === false ? 'Confirm Ollama address' : 'Save Ollama address');
    remoteAccess.sync(config, addressSaving);
  }
  async function updateRemote(value) {
    if (addressSaving) return;
    addressSaving = true;
    showNote(remoteNote, null);
    syncRemote(current());
    try {
      settings.adopt(await api.saveRemoteOllama(value));
      address.value = savedAddress;
      sources.value = savedSources;
      if (value?.workspaceCapability) {
        showNote(remoteNote, value.allow ? 'Workspace access updated.' : 'Workspace access revoked.');
      } else {
        showNote(remoteNote, value ? 'Address saved. Choose a model to select which computer receives the next chat.' : 'Other computer turned off. Address and workspace approvals cleared.');
        window.dispatchEvent(new Event('observatory:models-changed'));
      }
    } catch (err) {
      showNote(remoteNote, errorText(err), 'error');
    } finally {
      addressSaving = false;
      syncRemote(current());
    }
  }
  address.addEventListener('input', () => syncRemote(current()));
  sources.addEventListener('change', () => syncRemote(current()));
  remoteForm.addEventListener('submit', (event) => {
    event.preventDefault();
    if (!saveRemote.disabled) updateRemote({ address: address.value.trim(), only: sources.value === 'remote' });
  });
  const serverCard = buildServerCard(modelPanel, settings, { catalog: () => models });
  window.addEventListener('observatory:models-changed', () => { if (active) refreshModels(); });

  // ---- Generation: thinking and sampling for one model --------------------------------------
  const gen = panels.get('generation');
  const genPick = card(gen, null);
  const genPickRow = row(genPick, 'Settings for', 'Thinking and generation settings are kept per model. Changes apply from your next message.');
  genPickRow.row.classList.add('set-row-wide');
  const genSelect = el('select', 'set-select');
  genSelect.setAttribute('aria-label', 'Model these settings are for');
  genPickRow.control.append(genSelect);
  const genNote = note(genPick);
  genSelect.addEventListener('change', () => {
    genModel = genSelect.value || null;
    syncGeneration({ fetch: true });
  });

  const th = card(gen, 'Thinking');
  const thinkRow = row(th, 'Think before answering', '');
  const thinkToggle = toggle('Think before answering', async (v, input) => {
    if (!genModel) return;
    try {
      await settings.saveModel({ model: genModel, think: v });
    } catch (err) {
      input.checked = !v;
      toast(errorText(err), { kind: 'error' });
    }
  });
  thinkRow.control.append(thinkToggle.el);
  // H1: this model's tool profile (settings/toolprofile.js).
  const effortCard = buildEffortCard(gen, settings, { model: () => genModel, details: () => genDetails() });
  const toolCard = buildToolProfileCard(gen, settings, { model: () => genModel, details: () => genDetails() });

  const gs = card(gen, 'Generation settings');
  const fieldRows = new Map(); // key → { row, rec, input, warn? }
  for (const f of FIELDS) {
    const r = row(gs, f.label, f.help);
    r.row.classList.add('set-row-field');
    const rec = el('div', 'set-rec num');
    r.text.append(rec);
    const input = document.createElement('input');
    input.type = 'number';
    input.className = 'set-number num';
    input.step = String(f.step);
    input.setAttribute('aria-label', f.label);
    // Per-row reset, only while this value differs from the recommended one.
    const reset = resetButton('Reset', () => resetOption(f));
    r.control.append(reset.el, input);
    const entry = { row: r.row, help: r.help, rec, input, reset, warn: null, last: null };
    if (f.key === 'num_ctx') {
      entry.warn = note(r.text);
      input.addEventListener('input', () => syncContextNote(Number(input.value)));
    }
    input.addEventListener('change', () => saveOption(f, entry));
    fieldRows.set(f.key, entry);
  }
  const genBar = el('div', 'set-bar');
  const genHint = el('span', 'set-help', 'A dot marks values you have changed.');
  const resetBtn = button('Reset to recommended');
  resetBtn.addEventListener('click', resetOptions);
  genBar.append(genHint, resetBtn);
  gs.append(genBar);
  // S10: the model's facts and what fits on the graphics card, right under the context control.
  const genFacts = buildGenFacts();
  fieldRows.get('num_ctx').row.after(genFacts.el);
  const detailErrors = new Map(); // model → why its details couldn't be read

  // The graphics card's memory as the Monitor reads it, for the context warning (null when
  // there is no NVIDIA reading; the warning then says the card could not be read).
  // S10: the whole reading and what Ollama has loaded, for the fit estimate (chat/fit.js).
  let vramTotal = null;
  let gpuNow = null; // the telemetry sample's gpu, or null before the first read
  let ramNow = null; // and its total system memory
  let loadedNow = []; // models_loaded, for the memory a model already holds
  let cacheType = null;
  async function readVram() {
    try {
      const [sample, status] = await Promise.all([
        api.telemetry(),
        api.localAiStatus().catch(() => null),
      ]);
      gpuNow = sample?.gpu ?? null;
      ramNow = sample?.memory_total_bytes ?? null;
      cacheType = status?.cacheType ?? null;
      vramTotal = sample?.gpu?.state === 'running' ? sample.gpu.memory_total_bytes ?? null : null;
    } catch {
      gpuNow = null;
      vramTotal = null;
    }
    if (vramTotal && models.reachable) {
      try {
        const got = await api.loaded();
        loadedNow = Array.isArray(got) ? got : [];
      } catch {
        loadedNow = [];
      }
    }
    syncContextNote(Number(fieldRows.get('num_ctx').input.value));
  }

  function genDetails() {
    return genModel ? details.get(genModel) ?? null : null;
  }

  /** What the fit estimate needs for the Generation tab's model. */
  function fitInputs() {
    const d = genDetails();
    return {
      size: models.models.find((m) => m.name === genModel)?.size_bytes ?? null,
      shape: d?.shape ?? null,
      gpu: isRemoteId(genModel) ? null : gpuNow,
      ramBytes: ramNow,
      holding: loadedNow.find((l) => l.name === genModel)?.sizeVram ?? 0,
      maxContext: d?.maxContext ?? null,
      cache: cacheFor(cacheType),
    };
  }

  function syncFacts() {
    const name = genModel;
    const d = genDetails();
    let status = null;
    if (models.reachable === false) status = 'The model’s facts appear when Ollama is running.';
    else if (models.reachable === null) status = 'Asking Ollama for your models…';
    else if (!models.models.length) status = 'No models are installed, so there are no facts to show.';
    else if (!name) status = 'Choose a model above to see its facts.';
    else if (!d && detailErrors.has(name)) status = `Couldn't read details for ${modelDisplayName(name)}. ${detailErrors.get(name)}`;
    else if (!d) status = 'Reading model details…';
    if (!status && isServerId(name)) status = serverFactsText(d);
    if (status) {
      genFacts.sync({ status, name: modelDisplayName(name) || null });
      return;
    }
    const inputs = fitInputs();
    const est = fitEstimate(inputs);
    genFacts.sync({ name: modelDisplayName(name), details: d, size: inputs.size, est, estReason: est ? null : noEstimateReason(inputs) });
  }

  function syncContextNote(value) {
    const d = isServerId(genModel) ? null : genDetails();
    const w = fieldRows.get('num_ctx').warn;
    const n = d && Number.isFinite(value) ? contextNote(value, d, vramTotal) : null;
    // S10: how the value compares with what fits on the card, said first when it is past it.
    const fit = d && Number.isFinite(value) ? contextFitNote(value, fitInputs()) : null;
    const text = [fit?.warn ? fit.text : null, n?.text, fit && !fit.warn ? fit.text : null].filter(Boolean).join(' ');
    showNote(w, text || null, fit?.warn || n?.warn ? 'warn' : 'info');
    syncFacts();
  }

  async function saveOption(f, entry) {
    const d = genDetails();
    if (!d || !genModel) return;
    const { rec } = recommended(d, { server: isServerId(genModel) });
    const bounds = inputBounds(f, d);
    const v = cleanOptionInput(f, entry.input.value, rec[f.key], bounds);
    entry.input.value = formatOption(v);
    const same = sameAsRecommended(v, rec[f.key]);
    if (f.key === 'num_ctx') syncContextNote(v);
    try {
      await settings.saveModel({ model: genModel, options: { [f.key]: same ? null : v } });
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
      syncGeneration();
    }
  }

  /** One setting back to its recommended value (no confirmation: one click undoes one change). */
  async function resetOption(f) {
    if (!genModel) return;
    try {
      await settings.saveModel({ model: genModel, options: { [f.key]: null } });
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
  }

  async function resetOptions() {
    if (!genModel) return;
    const name = genModel;
    const ok = await confirmDialog({
      title: 'Reset to recommended?',
      message: `All generation settings for ${modelDisplayName(name)} go back to the recommended values. The thinking switch is kept.`,
      confirmLabel: 'Reset',
    });
    if (!ok) return;
    try {
      await settings.saveModel({ model: name, reset: true });
      toast('Back to recommended values.');
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
  }

  /** Writes the Generation tab for `genModel` from its details and the current settings. */
  function syncGeneration({ fetch = false } = {}) {
    const name = genModel;
    const d = genDetails();
    if (fetch && name && !details.has(name) && models.reachable) {
      detailErrors.delete(name);
      loadDetails(name).then(() => { if (genModel === name) syncGeneration(); }, (err) => {
        detailErrors.set(name, errorText(err));
        if (genModel === name) syncFacts();
      });
    }
    const ready = Boolean(d && current());
    const s = current();
    // Thinking
    thinkToggle.input.checked = Boolean(name && thinkFor(s, name));
    thinkToggle.input.disabled = !ready || !d.thinking;
    const server = isServerId(name);
    setText(thinkRow.help, thinkingHelp(name, d, { server }));
    thinkRow.row.classList.toggle('is-off', Boolean(d && !d.thinking));
    effortCard.sync();
    toolCard.sync();
    // Sampling
    const rec = d ? recommended(d, { server }) : null;
    const opts = name ? optionsFor(s, name) : {};
    for (const f of FIELDS) {
      const entry = fieldRows.get(f.key);
      entry.input.disabled = !ready;
      setText(entry.help, f.help + (server ? serverFieldNote(f.key) : ''));
      if (!rec) {
        setText(entry.rec, 'Recommended: …');
        if (document.activeElement !== entry.input) entry.input.value = '';
        entry.row.classList.remove('changed');
        entry.reset.show(false);
        continue;
      }
      if (server && f.key === 'num_ctx') {
        // The server's own: shown, never sent, and a value saved here before does not count.
        entry.input.disabled = true;
        entry.input.value = String(d.configuredContext ?? s?.compatibleServer?.contextLength ?? '');
        setText(entry.rec, serverContextText(d, s?.compatibleServer));
        entry.row.classList.remove('changed');
        entry.reset.show(false);
        continue;
      }
      const bounds = inputBounds(f, d);
      entry.input.min = String(bounds.min);
      entry.input.max = String(bounds.max);
      setText(entry.rec, recLine(f, rec.rec[f.key], rec.source[f.key]));
      const stored = opts[f.key];
      const changed = typeof stored === 'number';
      entry.row.classList.toggle('changed', changed);
      entry.reset.show(changed && ready, rec.rec[f.key] === null ? 'Back to your server’s own setting' : `Back to ${formatOption(rec.rec[f.key])}, the recommended value`);
      if (document.activeElement !== entry.input) entry.input.value = formatOption(changed ? stored : rec.rec[f.key]);
    }
    resetBtn.disabled = !ready || !Object.keys(opts).length;
    syncContextNote(Number(fieldRows.get('num_ctx').input.value));
  }

  // ---- data ------------------------------------------------------------------------------

  async function loadDetails(name) {
    try {
      const d = await api.details(name);
      details.set(name, d);
      return d;
    } catch (err) {
      details.delete(name);
      throw err;
    }
  }

  const isEmbedding = (name) => embeddingOnly(details.get(name));
  /** The installed models that can chat, by the chat picker's check: no embedding-only ones. */
  const modelNames = () => models.models.map((m) => m.name).filter((name) => !isEmbedding(name));
  const noModels = () => (models.models.length ? 'No chat models installed' : 'No models installed');

  /** What each installed model can do, a few at a time; the lists redraw when one cannot chat. */
  async function readCapabilities() {
    const catalog = models;
    for (const { name } of catalog.models) {
      if (models !== catalog) return;
      if (details.has(name)) continue;
      try {
        await loadDetails(name);
      } catch { continue; } // unknown: it stays in the lists
      if (models === catalog && isEmbedding(name)) {
        syncModelPanel();
        syncGenPicker();
        syncGeneration();
      }
    }
  }

  function ollamaProblem() {
    const connection = [models.remoteError, models.serverError].filter(Boolean).join(' ');
    if (connection) return connection;
    if (models.reachable === false) return `Couldn't reach Ollama${models.error ? `: ${models.error}` : ''}. Start Ollama, then try again.`;
    if (models.reachable && !models.models.length) return 'No models are installed on the enabled machines.';
    return null;
  }

  function syncModelPanel() {
    const s = current();
    const names = modelNames();
    const def = s?.model ?? null;
    fillSelect(modelSelect, names, {
      missing: models.reachable ? def : null,
      why: isEmbedding(def) ? 'embeddings only' : 'unavailable',
      empty: noModels(),
      label: (n) => modelLabel(models.models.find((m) => m.name === n) ?? { name: n }),
    });
    if (def && [...modelSelect.options].some((o) => o.value === def)) modelSelect.value = def;
    modelSelect.disabled = !names.length || !s;
    serverCard.sync();
    const issue = ollamaProblem();
    showNote(pickNote, issue ?? (models.reachable === null ? 'Asking Ollama for your models…' : null), issue ? 'error' : 'info');
    setHidden(pickRetryBar, !issue);
    pickRetry.disabled = modelsLoading;
    setText(pickRetry, modelsLoading ? 'Checking…' : 'Try again');
  }

  function syncGenPicker() {
    const names = modelNames();
    if (requestedModel && names.includes(requestedModel)) genModel = requestedModel;
    if (!modelsLoading) requestedModel = null;
    if (!genModel || !names.includes(genModel)) {
      const def = current()?.model;
      genModel = names.includes(def) ? def : names[0] ?? null;
    }
    fillSelect(genSelect, names, { empty: noModels(), label: (n) => modelLabel(models.models.find((m) => m.name === n) ?? { name: n }) });
    if (genModel) genSelect.value = genModel;
    showNote(genNote, ollamaProblem(), 'error');
  }

  const { refresh: refreshModels, invalidate: invalidateModels } = createCatalogRefresh(async () => {
    modelsLoading = true;
    syncModelPanel();
    try {
      const r = await api.models();
      return modelsFromReply(r);
    } catch (err) {
      return { reachable: false, models: [], error: errorText(err) };
    }
  }, (catalog) => {
    models = catalog;
    modelsLoading = false;
    syncModelPanel();
    syncGenPicker();
    refreshTab();
    readCapabilities();
  });

  // ---- Usage and Data (2d-5): built by their own modules ------------------------------------
  const usageTab = startUsageTab(panels.get('usage'), api, settings);
  const backupCard = buildBackup(panels.get('data'), api); // S3: back up and restore
  localAiCard?.buildReminder(panels.get('data')); // S8a: the backup reminder
  const trashCard = buildTrash(panels.get('data'), api); // S3: deleted chats, kept 30 days
  const recoveryCard = buildRecovery(panels.get('data'), api); // M3: Undo records, search vectors
  const chatData = buildChatData(panels.get('data'), api);
  const dataHealth = buildDataHealth(panels.get('data'), api); // S1a: damaged files

  /** Loads what the visible tab needs. */
  function refreshTab() {
    if (tab === 'usage') usageTab.refresh();
    else if (tab === 'general') {
      quickAskCard.refresh();
      trayCard.refresh();
    }
    else if (tab === 'data') {
      backupCard.refresh();
      trashCard.refresh();
      recoveryCard.refresh();
      dataHealth.refresh();
    } else if (tab === 'generation') {
      syncGeneration({ fetch: true });
      readVram();
    } else if (tab === 'developer') {
      const name = current()?.model;
      if (name && !details.has(name) && models.reachable) loadDetails(name).then(devTab.sync, () => {});
      devTab.sync();
    }
  }

  // ---- settings changes (from here or from the Chat page) ---------------------------------
  function syncAll(s) {
    const nextCatalogKey = modelCatalogKey(s);
    const changedCatalog = nextCatalogKey !== catalogKey;
    if (changedCatalog) {
      catalogKey = nextCatalogKey;
      invalidateModels();
      models = emptyCatalog;
      modelsLoading = false;
      details.clear();
      syncGenPicker();
    }
    setHidden(problem, Boolean(s) || !settings.error);
    setText(problemText, settings.error ? `Couldn't read your settings: ${settings.error}` : '');
    if (s) {
      if (promptEl.value === savedPrompt && document.activeElement !== promptEl) promptEl.value = s.systemPrompt ?? '';
      savedPrompt = s.systemPrompt ?? '';
    }
    promptEl.disabled = !s;
    syncPrompt();
    uiTab.sync();
    syncEnergyRate(s);
    syncRemote(s);
    generalSwitches.forEach((sync) => sync(s));
    appearanceTab?.sync();
    profilesTab.sync();
    localAiCard?.sync();
    updatesCard?.sync();
    askCard.sync();
    editCard.sync();
    rulesCard.sync();
    syncModelPanel();
    syncGeneration();
    devTab.sync();
    if (changedCatalog && active) refreshModels();
  }
  settings.onChange(syncAll);

  showTab(tab);
  syncAll(current());
  page.dataset.ready = 'true';

  // S5: "Increase context" on the Chat page (a refused chat, the context banner) opens the
  // context window of the chat's model here, where its memory fit check is shown.
  window.addEventListener('observatory:open-setting', (e) => {
    const { key, model } = e.detail ?? {};
    const entry = fieldRows.get(key);
    if (!entry) return;
    if (key === 'num_ctx' && isServerId(model)) {
      // Not a setting of the model: the server's own, or the length set for that server.
      navigate('settings', () => {
        showTab('model');
        serverCard.focusContext();
      });
      return;
    }
    navigate('settings', () => {
      showTab('generation');
      if (model && genSelect.value !== model && [...genSelect.options].some((o) => o.value === model)) {
        genSelect.value = model;
        genSelect.dispatchEvent(new Event('change'));
      }
      entry.row.scrollIntoView({ block: 'center' });
      entry.input.focus();
    });
  });

  const go = (id, then) => () => {
    showTab(id);
    then?.();
  };
  const setTheme = (value) => () => settings.save({ theme: value })
    .then(() => toast(`Theme: ${THEMES.find(([v]) => v === value)[1]}.`))
    .catch((err) => toast(errorText(err), { kind: 'error' }));

  return {
    openGeneration(model) {
      requestedModel = model;
      if (!modelsLoading) syncGenPicker();
      showTab('generation');
      genSelect.focus();
    },
    setActive(on) {
      if (on === active) return;
      active = on;
      if (on) {
        details.clear();
        if (!current()) settings.load();
        refreshModels();
        revealTab();
        if (tab === 'general') refreshTab();
      }
    },
    actions: [
      { id: 'help:about', label: 'About Observatory', route: 'settings', run: go('general', () => aboutTitle.focus()) },
      { id: 'settings:search', label: 'Settings: search', hint: 'Find any setting by its name or description',
        route: 'settings', run: () => search.focus() },
      { id: 'settings:instructions', label: 'Settings: custom instructions', hint: 'The system prompt sent at the start of every chat',
        route: 'settings', run: go('general', () => promptEl.focus()) },
      { id: 'settings:model', label: 'Settings: default model', hint: 'The model new chats use',
        route: 'settings', run: go('model', () => modelSelect.focus()) },
      { id: 'settings:generation', label: 'Settings: thinking and generation', hint: 'Thinking, temperature, context window and more, per model',
        route: 'settings', run: go('generation', () => genSelect.focus()) },
      { id: 'settings:developer', label: 'Settings: Developer mode', hint: 'Chat or Developer mode, and how many lookups a reply may make',
        route: 'settings', run: go('developer', () => devTab.focusMode()) },
      { id: 'settings:folders', label: 'Settings: folders the model can read', hint: 'Add or remove the folders Developer mode may read',
        route: 'settings', run: go('developer', () => devTab.focusFolders()) },
      { id: 'settings:usage', label: 'Settings: usage', hint: 'Disk space, and tokens and time per model',
        route: 'settings', run: go('usage') },
      { id: 'app:log-folder', label: 'Open log folder', hint: 'Show Observatory’s log files in Explorer',
        icon: ['M3 6.5A1.5 1.5 0 0 1 4.5 5h4l2 2h9A1.5 1.5 0 0 1 21 8.5v9a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 17.5Z'],
        run: () => openFolder(api, logDir) },
      { id: 'theme:system', label: 'Theme: follow Windows', hint: 'Light or dark, as Windows is set', run: setTheme('system') },
      { id: 'theme:dark', label: 'Theme: dark', hint: 'Use the dark theme', run: setTheme('dark') },
      { id: 'theme:light', label: 'Theme: light', hint: 'Use the light theme', run: setTheme('light') },
      // S12b: the presets
      { id: 'theme:midnight', label: 'Theme: midnight', hint: 'A deep blue dark theme', run: setTheme('midnight') },
      { id: 'theme:high-contrast', label: 'Theme: high contrast', hint: 'Black, white and yellow', run: setTheme('high-contrast') },
      { id: 'theme:warm', label: 'Theme: warm', hint: 'A light, paper-coloured theme', run: setTheme('warm') },
      ...uiTab.actions,
      ...(appearanceTab?.actions ?? []),
      ...profilesTab.actions,
      ...(localAiCard?.rows ?? []).map((r) => ({
        id: `settings:${r.id}`, label: `Settings: ${r.label.charAt(0).toLowerCase()}${r.label.slice(1)}`, hint: r.hint,
        route: 'settings', run: go(r.id === 'backup-reminder' ? 'data' : 'general', r.focus),
      })),
      ...[...(updatesCard?.rows ?? []), ...quickAskCard.rows, ...trayCard.rows].map((r) => ({
        id: `settings:${r.id}`, label: `Settings: ${r.label.charAt(0).toLowerCase()}${r.label.slice(1)}`, hint: r.hint,
        route: 'settings', run: go('general', r.focus),
      })),
      { id: 'setup:open', label: 'Run setup again', hint: 'Check this PC, switch on local AI, get a model',
        run: () => openSetup('welcome') },
      { id: 'setup:find-model', label: 'Find your own model', hint: 'canirun.ai, Hugging Face GGUF models and quantisation in plain words',
        run: () => openSetup('find') },
      ...FIELDS.map((f) => ({
        id: `settings:gen:${f.key}`, label: `Settings: ${f.label.charAt(0).toLowerCase()}${f.label.slice(1)}`,
        hint: 'Per model, in Settings › Generation', route: 'settings',
        run: go('generation', () => fieldRows.get(f.key)?.input.focus()),
      })),
      { id: 'settings:ask-lookups', label: 'Settings: ask before each lookup', hint: 'Allow or deny every lookup in Developer mode',
        route: 'settings', run: go('developer', () => askCard.focus()) },
      { id: 'settings:edit-approval', label: 'Settings: edit approval', hint: 'When the model’s changes to files wait for you',
        route: 'settings', run: go('developer', () => editCard.focus()) },
      { id: 'settings:delete-all', label: 'Settings: delete all chats', hint: 'Remove every chat from this PC (asks you to type DELETE ALL)',
        route: 'settings', run: go('data', () => chatData.focus()) },
    ],
  };
}
