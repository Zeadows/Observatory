import { el } from '../dom.js';
import { gib, kvBytesPerToken, OLLAMA_CONTEXT, WORKING_ALLOWANCE } from '../chat/fit.js';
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
  const headSize = whole(shape?.embedding) && whole(shape?.heads) && whole(shape.embedding / shape.heads);
  if (!whole(model.sizeBytes) || !whole(detail.maxContext) || !whole(shape?.layers) || !whole(shape?.kvHeads)
    || (!(whole(shape.keyLength) && whole(shape.valueLength)) && !headSize)) {
    return { reason: 'Ollama did not report enough size, context or attention metadata for an estimate.' };
  }
  const cache = snapshot.serverRunning ? 'q8_0' : 'f16';
  const rate = kvBytesPerToken(shape, cache);
  if (!whole(rate)) return { reason: 'The reported attention dimensions are outside the supported range.' };
  const gpuBudget = Math.max(0, gpu.bytes - Math.max(WORKING_ALLOWANCE, gpu.bytes * 0.15));
  const ramBudget = Math.max(0, ramBytes - Math.max(2 * GiB, ramBytes * 0.25));
  const cap = Math.min(262_144, detail.maxContext);
  const size = model.sizeBytes;
  const room = (budget, limit) => {
    const fit = Math.min(limit, Math.floor((budget - size) / rate));
    return fit === cap ? cap : 512 * Math.floor(fit / 512);
  };
  const choose = (budget, limit, spillLimit) => {
    const full = room(budget, limit);
    if (full >= 512) return { context: full, placement: 'gpu', budget };
    const split = room(budget + ramBudget, Math.min(limit, spillLimit));
    return split >= 512 ? { context: split, placement: 'ram', budget } : null;
  };
  const fit = choose(gpuBudget, cap, OLLAMA_CONTEXT);
  if (!fit) return { reason: 'Estimated: the model and a 512-token cache exceed the graphics and system memory budgets with headroom.' };
  const gaming = snapshot.gameEnabled ? choose(Math.min(gpuBudget, gpu.bytes / 2), Math.floor(fit.context / 2), 2048) : null;
  return { ...fit, gaming, rate, cache, size, gpuCount: gpu.count };
}

function fitLine(fit, choice) {
  const placement = choice.placement === 'gpu' ? 'fits on the measured GPU'
    : 'may use system memory, which makes replies slower';
  return `${tokens(choice.context)} ${placement} with a ${gib(choice.budget)} GPU budget. The ${gib(fit.size)} model file and ${gib(fit.rate * choice.context)} context cache count toward that budget.`;
}

function effortNote(detail, context) {
  const size = /^([\d.]+)\s*([BM])$/i.exec(detail.parameterSize ?? '');
  const billions = size ? Number(size[1]) / (size[2].toUpperCase() === 'M' ? 1000 : 1) : null;
  if (context <= OLLAMA_CONTEXT || (billions !== null && billions <= 8)) {
    return 'Sizing guidance · Start with Low effort. Shorter prompts and fewer tool steps leave more of this model’s window for the reply.';
  }
  return 'Sizing guidance · Start with Medium effort. High can spend more of the window on reasoning and tool steps.';
}

export function fitMeasurement(result, fit, snapshot) {
  if (!result) return 'Measured · Run the quick test to check speed and placement at the suggested context.';
  const provenance = result.fit;
  const current = snapshot.fingerprint && provenance?.fingerprint === snapshot.fingerprint
    && provenance?.serverRunning === snapshot.serverRunning;
  const reported = provenance?.reportedContext;
  const label = current && reported === fit.context ? 'Measured at this context'
    : current && provenance?.requestedContext === fit.context && !reported ? 'Measured after requesting this context (Ollama did not report the loaded context)'
      : 'Earlier measurement (different or unverified context or setup)';
  const speed = result.tokensPerSecond > 0 ? `${result.tokensPerSecond.toFixed(1)} tokens/s` : 'Speed unavailable';
  return [label, speed, measuredPlacement({ ...result, contextTokens: reported }), testedText(result.testedAt)].filter(Boolean).join(' · ');
}

const SERVER = [
  ['Flash Attention on', 'Can reduce memory use for long contexts on supported models and devices.', 'OLLAMA_FLASH_ATTENTION=1'],
  ['8-bit context cache', 'Usually uses about half the memory of the default f16 cache when Flash Attention works. It can reduce precision.', 'OLLAMA_KV_CACHE_TYPE=q8_0'],
  ['One loaded model', 'Leaves graphics memory for the active model. Switching models can require a reload.', 'OLLAMA_MAX_LOADED_MODELS=1'],
  ['Keep loaded for two minutes', 'Allows quick follow-ups and frees memory sooner when the model is idle.', 'OLLAMA_KEEP_ALIVE=2m'],
];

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
    const { gpu, processor, ramBytes } = snapshot?.hardware ?? {};
    const actions = el('div', 'models-actions');
    const fingerprint = snapshot?.fingerprint;
    const disabled = busy || reading || blocked;
    actions.append(
      button('Re-check', 'recheck', recheck, disabled),
      button('Reset panel', 'reset', () => change({ action: 'resetPanel' }, 'Fit settings reset. Server values clear on the next Observatory-managed start.'),
        disabled || !(snapshot?.serverApplied || Object.keys(snapshot?.rows ?? {}).length)),
    );
    const memory = (n) => whole(n) ? gib(n) : '—';
    body.replaceChildren(
      el('p', 'models-muted', 'Experimental · Suggestions are saved only when you choose Apply.'),
      el('p', 'models-caps', `Measured · GPU ${gpu?.name ?? '—'} (${memory(gpu?.bytes)}, ${gpu?.source ?? 'Monitor'}) · RAM ${memory(ramBytes)} (${snapshot?.ramSource ?? 'Monitor'}) · CPU ${processor ?? '—'} (sysinfo) · Ollama ${snapshot?.version ?? '—'} (/api/version)`),
      actions,
    );
    if (reading) body.append(el('p', 'models-muted', 'Re-checking readings and installed models…'));
    else if (snapshot?.changed || snapshot?.changedAtStartup) body.append(el('p', 'models-status', 'Hardware, the Ollama version or the local model list changed. Review the updated estimates.'));
    else if (!fingerprint) body.append(el('p', 'models-muted', 'A complete local reading is unavailable. Re-check with local Ollama running.'));
    body.append(el('h3', '', 'Ollama server settings'));
    const server = el('ul', 'models-fit-settings');
    for (const [title, rationale, env] of SERVER) {
      const item = el('li', '', `${title} · Suggested. ${rationale} `);
      item.append(el('code', '', env));
      server.append(item);
    }
    body.append(server,
      el('p', 'models-muted', 'Apply saves this preset for the next Ollama start by Observatory. For Ollama started separately, set the four variables in its launch environment and restart it yourself.'),
      el('p', 'models-caps', snapshot?.serverRunning ? 'The running Observatory-managed server started with this preset.'
        : snapshot?.owner === 'outside' ? 'The running server was started outside Observatory.' : 'The preset is inactive on the current server.'),
      button(snapshot?.serverChanged ? 'Apply updated server fit' : 'Apply server fit', 'apply-server',
        () => change({ action: 'applyServer', fingerprint }, 'Server fit saved for the next Observatory-managed start.'),
        disabled || !fingerprint || (snapshot?.serverApplied && !snapshot.serverChanged)),
      el('h3', '', 'Per-model context'),
      el('p', 'models-muted', 'Context estimates budget one request on the first GPU reported by Monitor. Ollama can use other GPUs or allocate additional space for parallel requests.'),
    );
    if (!cards.length) body.append(el('p', 'models-muted', 'No installed models to fit.'));
    for (const { model, detail, saved } of cards) {
      const fit = suggestFit(model, detail, snapshot);
      const accepted = Object.hasOwn(snapshot?.rows ?? {}, model.name) ? snapshot.rows[model.name] : null;
      const row = el('article', 'models-fit-row');
      row.append(el('h4', '', model.displayName ?? model.name));
      if (fit.reason) row.append(el('p', 'models-muted', fit.reason));
      const rowActions = el('div', 'models-actions');
      if (fit.context) {
        const cache = snapshot.serverRunning ? 'q8_0 requested by Observatory (support depends on the model and backend)' : 'f16 assumed';
        row.append(el('p', '', `Estimated · ${fitLine(fit, fit)} Cache: ${cache}.`));
        row.append(el('p', 'models-muted', effortNote(detail, fit.context)));
        if (fit.gaming) row.append(el('p', 'models-muted', `Estimated while gaming · ${fitLine(fit, fit.gaming)} Local replies queued during Game mode use this smaller context when they resume.`));
        else if (snapshot.gameEnabled) row.append(el('p', 'models-muted', 'A smaller gaming window could not be fitted with half the GPU memory reserved.'));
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
      body.append(row);
    }
    if (focused) [...body.querySelectorAll('button')].find((btn) => btn.dataset.fitAction === focused && !btn.disabled)?.focus();
  }

  render();
  return { node, update(next) { state = next; render(); } };
}
