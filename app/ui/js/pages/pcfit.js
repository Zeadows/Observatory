import { el } from '../dom.js';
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
  if (!fit) return { reason: 'Estimated: the model and a 512-token cache exceed the graphics and system memory budgets with headroom.' };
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

const SERVER = [
  ['Flash Attention on', 'Can reduce memory use for long contexts on supported models and devices.', 'OLLAMA_FLASH_ATTENTION=1'],
  ['8-bit context cache', 'Usually uses about half the memory of the default f16 cache when Flash Attention works. It can reduce precision.', 'OLLAMA_KV_CACHE_TYPE=q8_0'],
  ['One loaded model', 'Leaves graphics memory for the active model. Switching models can require a reload.', 'OLLAMA_MAX_LOADED_MODELS=1'],
  ['Keep loaded for two minutes', 'Allows quick follow-ups and frees memory sooner when the model is idle.', 'OLLAMA_KEEP_ALIVE=2m'],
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

export function buildPcFit({ save, recheck, runTest, cancelTest }) {
  const node = el('details', 'models-card models-pc-fit');
  const body = el('div', 'models-fit-body');
  const status = el('p', 'models-status');
  status.setAttribute('role', 'status');
  node.append(el('summary', '', 'Fit to this PC'), status, body);
  let state = { cards: [] };
  let busy = false;

  function button(label, id, action, disabled = false) {
    const btn = el('button', 'btn btn-small', label);
    btn.type = 'button';
    btn.dataset.fitAction = id;
    btn.disabled = disabled;
    btn.addEventListener('click', action);
    return btn;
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

  function render() {
    const { snapshot, cards, reading, blocked, test } = state;
    const focused = body.contains(document.activeElement) ? document.activeElement.dataset.fitAction : null;
    const view = panelState(state);
    const actions = el('div', 'models-actions');
    const fingerprint = snapshot?.fingerprint;
    const disabled = busy || reading || blocked;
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
      const readings = el('ul', 'models-fit-settings');
      readings.append(...measuredRows(snapshot).map((text) => el('li', '', text)));
      body.append(readings);
      if (snapshot.changed || snapshot.changedAtStartup) {
        body.append(el('p', 'models-status', 'The hardware, the Ollama version, the local model list or the cache preset changed since a fit was accepted. Review the updated estimates.'));
      }
      renderServer(snapshot, fingerprint, disabled);
    }
    body.append(el('h3', '', 'Per-model context'));
    if (!snapshot.remoteOnly) {
      body.append(el('p', 'models-muted', 'Context estimates budget one request on the first GPU reported by Monitor. Ollama can use other GPUs or allocate additional space for parallel requests.'));
    }
    // "No models" is only said once a finished reading of local Ollama found none.
    if (!cards.length && !reading && (snapshot.inventory || snapshot.remoteOnly)) {
      body.append(el('p', 'models-muted', snapshot.remoteOnly ? 'The other computer listed no models.' : 'No models installed.'));
    }
    for (const card of cards) body.append(modelRow(card, snapshot, { disabled, test }));
    if (focused) [...body.querySelectorAll('button')].find((btn) => btn.dataset.fitAction === focused && !btn.disabled)?.focus();
  }

  function renderServer(snapshot, fingerprint, disabled) {
    body.append(el('h3', '', 'Ollama server settings'));
    const server = el('ul', 'models-fit-settings');
    for (const [title, rationale, env] of SERVER) {
      const item = el('li', '', `Estimated · ${title}: suggested. ${rationale} `);
      item.append(el('code', '', env));
      server.append(item);
    }
    body.append(server);
    if (snapshot.serverUnapproved) {
      body.append(el('p', 'models-status', 'The saved settings mention a server fit that was not applied on this PC, for example after restoring a backup. It stays off until you choose Apply here.'));
    }
    body.append(
      el('p', 'models-muted', 'Apply saves this preset for the next Ollama start by Observatory. For Ollama started separately, set the four variables in its launch environment and restart it yourself.'),
      el('p', 'models-caps', snapshot.serverRunning ? 'The running Observatory-managed server started with this preset.'
        : snapshot.owner === 'outside' ? 'The running server was started outside Observatory.' : 'The preset is inactive on the current server.'),
      button(snapshot.serverChanged ? 'Apply updated server fit' : 'Apply server fit', 'apply-server',
        () => change({ action: 'applyServer', fingerprint }, 'Server fit saved for the next Observatory-managed start.'),
        disabled || !fingerprint || (snapshot.serverApplied && !snapshot.serverChanged)),
    );
  }

  function modelRow({ model, detail, saved }, snapshot, { disabled, test }) {
    const fingerprint = snapshot.fingerprint;
    const fit = suggestFit(model, detail, snapshot);
    const accepted = Object.hasOwn(snapshot.rows ?? {}, model.name) ? snapshot.rows[model.name] : null;
    const row = el('article', 'models-fit-row');
    row.append(el('h4', '', model.displayName ?? model.name));
    if (fit.reason) row.append(el('p', 'models-muted', `Estimated · No size. ${fit.reason.replace(/^Estimated: /, '')}`));
    const rowActions = el('div', 'models-actions');
    if (fit.context) {
      row.append(el('p', '', `Estimated · ${fitLine(fit, fit)} Assumes the f16 context cache, Ollama’s default.`));
      if (fit.q8) {
        const asked = snapshot.serverRunning ? ' The running server asked for it, but Ollama does not report whether this model uses it.' : '';
        row.append(el('p', 'models-muted', `Estimated, conditional · Only if the Q8_0 context cache is in effect (server fit running, Flash Attention, and a model and backend that support it): ${fitLine(fit, fit.q8)}${asked} Apply uses the f16 size above.`));
      }
      row.append(el('p', 'models-muted', effortNote(detail, fit.context)));
      if (fit.gaming) row.append(el('p', 'models-muted', `Estimated while gaming · ${fitLine(fit, fit.gaming)} Game mode normally holds replies until the game closes, and they then use the regular context. This smaller size applies only to a request sent while a game is detected.`));
      else if (snapshot.gameEnabled) row.append(el('p', 'models-muted', 'Estimated while gaming · No size, because a smaller window does not fit with half the GPU memory reserved.'));
      row.append(el('p', 'models-test-result', fitMeasurement(model.test, fit, snapshot)));
      const current = accepted?.active && !accepted.changed && accepted.context === fit.context && (accepted.gaming ?? null) === (fit.gaming?.context ?? null);
      rowActions.append(
        button(current ? 'Context applied' : 'Apply context', `apply-${model.name}`, () => change({
          action: 'applyModel', name: model.name, context: fit.context, gaming: fit.gaming?.context ?? null, fingerprint,
        }, `Context saved for ${model.displayName ?? model.name}.`), disabled || current || !fingerprint),
        test?.name === model.name
          ? button(test.cancelPending ? 'Cancelling test…' : 'Cancel test', `test-${model.name}`, cancelTest, !test.started || test.cancelPending)
          : button('Test suggested context', `test-${model.name}`, () => runTest(model.name, fit.context), disabled || !fingerprint),
      );
    }
    if (whole(saved) && !accepted?.active) row.append(el('p', 'models-muted', `Your saved context · ${tokens(saved)}. Apply replaces it and Reset restores it.`));
    if (accepted) {
      if (accepted.active) row.append(el('p', 'models-muted', `Applied · ${tokens(accepted.context)}${accepted.gaming ? ` · ${tokens(accepted.gaming)} while gaming` : ''}. Reset restores the previous context.`));
      rowActions.append(button('Reset context', `reset-${model.name}`, () => change({ action: 'resetModel', name: model.name }, 'Previous context restored.'), disabled));
    }
    row.append(rowActions);
    return row;
  }

  render();
  return { node, update(next) { state = next; render(); } };
}
