import { el } from '../dom.js';
import { fitDot } from '../fitdot.js';
import { gib, headWidths, kvBytesPerToken, OLLAMA_CONTEXT, WORKING_ALLOWANCE } from '../chat/fit.js';
import { measuredPlacement, testedText } from './modelslibraryfmt.js';
import { errorText } from '../chat/chatfmt.js';

const GiB = 1024 ** 3;
const whole = (n) => Number.isSafeInteger(n) && n > 0;
const tokens = (n) => `${n.toLocaleString()} tokens`;

export function suggestFit(model, detail, snapshot) {
  if (model.remote) return { reason: 'This Ollama connection cannot measure the other computer’s graphics card or system memory.' };
  if (!detail) return { reason: 'Model metadata from Ollama is unavailable.' };
  if (detail.capabilities?.includes('embedding') && !detail.capabilities.includes('completion')) {
    return { reason: 'This is an embedding model. Chat context and effort do not apply.' };
  }
  const { gpu, ramBytes } = snapshot?.hardware ?? {};
  if (!whole(gpu?.bytes) || !whole(ramBytes)) return { reason: 'A current graphics-memory and system-memory reading is needed for a fit.' };
  const shape = detail.shape;
  if (!whole(model.sizeBytes) || !whole(detail.maxContext) || !whole(shape?.layers) || !whole(shape?.kvHeads)) {
    return { reason: 'Ollama did not report enough size, context or attention metadata for an estimate.' };
  }
  if (!headWidths(shape)) {
    return { reason: 'Ollama’s attention metadata lacks a key or value width, and it cannot be worked out from the embedding length and head count.' };
  }
  // f16 is what Ollama uses unless told otherwise, and nothing it reports says whether a
  // model and backend took Q8_0. The Q8_0 size is therefore only ever a conditional estimate.
  const rate = kvBytesPerToken(shape);
  if (!whole(rate)) return { reason: 'The reported attention dimensions are outside the supported range.' };
  const gpuBudget = Math.max(0, gpu.bytes - Math.max(WORKING_ALLOWANCE, gpu.bytes * 0.15));
  const ramBudget = Math.max(0, ramBytes - Math.max(2 * GiB, ramBytes * 0.25));
  const cap = Math.min(262_144, detail.maxContext);
  const size = model.sizeBytes;
  const room = (budget, limit, perToken) => {
    const fit = Math.min(limit, Math.floor((budget - size) / perToken));
    return fit === cap ? cap : 512 * Math.floor(fit / 512);
  };
  const choose = (budget, limit, spillLimit, perToken = rate) => {
    const full = room(budget, limit, perToken);
    if (full >= 512) return { context: full, placement: 'gpu', budget, rate: perToken };
    const split = room(budget + ramBudget, Math.min(limit, spillLimit), perToken);
    return split >= 512 ? { context: split, placement: 'ram', budget, rate: perToken } : null;
  };
  const fit = choose(gpuBudget, cap, OLLAMA_CONTEXT);
  if (!fit) return { reason: 'Estimated: the model and a 512-token cache exceed the graphics and system memory budgets with headroom.', level: 'no' };
  const gaming = snapshot.gameEnabled ? choose(Math.min(gpuBudget, gpu.bytes / 2), Math.floor(fit.context / 2), 2048) : null;
  const q8Rate = kvBytesPerToken(shape, 'q8_0');
  const q8 = whole(q8Rate) ? choose(gpuBudget, cap, OLLAMA_CONTEXT, q8Rate) : null;
  return { ...fit, gaming, q8: q8?.context > fit.context ? q8 : null, cache: 'f16', size, gpuCount: gpu.count };
}

function fitLine(fit, choice) {
  const placement = choice.placement === 'gpu' ? 'fits on the measured GPU'
    : 'may use system memory, which makes replies slower';
  return `${tokens(choice.context)} ${placement} with a ${gib(choice.budget)} GPU budget. The ${gib(fit.size)} model file and ${gib(choice.rate * choice.context)} context cache count toward that budget.`;
}

function effortNote(detail, context) {
  const size = /^([\d.]+)\s*([BM])$/i.exec(detail.parameterSize ?? '');
  const billions = size ? Number(size[1]) / (size[2].toUpperCase() === 'M' ? 1000 : 1) : null;
  if (context <= OLLAMA_CONTEXT || (billions !== null && billions <= 8)) {
    return 'Estimated · Sizing guidance: start with Low effort, because shorter prompts and fewer tool steps leave more of this model’s window for the reply.';
  }
  return 'Estimated · Sizing guidance: start with Medium effort, because High can spend more of the window on reasoning and tool steps.';
}

export function fitMeasurement(result, fit, snapshot) {
  if (!result) return 'Measured · Nothing yet, because this model has not been tested. Run the quick test to check speed and placement at the suggested context.';
  const provenance = result.fit;
  const current = snapshot.fingerprint && provenance?.fingerprint === snapshot.fingerprint
    && provenance?.serverRunning === snapshot.serverRunning;
  const reported = provenance?.reportedContext;
  const label = current && reported === fit.context ? 'Measured at this context by the quick test'
    : current && provenance?.requestedContext === fit.context && !reported ? 'Measured after requesting this context (Ollama did not report the loaded context)'
      : 'Measured · Earlier measurement (different or unverified context or setup)';
  const speed = result.tokensPerSecond > 0 ? `${result.tokensPerSecond.toFixed(1)} tokens/s` : 'Speed unavailable';
  return [label, speed, measuredPlacement({ ...result, contextTokens: reported }), testedText(result.testedAt)].filter(Boolean).join(' · ');
}

// [name, why in a few words, the longer explanation, the variable Ollama reads]
const SERVER = [
  ['Flash Attention on', 'Less memory for long contexts', 'Can reduce memory use for long contexts on supported models and devices.', 'OLLAMA_FLASH_ATTENTION=1'],
  ['8-bit context cache', 'About half the cache memory, a little less precise', 'Usually uses about half the memory of the default f16 cache when Flash Attention works. It can reduce precision.', 'OLLAMA_KV_CACHE_TYPE=q8_0'],
  ['One loaded model', 'Graphics memory goes to the model in use', 'Leaves graphics memory for the active model. Switching models can require a reload.', 'OLLAMA_MAX_LOADED_MODELS=1'],
  ['Keep loaded for two minutes', 'Quick follow-ups, then the memory is freed', 'Allows quick follow-ups and frees memory sooner when the model is idle.', 'OLLAMA_KEEP_ALIVE=2m'],
];

const REMOTE_ONLY = 'This setup uses only the other Ollama computer. Observatory cannot read that computer’s hardware, so it suggests no fit.';

/** What the panel has to say about its readings: one state at a time, never two at odds. */
export function panelState({ snapshot, reading, error }) {
  if (reading || (snapshot === undefined && !error)) {
    return { id: 'loading', text: snapshot ? 'Re-checking readings and installed models…' : 'Reading this PC and the installed models…' };
  }
  if (error) return { id: 'error', text: `Could not read installed models. ${errorText(error)}` };
  if (!snapshot) return { id: 'unavailable', text: 'Fit to this PC is unavailable because Observatory’s settings could not be read.' };
  if (snapshot.remoteOnly) return { id: 'remote-only', text: REMOTE_ONLY };
  if (!snapshot.inventory) {
    return { id: 'ollama-off', text: 'Local Ollama did not list its models, so no fit can be applied. Turn on Local AI, then Re-check.' };
  }
  const { gpu, ramBytes } = snapshot.hardware ?? {};
  if (gpu?.state === 'absent') {
    return { id: 'gpu-absent', text: 'No NVIDIA graphics card was found (nvidia-smi is not installed), so context sizes are not estimated.' };
  }
  if (!whole(gpu?.bytes)) {
    return { id: 'gpu-unavailable', text: 'The graphics-card reading is unavailable right now, so context sizes cannot be estimated. Re-check once Monitor shows the card.' };
  }
  if (!whole(ramBytes) || !snapshot.fingerprint) {
    return { id: 'incomplete', text: 'A system-memory or Ollama version reading is missing. Re-check in a moment.' };
  }
  return { id: 'ready', text: '' };
}

function measuredRows({ hardware, ramSource, version } = {}) {
  const { gpu, processor, ramBytes } = hardware ?? {};
  const row = (name, value, from, missing) => `Measured · ${name}: ${value ?? `— (${missing})`}. Read from ${from}.`;
  return [
    row('Graphics card', whole(gpu?.bytes) ? `${gpu.name ?? 'name not reported'}, ${gib(gpu.bytes)}` : null,
      gpu?.source ?? 'Monitor', gpu?.state === 'absent' ? 'none found' : 'no current reading'),
    row('System memory', whole(ramBytes) ? gib(ramBytes) : null, ramSource ?? 'Monitor', 'no current reading'),
    row('Processor', processor || null, 'the operating system (sysinfo)', 'not reported'),
    row('Ollama', version ?? null, '/api/version', 'not answering'),
  ];
}

/** The hardware summary: [label, value] for each chip; a dash where there is no reading. */
function summaryChips({ hardware, version } = {}) {
  const { gpu, processor, ramBytes } = hardware ?? {};
  return [
    ['GPU', whole(gpu?.bytes) ? [gpu.name, gib(gpu.bytes)].filter(Boolean).join(' · ') : null],
    ['RAM', whole(ramBytes) ? gib(ramBytes) : null],
    ['CPU', processor || null],
    ['Ollama', version ?? null],
  ];
}

/** Whether the accepted fit for this model is the one suggested now. */
function isCurrent(accepted, fit) {
  return Boolean(accepted?.active && !accepted.changed && accepted.context === fit.context
    && (accepted.gaming ?? null) === (fit.gaming?.context ?? null));
}

const acceptedFor = (snapshot, name) => (Object.hasOwn(snapshot.rows ?? {}, name) ? snapshot.rows[name] : null);
const counted = (n, one) => `${n} ${one}${n === 1 ? '' : 's'}`;

export function buildPcFit({ save, recheck, runTest, cancelTest }) {
  const node = el('details', 'models-card models-pc-fit');
  const body = el('div', 'models-fit-body');
  const status = el('p', 'models-status');
  status.setAttribute('role', 'status');
  node.append(el('summary', '', 'Fit to this PC'), status, body);
  let state = { cards: [] };
  let busy = false;
  const opened = new Set(); // the "Details" the owner has open, kept across redraws

  function button(label, id, action, disabled = false, className = 'btn btn-small') {
    const btn = el('button', className, label);
    btn.type = 'button';
    btn.dataset.fitAction = id;
    btn.disabled = disabled;
    btn.addEventListener('click', action);
    return btn;
  }

  function disclosure(label, id, ...content) {
    const details = el('details', 'fit-details');
    const summary = el('summary', '', label);
    summary.dataset.fitAction = `details-${id}`;
    details.append(summary, ...content);
    details.open = opened.has(id);
    details.addEventListener('toggle', () => (details.open ? opened.add(id) : opened.delete(id)));
    return details;
  }

  async function change(request, message) {
    busy = true;
    status.textContent = 'Saving…';
    render();
    try {
      await save(request);
      await recheck();
      status.textContent = message;
    } catch (error) {
      status.textContent = errorText(error);
    } finally {
      busy = false;
      render();
    }
  }

  /** What "Apply all suggestions" would save now. */
  function pendingNow() {
    const { snapshot, cards } = state;
    if (!snapshot?.fingerprint || snapshot.remoteOnly) return { server: false, models: [] };
    const models = [];
    for (const { model, detail } of cards) {
      const fit = suggestFit(model, detail, snapshot);
      if (fit.context && !isCurrent(acceptedFor(snapshot, model.name), fit)) models.push({ name: model.name, fit });
    }
    return { server: !snapshot.serverApplied || Boolean(snapshot.serverChanged), models };
  }

  async function applyAll() {
    const todo = pendingNow();
    busy = true;
    status.textContent = 'Saving…';
    render();
    let saved = 0;
    try {
      if (todo.server) {
        await save({ action: 'applyServer', fingerprint: state.snapshot.fingerprint });
        // The preset is part of the fingerprint, so the models take the re-read one.
        await recheck();
      }
      for (const { name, fit } of pendingNow().models) {
        await save({ action: 'applyModel', name, context: fit.context, gaming: fit.gaming?.context ?? null, fingerprint: state.snapshot.fingerprint });
        saved += 1;
      }
      await recheck();
      status.textContent = `Applied ${[todo.server ? 'the server preset (from the next Observatory-managed start)' : '', saved ? counted(saved, 'context size') : '']
        .filter(Boolean).join(' and ')}.`;
    } catch (error) {
      status.textContent = `${errorText(error)}${saved ? ` ${counted(saved, 'context size')} had already been saved.` : ''}`;
    } finally {
      busy = false;
      render();
    }
  }

  function render() {
    const { snapshot, cards, reading, blocked, test } = state;
    const focused = body.contains(document.activeElement) ? document.activeElement.dataset.fitAction : null;
    const view = panelState(state);
    const actions = el('div', 'models-actions');
    const disabled = busy || reading || blocked;
    const todo = pendingNow();
    const count = todo.models.length + (todo.server ? 1 : 0);
    if (snapshot && !snapshot.remoteOnly && view.id !== 'error') {
      const some = cards.some(({ model, detail }) => suggestFit(model, detail, snapshot).context);
      const all = button(count || !some ? 'Apply all suggestions' : 'All suggestions applied', 'apply-all', applyAll,
        disabled || !count, 'btn btn-small btn-primary');
      all.title = count
        ? `Saves ${[todo.server ? 'the server preset' : '', todo.models.length ? counted(todo.models.length, 'context size') : ''].filter(Boolean).join(' and ')}.`
        : 'Nothing is left to apply.';
      actions.append(all);
    }
    actions.append(
      button('Re-check', 'recheck', recheck, disabled),
      button('Reset panel', 'reset', () => change({ action: 'resetPanel' }, 'Fit settings reset. Server values clear on the next Observatory-managed start.'),
        disabled || !(snapshot?.serverApplied || snapshot?.serverUnapproved || Object.keys(snapshot?.rows ?? {}).length)),
    );
    body.replaceChildren(
      el('p', 'models-muted', 'Experimental · Suggestions are saved only when you choose Apply.'),
      actions,
    );
    if (view.text) body.append(el('p', 'models-status', view.text));
    // A first reading, or a failed one, has nothing else to show.
    if (!snapshot || view.id === 'error') return;
    if (!snapshot.remoteOnly) {
      renderHardware(snapshot);
      if (snapshot.changed || snapshot.changedAtStartup) {
        body.append(el('p', 'models-status fit-warn', 'The hardware, the Ollama version, the local model list or the cache preset changed since a fit was accepted. Review the updated estimates.'));
      }
      renderServer(snapshot, disabled);
    }
    body.append(el('h3', 'fit-heading', 'Per-model context'));
    // "No models" is only said once a finished reading of local Ollama found none.
    if (!cards.length && !reading && (snapshot.inventory || snapshot.remoteOnly)) {
      body.append(el('p', 'models-muted', snapshot.remoteOnly ? 'The other computer listed no models.' : 'No models installed.'));
    }
    if (cards.length) {
      const grid = el('div', 'fit-models');
      for (const card of cards) grid.append(modelRow(card, snapshot, { disabled, test }));
      body.append(grid);
    }
    if (!snapshot.remoteOnly) {
      body.append(disclosure('How these are estimated', 'method', el('p', 'models-muted', 'Context estimates budget one request on the first GPU reported by Monitor. Ollama can use other GPUs or allocate additional space for parallel requests.')));
    }
    if (focused) [...body.querySelectorAll('button, summary')].find((btn) => btn.dataset.fitAction === focused && !btn.disabled)?.focus();
  }

  function renderHardware(snapshot) {
    const chips = el('ul', 'fit-chips');
    chips.setAttribute('aria-label', 'This PC, measured');
    for (const [label, value] of summaryChips(snapshot)) {
      const chip = el('li', 'fit-chip');
      chip.append(el('span', 'fit-chip-label', label), el('span', value ? 'fit-chip-value' : 'fit-chip-value is-missing', value ?? '—'));
      chips.append(chip);
    }
    chips.append(el('li', 'fit-tag', 'Measured'));
    const readings = el('ul', 'models-fit-settings');
    readings.append(...measuredRows(snapshot).map((text) => el('li', '', text)));
    body.append(chips, disclosure('Where these readings come from', 'readings', readings));
  }

  function renderServer(snapshot, disabled) {
    const fingerprint = snapshot.fingerprint;
    const on = snapshot.serverRunning ? 'On' : snapshot.serverApplied ? 'Saved' : 'Suggested';
    body.append(el('h3', 'fit-heading', 'Ollama server settings'));
    const list = el('ul', 'fit-server');
    for (const [title, short] of SERVER) {
      const item = el('li');
      // Looks like a switch to show the state at a glance; the button below is what changes it.
      const toggle = el('span', 'fit-toggle');
      toggle.dataset.state = on.toLowerCase();
      toggle.setAttribute('aria-hidden', 'true');
      const text = el('span', 'fit-server-text');
      text.append(el('strong', null, title), el('span', 'models-muted', short));
      item.append(toggle, text, el('span', 'fit-tag', on === 'Suggested' ? 'Estimated · suggested' : on === 'On' ? 'On' : 'Saved · next start'));
      list.append(item);
    }
    body.append(list);
    if (snapshot.serverUnapproved) {
      body.append(el('p', 'models-status fit-warn', 'The saved settings mention a server fit that was not applied on this PC, for example after restoring a backup. It stays off until you choose Apply here.'));
    }
    const explain = el('ul', 'models-fit-settings');
    for (const [title, , rationale, env] of SERVER) {
      const item = el('li', '', `Estimated · ${title}: suggested. ${rationale} `);
      item.append(el('code', '', env));
      explain.append(item);
    }
    const actions = el('div', 'models-actions');
    actions.append(
      button(snapshot.serverChanged ? 'Apply updated server fit' : 'Apply server fit', 'apply-server',
        () => change({ action: 'applyServer', fingerprint }, 'Server fit saved for the next Observatory-managed start.'),
        disabled || !fingerprint || (snapshot.serverApplied && !snapshot.serverChanged)),
      el('span', 'models-caps', snapshot.serverRunning ? 'The running Observatory-managed server started with this preset.'
        : snapshot.owner === 'outside' ? 'The running server was started outside Observatory.' : 'The preset is inactive on the current server.'),
    );
    body.append(actions, disclosure('Details', 'server', explain,
      el('p', 'models-muted', 'Apply saves this preset for the next Ollama start by Observatory. For Ollama started separately, set the four variables in its launch environment and restart it yourself.')));
  }

  function modelRow({ model, detail, saved }, snapshot, { disabled, test }) {
    const fingerprint = snapshot.fingerprint;
    const fit = suggestFit(model, detail, snapshot);
    const accepted = acceptedFor(snapshot, model.name);
    const name = model.displayName ?? model.name;
    const current = Boolean(fit.context) && isCurrent(accepted, fit);
    const row = el('article', 'models-fit-row');
    const level = fit.context ? (fit.placement === 'gpu' ? 'fits' : 'spill') : fit.level ?? 'unknown';
    const placement = { fits: 'Fits on the graphics card', spill: 'Uses system memory, slower', no: 'Won’t fit', unknown: 'Not estimated' }[level];
    const head = el('div', 'fit-row-head');
    const applied = accepted?.active ? (current || !fit.context ? 'Applied' : 'Applied · new suggestion') : 'Not applied';
    const pill = el('span', 'fit-state', applied);
    pill.dataset.on = String(Boolean(accepted?.active));
    head.append(fitDot(level, placement), el('h4', '', name));
    // A model with nothing to apply gets no state: only its reason.
    if (fit.context || accepted) head.append(pill);
    row.append(head);
    const rowActions = el('div', 'models-actions');
    const more = [];
    if (fit.reason) {
      const why = fit.reason.replace(/^Estimated: /, '');
      row.append(el('p', 'models-muted', `Estimated · No size. ${why[0].toUpperCase()}${why.slice(1)}`));
    }
    if (fit.context) {
      const big = el('p', 'fit-big');
      big.append(el('span', 'fit-number num', fit.context.toLocaleString()), el('span', 'fit-unit', 'tokens of context'), el('span', 'fit-tag', 'Estimated'));
      row.append(big, el('p', 'fit-placement', placement));
      more.push(el('p', '', `Estimated · ${fitLine(fit, fit)} Assumes the f16 context cache, Ollama’s default.`));
      if (fit.q8) {
        const asked = snapshot.serverRunning ? ' The running server asked for it, but Ollama does not report whether this model uses it.' : '';
        more.push(el('p', 'models-muted', `Estimated, conditional · Only if the Q8_0 context cache is in effect (server fit running, Flash Attention, and a model and backend that support it): ${fitLine(fit, fit.q8)}${asked} Apply uses the f16 size above.`));
      }
      more.push(el('p', 'models-muted', effortNote(detail, fit.context)));
      if (fit.gaming) more.push(el('p', 'models-muted', `Estimated while gaming · ${fitLine(fit, fit.gaming)} Game mode normally holds replies until the game closes, and they then use the regular context. This smaller size applies only to a request sent while a game is detected.`));
      else if (snapshot.gameEnabled) more.push(el('p', 'models-muted', 'Estimated while gaming · No size, because a smaller window does not fit with half the GPU memory reserved.'));
      more.push(el('p', 'models-test-result', fitMeasurement(model.test, fit, snapshot)));
      rowActions.append(
        button(current ? 'Applied' : 'Apply', `apply-${model.name}`, () => change({
          action: 'applyModel', name: model.name, context: fit.context, gaming: fit.gaming?.context ?? null, fingerprint,
        }, `Context saved for ${name}.`), disabled || current || !fingerprint),
      );
    }
    if (fit.context || accepted) {
      rowActions.append(button('Reset', `reset-${model.name}`, () => change({ action: 'resetModel', name: model.name }, 'Previous context restored.'), disabled || !accepted));
    }
    if (fit.context) {
      rowActions.append(test?.name === model.name
        ? button(test.cancelPending ? 'Cancelling test…' : 'Cancel test', `test-${model.name}`, cancelTest, !test.started || test.cancelPending)
        : button('Test', `test-${model.name}`, () => runTest(model.name, fit.context), disabled || !fingerprint, 'btn btn-small btn-ghost'));
    }
    if (whole(saved) && !accepted?.active) more.push(el('p', 'models-muted', `Your saved context · ${tokens(saved)}. Apply replaces it and Reset restores it.`));
    if (accepted?.active) more.push(el('p', 'models-muted', `Applied · ${tokens(accepted.context)}${accepted.gaming ? ` · ${tokens(accepted.gaming)} while gaming` : ''}. Reset restores the previous context.`));
    row.append(rowActions);
    if (more.length) row.append(disclosure('Details', `model-${model.name}`, ...more));
    return row;
  }

  render();
  return { node, update(next) { state = next; render(); } };
}
