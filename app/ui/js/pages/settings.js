// Settings page: LOCAL's Settings window (public/js/settings/{general,model,generation,ui}.js)
// as an Observatory page with four tabs: General (custom instructions, about), Model
// (default model, what it is, what is loaded, unload), Generation (thinking and sampling per
// model), Interface (settings/uitab.js), Skills and Developer (settings/skillstab.js, devtab.js), Usage
// (disk space and totals) and Data (import from LOCAL).
//
// Live-view rule: every tab is built once; loading a model's details or a new settings object
// only rewrites the text, values and states that changed.

import { toast, confirmDialog } from '../chat/dialog.js';
import { chatIcon } from '../chat/view.js';
import { svgIcon } from '../icons.js';
import { startUsageTab } from '../settings/usage.js';
import { startDataTab } from '../settings/data.js';
import { errorText, modelLabel } from '../chat/chatfmt.js';
import {
  THEMES, MAX_PROMPT, FIELDS, thinkFor, optionsFor, recommended, recLine, formatOption,
  inputBounds, cleanOptionInput, sameAsRecommended, contextNote, loadedText, aboutRows, thinkingHelp,
} from '../settings/prefs.js';
import { button, card, row, toggle, note, showNote, resetButton } from '../settings/ui.js';
import { $, el, setText, setHidden } from '../dom.js';
import { pathButtons, openFolder } from '../settings/paths.js';
import { buildSkillsTab } from '../settings/skillstab.js';
import { buildDevTab } from '../settings/devtab.js';
import { buildUiTab } from '../settings/uitab.js';
import { buildAppearanceTab } from '../settings/appearancetab.js';
import { buildProfilesTab } from '../settings/profilestab.js';
import { buildAskCard } from '../settings/askcard.js';
import { buildEditCard } from '../settings/editcard.js';
import { buildPermRulesCard } from '../settings/permrules.js';
import { buildChatData } from '../settings/chatdata.js';
import { buildDataHealth } from '../settings/datahealth.js';
import { buildBackup } from '../settings/backup.js';
import { buildTrash } from '../settings/trash.js';
import { navigate } from '../shell.js';
import { buildSettingsSearch } from '../settings/search.js';
import { buildLocalAiCard } from '../settings/localaicard.js';
import { buildUpdatesCard } from '../settings/updatescard.js';
import { buildGenFacts } from '../settings/genfacts.js';
import { buildEffortCard } from '../settings/effortcard.js';
import { buildToolProfileCard } from '../settings/toolprofile.js';
import { fitEstimate, noEstimateReason, contextFitNote } from '../settings/genfactsfmt.js';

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
  { id: 'skills', label: 'Skills', icon: ['M4 5.5A2.5 2.5 0 0 1 6.5 3H20v15H6.5A2.5 2.5 0 0 0 4 20.5Z', 'M4 20.5A2.5 2.5 0 0 1 6.5 18H20v3H6.5A2.5 2.5 0 0 1 4 20.5Z'] },
  { id: 'developer', label: 'Developer', icon: ['M8 8l-4 4 4 4', 'M16 8l4 4-4 4', 'M13.5 5l-3 14'] },
  // 2d-5 (settings/usage.js, settings/data.js)
  { id: 'usage', label: 'Usage', icon: ['M4 20V10', 'M10 20V4', 'M16 20v-7', 'M22 20H2'] },
  { id: 'data', label: 'Data', icon: ['M4 6c0-1.7 3.6-3 8-3s8 1.3 8 3-3.6 3-8 3-8-1.3-8-3Z', 'M4 6v12c0 1.7 3.6 3 8 3s8-1.3 8-3V6', 'M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3'] },
];
const DEFAULT_TAB = 'general';
const UNLOAD_MESSAGE = 'This frees its memory now. Ollama is shared, so if T3, OpenCode or another app is using this same '
  + 'model, it will have to load it again (a few seconds). Ollama itself keeps running, and other models are not touched.';

function savedTab() {
  try {
    const t = localStorage.getItem(TAB_KEY);
    return TABS.some((x) => x.id === t) ? t : null;
  } catch { return null; }
}

/** Rebuilds a select's options only when the list of names changed. */
function fillSelect(select, names, { label = (n) => n, missing = null, empty = 'No models installed' } = {}) {
  const want = [...(missing && !names.includes(missing) ? [missing] : []), ...names];
  const key = want.join('\n') + (missing ?? '');
  if (select.dataset.key !== key) {
    select.dataset.key = key;
    const options = want.map((n) => new Option(n === missing && !names.includes(n) ? `${n} (not found in Ollama)` : label(n), n));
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
  let models = { reachable: null, models: [], error: null };
  let modelsLoading = false;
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
  const skillsTab = buildSkillsTab(panels.get('skills'), settings);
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
  promptBar.append(promptCount, promptSaved, promptRevert, promptSave);
  ci.append(promptEl, promptBar);
  let savedPrompt = '';
  let promptSaving = false;

  function syncPrompt() {
    const n = promptEl.value.length;
    setText(promptCount, `${n.toLocaleString('en-GB')} / ${MAX_PROMPT.toLocaleString('en-GB')} characters`);
    const dirty = promptEl.value !== savedPrompt;
    promptSave.disabled = !dirty || promptSaving || !current();
    setText(promptSave, promptSaving ? 'Saving…' : 'Save');
    setHidden(promptSave, !dirty && !promptSaving);
    setHidden(promptSaved, dirty || promptSaving || !current());
    setHidden(promptRevert, !dirty || promptSaving);
  }

  async function savePrompt() {
    if (promptSave.disabled) return;
    promptSaving = true;
    syncPrompt();
    const value = promptEl.value;
    try {
      await settings.save({ systemPrompt: value });
      savedPrompt = value;
      toast('Custom instructions saved. They apply from your next message.');
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
    promptSaving = false;
    syncPrompt();
  }
  promptEl.addEventListener('input', syncPrompt);
  promptEl.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      savePrompt();
    }
  });
  promptSave.addEventListener('click', savePrompt);
  promptRevert.addEventListener('click', () => {
    promptEl.value = savedPrompt;
    syncPrompt();
    promptEl.focus();
  });

  // S8a: Local AI (On/Off and its two switches), Run setup again, Find your own model.
  const localAiCard = localAi ? buildLocalAiCard(general, settings, localAi, { openSetup }) : null;
  // S8b: updates (mode, what a check sends, Check for updates now, Restart and update).
  const updatesCard = updates ? buildUpdatesCard(general, settings, updates) : null;

  // About: where the log lives, with Open folder (Explorer, through the core's folder check)
  // and Copy path.
  const aboutApp = card(general, 'About Observatory');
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
    'Only models already on this PC are listed. Cloud models are never shown. Your choice applies from the next message.');
  const pickRow = row(pick, 'Model for new messages', 'New chats start with it. A chat you open keeps the model it last used.');
  pickRow.row.classList.add('set-row-wide');
  const modelSelect = el('select', 'set-select');
  modelSelect.setAttribute('aria-label', 'Model for new messages');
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
      toast(`New chats will use ${name}.`);
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
    modelSelect.disabled = !models.models.length;
    syncModelPanel();
  });

  const about = card(modelPanel, 'About this model');
  const aboutNote = note(about);
  const aboutStatus = note(about);
  const kv = el('dl', 'kv');
  const kvTerms = [];
  const kvRows = aboutRows('', null, null, null).map(([k]) => {
    const dt = el('dt', '', k);
    const dd = el('dd');
    kv.append(dt, dd);
    kvTerms.push(dt);
    return dd;
  });
  kvRows[kvRows.length - 1].classList.add('mono');
  // The hash row shows only for models with a published hash on record.
  setHidden(kvTerms[kvTerms.length - 1], true);
  setHidden(kvRows[kvRows.length - 1], true);
  about.append(kv);
  let aboutFor = null;

  const live = card(modelPanel, 'Loaded right now',
    'Models Ollama is holding in memory now. Unloading frees that memory; a model loads again by itself when it is next used.');
  const loadedList = el('div', 'loaded-list');
  const loadedNote = note(live);
  const loadedBar = el('div', 'set-bar');
  const loadedChecked = el('span', 'set-help');
  const loadedRefresh = button('');
  loadedRefresh.append(chatIcon('refresh'), document.createTextNode('Refresh'));
  loadedRefresh.addEventListener('click', () => refreshLoaded());
  // The Monitor keeps the same list up to date every 5 s (pages/loadedcard.js).
  const loadedMonitor = button('Watch on Monitor', 'btn-link');
  loadedMonitor.addEventListener('click', () => navigate('monitor', () => document.querySelector('#loaded-models')?.scrollIntoView({ block: 'nearest' })));
  loadedBar.append(loadedChecked, loadedMonitor, loadedRefresh);
  live.append(loadedList, loadedBar);
  const loadedRows = new Map(); // name → { row, text, unload }
  let loaded = [];
  let loadedSeq = 0;

  function loadedRow(name) {
    const r = el('div', 'loaded-row');
    const dot = el('span', 'dot dot-on');
    dot.setAttribute('aria-hidden', 'true');
    const body = el('div', 'loaded-body');
    const title = el('div', 'loaded-name', name);
    const text = el('div', 'set-help');
    body.append(title, text);
    const unload = button('Unload');
    unload.addEventListener('click', () => unloadModel(name, unload));
    r.append(dot, body, unload);
    return { row: r, text, unload, title };
  }

  function renderLoaded() {
    const names = loaded.map((m) => m.name);
    for (const [name, r] of loadedRows) {
      if (!names.includes(name)) {
        r.row.remove();
        loadedRows.delete(name);
      }
    }
    loaded.forEach((m, i) => {
      let r = loadedRows.get(m.name);
      if (!r) {
        r = loadedRow(m.name);
        loadedRows.set(m.name, r);
      }
      if (loadedList.children[i] !== r.row) loadedList.insertBefore(r.row, loadedList.children[i] ?? null);
      setText(r.text, loadedText(m));
      r.row.classList.toggle('is-default', m.name === current()?.model);
    });
  }

  async function refreshLoaded() {
    const seq = ++loadedSeq;
    loadedRefresh.disabled = true;
    try {
      const list = await api.loaded();
      if (seq !== loadedSeq) return;
      loaded = Array.isArray(list) ? list : [];
      renderLoaded();
      showNote(loadedNote, loaded.length ? null : 'Nothing is loaded. A model loads when you send it a message.');
      setText(loadedChecked, `Checked at ${new Date().toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit' })}`);
    } catch (err) {
      if (seq !== loadedSeq) return;
      loaded = [];
      renderLoaded();
      showNote(loadedNote, `Couldn't ask Ollama what is loaded: ${errorText(err)}`, 'error');
      setText(loadedChecked, '');
    }
    loadedRefresh.disabled = false;
  }

  async function unloadModel(name, btn) {
    const ok = await confirmDialog({ title: `Unload ${name}?`, message: UNLOAD_MESSAGE, confirmLabel: 'Unload' });
    if (!ok) return;
    btn.disabled = true;
    setText(btn, 'Unloading…');
    try {
      await api.unload(name);
      toast(`${name} unloaded.`);
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
    btn.disabled = false;
    setText(btn, 'Unload');
    refreshLoaded();
  }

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
    const entry = { row: r.row, rec, input, reset, warn: null, last: null };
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
  // there is no NVIDIA reading; the warning then says it falls back to LOCAL's 8 GB plan).
  // S10: the whole reading and what Ollama has loaded, for the fit estimate (chat/fit.js).
  let vramTotal = null;
  let gpuNow = null; // the telemetry sample's gpu, or null before the first read
  let loadedNow = []; // models_loaded, for the memory a model already holds
  async function readVram() {
    try {
      const sample = await api.telemetry();
      gpuNow = sample?.gpu ?? null;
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
      gpu: gpuNow,
      holding: loadedNow.find((l) => l.name === genModel)?.sizeVram ?? 0,
      maxContext: d?.maxContext ?? null,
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
    else if (!d && detailErrors.has(name)) status = `Couldn't read details for ${name}. ${detailErrors.get(name)}`;
    else if (!d) status = 'Reading model details…';
    if (status) {
      genFacts.sync({ status, name });
      return;
    }
    const inputs = fitInputs();
    const est = fitEstimate(inputs);
    genFacts.sync({ name, details: d, size: inputs.size, est, estReason: est ? null : noEstimateReason(inputs) });
  }

  function syncContextNote(value) {
    const d = genDetails();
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
    const { rec } = recommended(d);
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
      message: `All generation settings for ${name} go back to the recommended values. The thinking switch is kept.`,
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
    setText(thinkRow.help, thinkingHelp(name, d));
    thinkRow.row.classList.toggle('is-off', Boolean(d && !d.thinking));
    effortCard.sync();
    toolCard.sync();
    // Sampling
    const rec = d ? recommended(d) : null;
    const opts = name ? optionsFor(s, name) : {};
    for (const f of FIELDS) {
      const entry = fieldRows.get(f.key);
      entry.input.disabled = !ready;
      if (!rec) {
        setText(entry.rec, 'Recommended: …');
        if (document.activeElement !== entry.input) entry.input.value = '';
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
      entry.reset.show(changed && ready, `Back to ${formatOption(rec.rec[f.key])}, the recommended value`);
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

  const modelNames = () => models.models.map((m) => m.name);

  function ollamaProblem() {
    if (models.reachable === false) return `Couldn't reach Ollama${models.error ? `: ${models.error}` : ''}. Start Ollama, then try again.`;
    if (models.reachable && !models.models.length) return 'No local models are installed. Run setup again (General tab) to pick one that fits this PC, then try again.';
    return null;
  }

  function syncModelPanel() {
    const s = current();
    const names = modelNames();
    const def = s?.model ?? null;
    fillSelect(modelSelect, names, { missing: models.reachable ? def : null, label: (n) => modelLabel(models.models.find((m) => m.name === n) ?? { name: n }) });
    if (def && [...modelSelect.options].some((o) => o.value === def)) modelSelect.value = def;
    modelSelect.disabled = !names.length || !s;
    const issue = ollamaProblem();
    showNote(pickNote, issue ?? (models.reachable === null ? 'Asking Ollama for your models…' : null), issue ? 'error' : 'info');
    setHidden(pickRetryBar, !issue);
    pickRetry.disabled = modelsLoading;
    setText(pickRetry, modelsLoading ? 'Checking…' : 'Try again');
    renderLoaded();
  }

  async function syncAbout() {
    const name = current()?.model;
    if (!name || !models.reachable) {
      kvRows.forEach((dd) => setText(dd, '—'));
      showNote(aboutNote, null);
      showNote(aboutStatus, models.reachable === false ? 'Details appear when Ollama is running.' : null);
      return;
    }
    let d = details.get(name);
    if (!d) {
      if (aboutFor !== name) showNote(aboutStatus, 'Reading model details…');
      try {
        d = await loadDetails(name);
      } catch (err) {
        if (current()?.model !== name) return;
        showNote(aboutStatus, `Couldn't read details for ${name}: ${errorText(err)}`, 'error');
        kvRows.forEach((dd) => setText(dd, '—'));
        return;
      }
      if (current()?.model !== name) return;
    }
    aboutFor = name;
    showNote(aboutStatus, null);
    showNote(aboutNote, d.note ?? null);
    const size = models.models.find((m) => m.name === name)?.size_bytes;
    aboutRows(name, d, size, current()?.model).forEach(([, text, muted, hidden], i) => {
      setText(kvRows[i], text);
      kvRows[i].classList.toggle('muted', Boolean(muted));
      setHidden(kvTerms[i], Boolean(hidden));
      setHidden(kvRows[i], Boolean(hidden));
    });
  }

  function syncGenPicker() {
    const names = modelNames();
    if (!genModel || !names.includes(genModel)) {
      const def = current()?.model;
      genModel = names.includes(def) ? def : names[0] ?? null;
    }
    fillSelect(genSelect, names, { label: (n) => modelLabel(models.models.find((m) => m.name === n) ?? { name: n }) });
    if (genModel) genSelect.value = genModel;
    showNote(genNote, ollamaProblem(), 'error');
  }

  async function refreshModels() {
    if (modelsLoading) return;
    modelsLoading = true;
    syncModelPanel();
    try {
      const r = await api.models();
      models = {
        reachable: Boolean(r?.reachable),
        models: Array.isArray(r?.models) ? r.models : [],
        error: r?.error ?? null,
      };
    } catch (err) {
      models = { reachable: false, models: [], error: errorText(err) };
    }
    modelsLoading = false;
    syncModelPanel();
    syncGenPicker();
    refreshTab();
  }

  // ---- Usage and Data (2d-5): built by their own modules ------------------------------------
  const usageTab = startUsageTab(panels.get('usage'), api, settings);
  const dataTab = startDataTab(panels.get('data'), api, {
    settings,
    onImported: () => {
      settings.load();
      window.dispatchEvent(new Event('observatory:chats-changed'));
    },
  });
  const backupCard = buildBackup(panels.get('data'), api); // S3: back up and restore
  localAiCard?.buildReminder(panels.get('data')); // S8a: the backup reminder
  const trashCard = buildTrash(panels.get('data'), api); // S3: deleted chats, kept 30 days
  const chatData = buildChatData(panels.get('data'), api);
  const dataHealth = buildDataHealth(panels.get('data'), api); // S1a: damaged files

  /** Loads what the visible tab needs. */
  function refreshTab() {
    if (tab === 'usage') usageTab.refresh();
    else if (tab === 'data') {
      dataTab.refresh();
      backupCard.refresh();
      trashCard.refresh();
      dataHealth.refresh();
    }
    else if (tab === 'model') {
      syncAbout();
      if (models.reachable) refreshLoaded();
    } else if (tab === 'generation') {
      syncGeneration({ fetch: true });
      readVram();
    } else if (tab === 'skills') {
      skillsTab.refresh();
    } else if (tab === 'developer') {
      const name = current()?.model;
      if (name && !details.has(name) && models.reachable) loadDetails(name).then(devTab.sync, () => {});
      devTab.sync();
    }
  }

  // ---- settings changes (from here or from the Chat page) ---------------------------------
  function syncAll(s) {
    setHidden(problem, Boolean(s) || !settings.error);
    setText(problemText, settings.error ? `Couldn't read your settings: ${settings.error}` : '');
    if (s) {
      if (promptEl.value === savedPrompt && document.activeElement !== promptEl) promptEl.value = s.systemPrompt ?? '';
      savedPrompt = s.systemPrompt ?? '';
    }
    promptEl.disabled = !s;
    syncPrompt();
    uiTab.sync();
    appearanceTab?.sync();
    profilesTab.sync();
    localAiCard?.sync();
    updatesCard?.sync();
    askCard.sync();
    editCard.sync();
    rulesCard.sync();
    syncModelPanel();
    if (active && tab === 'model' && aboutFor !== s?.model) syncAbout();
    syncGeneration();
    skillsTab.sync();
    devTab.sync();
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
    setActive(on) {
      if (on === active) return;
      active = on;
      if (on) {
        details.clear();
        aboutFor = null;
        if (!current()) settings.load();
        refreshModels();
        revealTab();
      }
    },
    actions: [
      { id: 'settings:search', label: 'Settings: search', hint: 'Find any setting by its name or description',
        route: 'settings', run: () => search.focus() },
      { id: 'settings:instructions', label: 'Settings: custom instructions', hint: 'The system prompt sent at the start of every chat',
        route: 'settings', run: go('general', () => promptEl.focus()) },
      { id: 'settings:model', label: 'Settings: default model', hint: 'The model new chats use, what it is and what is loaded',
        route: 'settings', run: go('model', () => modelSelect.focus()) },
      { id: 'settings:unload', label: 'Settings: unload a model', hint: 'Free the memory of a model Ollama has loaded',
        route: 'settings', run: go('model', () => live.scrollIntoView({ block: 'nearest' })) },
      { id: 'settings:generation', label: 'Settings: thinking and generation', hint: 'Thinking, temperature, context window and more, per model',
        route: 'settings', run: go('generation', () => genSelect.focus()) },
      { id: 'settings:skills', label: 'Settings: skills', hint: 'Switch skills on or off, edit CORE.md and your skills',
        route: 'settings', run: go('skills', () => skillsTab.focusSwitch()) },
      { id: 'settings:skill-add', label: 'Settings: add a skill', hint: 'Write a new skill the model can load',
        route: 'settings', run: go('skills', () => skillsTab.addSkill()) },
      { id: 'settings:developer', label: 'Settings: Developer mode', hint: 'Chat or Developer mode, and how many lookups a reply may make',
        route: 'settings', run: go('developer', () => devTab.focusMode()) },
      { id: 'settings:folders', label: 'Settings: folders the model can read', hint: 'Add or remove the folders Developer mode may read',
        route: 'settings', run: go('developer', () => devTab.focusFolders()) },
      { id: 'settings:usage', label: 'Settings: usage', hint: 'Disk space, and tokens and time per model',
        route: 'settings', run: go('usage') },
      { id: 'settings:import', label: 'Settings: import from LOCAL', hint: 'Copy chats, attached files and settings from LOCAL',
        route: 'settings', run: go('data') },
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
      ...(updatesCard?.rows ?? []).map((r) => ({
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
