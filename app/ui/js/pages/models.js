import { el, setText, setHidden } from '../dom.js';
import { bytesText } from '../format.js';
import { confirmDialog, toast } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';
import { effectiveProfile, lookupLimit, toolOverrides } from '../settings/toolprofilefmt.js';
import { generationSpeed } from '../genspeed.js';
import { buildDiscover } from './modelsdiscover.js';
import { buildPcFit } from './pcfit.js';
import { deleteMessage, measuredPlacement, memoryText, testDoneText, testedText, toolTestLabel } from './modelslibraryfmt.js';
import { embeddingOnly, sourceName } from '../chat/modelpick.js';

const UNLOAD_MESSAGE = 'This frees the model’s memory. Ollama loads it again the next time an app uses it.';

const pageButton = (label, cls = 'btn') => {
  const node = el('button', cls, label);
  node.type = 'button';
  return node;
};

export function startModels(settings, { localAi, pulls, loadedSource, openGeneration, openSetup }) {
  const api = settings.api;
  const root = document.querySelector('#models-library');
  const nav = el('div', 'models-nav');
  nav.setAttribute('role', 'group');
  nav.setAttribute('aria-label', 'Models views');
  const back = pageButton('Back to setup', 'btn btn-link');
  back.hidden = true;
  back.addEventListener('click', () => {
    back.hidden = true;
    openSetup('model');
  });
  root.append(nav, back);
  const tabs = new Map();
  for (const [id, title] of [['installed', 'Installed'], ['discover', 'Discover'], ['downloads', 'Downloads']]) {
    const tab = pageButton(title);
    const body = el('section', 'models-panel');
    body.id = `model-library-${id}`;
    const heading = el('h2', '', title);
    heading.id = `${body.id}-heading`;
    body.append(heading);
    body.setAttribute('aria-labelledby', heading.id);
    tab.setAttribute('aria-controls', body.id);
    tab.addEventListener('click', () => show(id));
    nav.append(tab);
    root.append(body);
    tabs.set(id, { tab, body });
  }
  const installed = tabs.get('installed').body;
  const list = el('div', 'models-grid');
  const inventoryStatus = el('p', 'models-status');
  inventoryStatus.setAttribute('role', 'status');
  const testStatus = el('p', 'models-status');
  testStatus.setAttribute('role', 'status');
  const refresh = pageButton('Refresh', 'btn btn-small');
  const start = pageButton('Turn on Local AI', 'btn btn-primary');
  const find = pageButton('Find a model', 'btn btn-primary');
  const actions = el('div', 'models-actions');
  const fitPanel = buildPcFit({
    async save(change) {
      const result = await api.saveFit(change);
      await settings.load();
      return result;
    },
    recheck: refreshInstalled,
    runTest: (name, context) => runTest(cards.get(name), context),
    cancelTest,
  });
  actions.append(refresh, start, find);
  installed.append(
    actions, inventoryStatus, testStatus, fitPanel.node,
    el('p', 'models-muted', 'The local test uses a fixed prompt and a synthetic tool call. It checks speed and GPU placement in about a minute, at the context saved for that model (else the model’s own). It won’t start while a chat reply is being written, or while the model is loaded at another context size, and unloads the model again if the test loaded it.'),
    list,
  );
  start.addEventListener('click', async () => {
    start.disabled = true;
    await localAi.act();
    start.disabled = false;
    if (localAi.status?.state === 'on') refreshInstalled();
  });
  find.addEventListener('click', () => {
    show('discover');
    discover.focus();
  });
  refresh.addEventListener('click', () => {
    refreshInstalled();
    if (reachable) loadedSource.refresh();
  });

  const downloads = tabs.get('downloads').body;
  const disk = el('p', 'models-muted');
  const progressText = el('p', 'models-status');
  progressText.setAttribute('role', 'status');
  const bar = el('progress', 'models-progress');
  bar.max = 100;
  bar.setAttribute('aria-label', 'Model download progress');
  const cancel = pageButton('Cancel download');
  const retry = pageButton('Try download again');
  downloads.append(
    disk,
    el('p', 'models-muted', 'Ollama downloads from the selected source. Cancel stops the download. Starting the same download again may reuse data Ollama already saved.'),
    progressText,
    bar,
    cancel,
    retry,
  );
  cancel.addEventListener('click', async () => {
    cancel.disabled = true;
    if (!await pulls.cancel()) cancel.disabled = false;
  });
  retry.addEventListener('click', () => {
    if (lastDownload?.sizeBytes) launchDownload(lastDownload, false);
  });

  let active = false;
  let tab = 'installed';
  let reachable = null;
  let reading = false;
  let refreshAgain = false;
  let diskSeq = 0;
  let test = null;
  let operation = null;
  let lastDownload = null;
  let requestedDownload = null;
  let fitSnapshot; // undefined until the first reading has answered
  let inventoryError = null;
  const cards = new Map();
  let installedOrder = []; // Ollama's order, which the chat picker's fallback follows
  const discover = buildDiscover(tabs.get('discover').body, {
    api,
    downloadBlock: () => reachable !== true ? 'Turn on Local AI from Installed to download a model.'
      : pulls.current ? 'A download is already running. Open Downloads to see its progress.' : '',
    testedRate: (name) => cards.get(name)?.model.test?.tokensPerSecond,
    download(choice, source) {
      launchDownload({ name: choice.pullName, sizeBytes: choice.sizeBytes, source });
    },
  });

  function show(id) {
    tab = id;
    for (const [key, { tab: button, body }] of tabs) {
      setHidden(body, id !== key);
      button.setAttribute('aria-pressed', String(id === key));
    }
    syncLoadedSource();
    if (active && id === 'downloads') readDisk();
    if (id === 'discover') discover.render();
  }

  function syncLoadedSource() {
    loadedSource.want('models-library', active && tab === 'installed' && reachable === true);
  }

  async function readDisk() {
    const seq = ++diskSeq;
    setText(disk, 'Checking free space on the Ollama models drive…');
    const info = await api.setupCheck().catch(() => null);
    if (seq !== diskSeq) return;
    const size = bytesText(info?.models?.freeBytes, null);
    setText(disk, size ? `${size} free on the Ollama models drive.` : 'Free space on the Ollama models drive is unavailable.');
  }

  function renderDownload(current) {
    discover.sync();
    cancel.disabled = !current;
    setHidden(cancel, !current);
    setHidden(bar, !current);
    setHidden(retry, Boolean(current) || !lastDownload?.sizeBytes || lastDownload.outcome === 'completed');
    retry.disabled = reachable !== true;
    if (current) {
      const pct = current.view.pct;
      setText(progressText, `${current.name} · ${current.view.text}`);
      if (pct == null) bar.removeAttribute('value');
      else bar.value = pct;
    } else setText(progressText, lastDownload?.text ?? 'No current download. Choose a model in Discover or setup.');
  }

  async function launchDownload(item, confirm = true) {
    if (pulls.current || reachable !== true || !item.sizeBytes) return;
    if (confirm && !await confirmDialog({
      title: 'Download this model?',
      message: `Ollama will contact ${item.source} and its download servers to fetch ${item.name} (about ${bytesText(item.sizeBytes)}). Observatory checks disk space first.`,
      confirmLabel: 'Download',
    })) return;
    if (pulls.current || reachable !== true) return;
    requestedDownload = item;
    lastDownload = null;
    show('downloads');
    tabs.get('downloads').tab.focus();
    await pulls.start(item.name, item.sizeBytes, { requireDiskCheck: true }).catch(() => null);
  }

  pulls.onChange(renderDownload);
  pulls.onEnd((result, error) => {
    const name = result?.name ?? requestedDownload?.name ?? 'The model';
    lastDownload = {
      ...requestedDownload,
      name,
      outcome: result?.outcome,
      text: error ? `Could not download ${name}. ${errorText(error)}`
        : result?.outcome === 'completed' ? `${name} is installed.` : `Download of ${name} cancelled.`,
    };
    requestedDownload = null;
    renderDownload(null);
    if (active && tab === 'downloads') readDisk();
  });

  function makeCard(model) {
    const node = el('article', 'models-card models-installed-card');
    const heading = el('h3', '', model.displayName ?? model.name);
    const defaultBadge = el('span', 'models-default', 'Default model');
    defaultBadge.title = 'New chats use this model (Settings › Model).';
    heading.append(defaultBadge);
    const facts = el('dl', 'models-facts');
    const fields = {};
    for (const [key, label] of [
      ['machine', 'Runs on'], ['disk', 'On disk'], ['context', 'Context'], ['quant', 'Quantisation'],
      ['loaded', 'Memory'], ['profile', 'Tool profile'], ['effort', 'Default effort'],
    ]) {
      const value = el('dd');
      fields[key] = value;
      const fact = el('div');
      fact.append(el('dt', '', label), value);
      facts.append(fact);
    }
    const caps = el('p', 'models-caps');
    const managed = el('p', 'models-muted', 'Your own server runs this model. Download, load, unload, test and delete it there, not here.');
    const detailNote = el('p', 'models-muted');
    const result = el('p', 'models-test-result');
    const row = el('div', 'models-actions');
    const testButton = pageButton('Test on this PC', 'btn btn-small');
    const unload = pageButton('Unload', 'btn btn-small');
    const prefs = pageButton('Model settings', 'btn btn-small');
    const del = pageButton('Delete', 'btn btn-small models-delete');
    const card = { model, node, fields, caps, managed, detailNote, result, testButton, unload, del, defaultBadge };
    for (const [control, verb] of [[unload, 'Unload'], [prefs, 'Open model settings for'], [del, 'Delete']]) {
      control.setAttribute('aria-label', `${verb} ${model.displayName ?? model.name}`);
    }
    testButton.addEventListener('click', () => {
      if (test?.name === model.name) cancelTest();
      else runTest(card);
    });
    unload.addEventListener('click', async () => {
      if (await confirmDialog({ title: `Unload ${model.name}?`, message: UNLOAD_MESSAGE, confirmLabel: 'Unload' })) {
        mutate(model.name, () => api.unload(model.name), false);
      }
    });
    del.addEventListener('click', async () => {
      // Ask Ollama first, so the dialog says truthfully whether the model is in memory.
      const state = await loadedSource.refresh();
      const loaded = Boolean(state?.models?.some((entry) => entry.name === model.name));
      const isDefault = settings.current?.model === model.name;
      const fallback = installedOrder.find((name) => name !== model.name && !embeddingOnly(cards.get(name)?.detail)) ?? null;
      if (await confirmDialog({
        title: `Delete ${model.name}?`,
        message: deleteMessage({ isDefault, loaded, fallback }),
        confirmLabel: 'Delete model',
        danger: true,
      })) {
        mutate(model.name, async () => {
          if (loaded) await api.unload(model.name);
          await api.deleteModel(model.name);
        }, true);
      }
    });
    prefs.addEventListener('click', () => openGeneration(model.name));
    row.append(testButton, prefs, unload, del);
    node.append(heading, caps, facts, managed, detailNote, result, row);
    return card;
  }

  function syncCards() {
    const state = loadedSource.state;
    for (const card of cards.values()) {
      const { model, detail, fields } = card;
      const current = state.models.find((entry) => entry.name === model.name);
      const prefs = settings.current;
      const profile = effectiveProfile(detail, toolOverrides(prefs, model.name), lookupLimit(prefs));
      const effort = prefs?.effort ?? 'medium';
      const overrides = Object.keys(prefs?.perModel?.[model.name]?.effort ?? {}).length;
      setText(fields.machine, model.server ? sourceName(model) : model.machine ?? 'This computer');
      setHidden(card.managed, !model.server);
      setText(fields.disk, bytesText(model.sizeBytes, 'Unknown'));
      const context = detail?.maxContext;
      const liveContext = current?.contextLength ?? detail?.configuredContext;
      const configured = liveContext ? `${liveContext.toLocaleString()} tokens configured` : '';
      const maximum = context ? `${context.toLocaleString()} tokens maximum` : '';
      setText(fields.context, [configured, maximum].filter(Boolean).join(' · ') || 'Unknown');
      setText(fields.quant, detail?.quantization ?? model.quantization ?? 'Unknown');
      setText(fields.loaded, model.server ? 'Not reported by your server' : model.remote ? 'Other computer' : memoryText(current, state));
      setHidden(card.defaultBadge, prefs?.model !== model.name);
      setText(fields.profile, profile ? `${profile.family.label}${profile.calling === 'off' ? ' · tools off' : ''}` : 'Unknown');
      setText(fields.effort, `${effort[0].toUpperCase()}${effort.slice(1)}${overrides ? ' · has model overrides' : ''}`);
      const capabilities = [['tools', 'Tools'], ['thinking', 'Thinking'], ['vision', 'Vision']]
        .filter(([key]) => detail?.[key] === true).map(([, label]) => label);
      setText(card.caps, capabilities.join(' · ') || (detail ? 'No tools, thinking or vision reported' : 'Capabilities unknown'));
      setText(card.detailNote, card.error ? `Could not read model details. ${card.error}` : detail ? '' : 'Reading model details…');
      setHidden(card.detailNote, Boolean(detail && !card.error));
      const last = generationSpeed.latestExact(model.name);
      const measurement = model.test;
      const measured = measurement?.tokensPerSecond
        ? `${measurement.tokensPerSecond.toFixed(1)} tokens/s in local test`
        : last ? `${last.tokensPerSec.toFixed(1)} tokens/s in your last reply`
          : measurement ? 'Generation speed unavailable' : 'Speed not measured';
      setText(card.result, measurement
        ? [measured, measuredPlacement(measurement), toolTestLabel(measurement.tool), testedText(measurement.testedAt)].filter(Boolean).join(' · ')
        : measured);
      const mine = test?.name === model.name;
      setText(card.testButton, mine ? 'Cancel test' : 'Test on this PC');
      card.testButton.setAttribute('aria-label', mine ? `Cancel test of ${model.name}` : `Test ${model.name} on this PC`);
      card.testButton.disabled = Boolean(operation || (test && (!mine || !test.started || test.cancelPending)));
      card.del.disabled = Boolean(operation || test);
      card.unload.disabled = Boolean(operation || test);
      const elsewhere = Boolean(model.remote || model.server);
      setHidden(card.unload, !current || elsewhere);
      setHidden(card.del, elsewhere);
      setHidden(card.testButton, elsewhere);
    }
  }

  function syncFit() {
    fitPanel.update({
      snapshot: fitSnapshot && { ...fitSnapshot, gameEnabled: settings.current?.gameMode ?? fitSnapshot.gameEnabled },
      cards: installedOrder.map((name) => {
        const { model, detail } = cards.get(name);
        return { model, detail, saved: settings.current?.perModel?.[name]?.options?.num_ctx };
      }),
      reading, error: inventoryError, blocked: Boolean(operation || test), test,
    });
  }

  async function cancelTest() {
    if (!test?.started || test.cancelPending) return;
    const current = test;
    current.cancelPending = true;
    syncCards();
    syncFit();
    try {
      if (!await api.cancelModelTest()) current.cancelPending = false;
    } catch (error) {
      current.cancelPending = false;
      setText(testStatus, errorText(error));
    } finally {
      syncCards();
      syncFit();
    }
  }

  async function runTest(card, context = null) {
    if (!card || test || operation) return;
    const { model } = card;
    test = { name: model.name, started: false, cancelPending: false };
    setText(testStatus, `Testing ${model.name} locally. This can take about a minute.`);
    syncCards();
    syncFit();
    try {
      const reply = await api.testModel(model.name, () => {
        if (test?.name === model.name) test.started = true;
        syncCards();
        syncFit();
      }, context);
      if (reply.outcome === 'completed') {
        const entry = cards.get(model.name);
        if (entry) entry.model.test = reply.result;
        setText(testStatus, testDoneText(reply));
      } else setText(testStatus, 'Local test cancelled.');
    } catch (error) {
      setText(testStatus, `The model test could not finish. ${errorText(error)}`);
    } finally {
      test = null;
      syncCards();
      syncFit();
      if (active) loadedSource.refresh();
    }
  }

  async function mutate(name, run, remove) {
    if (operation || test) return;
    operation = name;
    syncCards();
    syncFit();
    try {
      await run();
      toast(remove ? `${name} deleted.` : `${name} unloaded.`);
      if (remove) {
        if (active && tab === 'installed') refresh.focus();
        window.dispatchEvent(new CustomEvent('observatory:models-changed'));
      }
      if (active) loadedSource.refresh();
    } catch (error) {
      toast(errorText(error), { kind: 'error' });
    } finally {
      operation = null;
      syncCards();
      syncFit();
    }
  }

  async function refreshInstalled() {
    if (reading) {
      refreshAgain = true;
      return;
    }
    reading = true;
    syncFit();
    refresh.disabled = true;
    setText(inventoryStatus, 'Reading installed models…');
    try {
      const reply = await api.installedModels();
      fitSnapshot = reply.fit ?? null;
      inventoryError = reply.localError ?? null;
      // Another connection can answer while this PC's Ollama is off: Local AI can still be turned
      // on then, and there is nothing to download into or to ask what is loaded.
      reachable = reply.reachable && !reply.localError;
      installedOrder = reply.models.map((model) => model.name);
      const names = new Set(installedOrder);
      for (const [name, card] of cards) {
        if (names.has(name)) continue;
        card.node.remove();
        cards.delete(name);
      }
      const pending = [];
      reply.models.forEach((model, index) => {
        const card = cards.get(model.name) ?? makeCard(model);
        card.model = model;
        cards.set(model.name, card);
        if (list.children[index] !== card.node) list.insertBefore(card.node, list.children[index] ?? null);
        pending.push(card);
      });
      setText(inventoryStatus, ([reply.remoteError, reply.serverError, reply.localError].filter(Boolean).join(' ') || null) ?? (!reachable ? 'Ollama is off. Turn on Local AI to see your installed models.'
        : reply.testError ?? (names.size ? '' : 'No models installed. Find one in Discover or open setup for suggestions.')));
      // A few details at a time keeps a large model library from flooding Ollama.
      const readNext = async () => {
        for (let card = pending.shift(); card && active; card = pending.shift()) {
          try {
            card.detail = await api.details(card.model.name);
            card.error = null;
          } catch (error) {
            card.detail = null;
            card.error = errorText(error);
          }
          syncCards();
        }
      };
      syncLoadedSource();
      syncCards();
      setHidden(start, reachable || reachable === null || settings.current?.remoteOllama?.only === true);
      setHidden(find, Boolean(names.size));
      renderDownload(pulls.current);
      await Promise.all([readNext(), readNext(), readNext()]);
    } catch (error) {
      reachable = null;
      fitSnapshot = null;
      inventoryError = errorText(error);
      installedOrder = [];
      for (const card of cards.values()) card.node.remove();
      cards.clear();
      setText(inventoryStatus, `Could not read installed models. ${errorText(error)}`);
      syncLoadedSource();
      discover.sync();
    } finally {
      reading = false;
      syncFit();
      refresh.disabled = false;
      if (refreshAgain && active) {
        refreshAgain = false;
        refreshInstalled();
      }
    }
  }

  loadedSource.subscribe(() => { if (active && tab === 'installed') syncCards(); });
  settings.onChange(() => { if (active) { syncCards(); syncFit(); } });
  window.addEventListener('observatory:models-changed', () => { if (active) refreshInstalled(); });
  setHidden(start, true);
  show(tab);
  renderDownload(null);
  return {
    setActive(on) {
      active = on;
      show(tab);
      if (on) refreshInstalled();
      else refreshAgain = false;
    },
    openDiscover(fromSetup = false) {
      setHidden(back, !fromSetup);
      show('discover');
      discover.focus();
    },
    openInstalled() {
      show('installed');
      tabs.get('installed').tab.focus();
    },
  };
}
