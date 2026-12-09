// The Chat page's model picker (pages/chat.js is the coordinator): the installed models with
// their fit labels, the "can't reach Ollama" / "no models" banner, the model's details and its
// thinking switch. The model picked here is also the default for new chats, as in LOCAL.

import { modelLabel, modelTitle, chooseModel, errorText, ollamaStatus } from './chatfmt.js';
import { thinkFor } from '../settings/prefs.js';
import { chatIcon } from './view.js';
import { toast } from './dialog.js';
import { setStatus } from '../shell.js';
import { setHidden } from '../dom.js';

export function startModelPicker(ctx) {
  const { modelEl, bannerEl, thinkEl, thinkText } = ctx.dom;
  const { api, state, settings, details, tray, devBar, fit } = ctx;

  let modelsLoading = false;
  let modelsCheckedAt = null;
  let compact = false; // the conversation is narrow: names only in the picker

  function renderModels() {
    ctx.side?.sync();
    const list = state.models.models ?? [];
    const options = [];
    if (modelsLoading && state.models.reachable === null) {
      options.push(new Option('Loading models…', ''));
    } else if (!state.models.reachable) {
      options.push(new Option('Ollama is not running', ''));
    } else if (!list.length) {
      options.push(new Option('No models installed', ''));
    } else {
      fit.refresh(list);
      for (const m of list) {
        // Will it fit on the graphics card? An estimate, with the sums in the tooltip.
        const f = fit.fitFor(m, settings.current);
        const o = new Option(f ? `${modelLabel(m, { compact })}  ·  ${f.label}` : modelLabel(m, { compact }), m.name);
        o.title = f ? `${modelTitle(m)}\n\n${f.tooltip}` : modelTitle(m);
        if (f) o.dataset.fit = f.level;
        options.push(o);
      }
    }
    const key = options.map((o) => `${o.value}\t${o.textContent}\t${o.title}`).join('\n');
    if (modelEl.dataset.key !== key) {
      modelEl.dataset.key = key;
      modelEl.replaceChildren(...options);
    }
    modelEl.disabled = !list.length || !state.models.reachable;
    // A status line instead of models ("No models installed") is short and must be read in full,
    // so the width caps meant for long model names do not apply to it (tools.css).
    modelEl.classList.toggle('is-status', !options.some((o) => o.value));
    // The open chat's model, else the default model from Settings, else the first installed.
    state.selectedModel = chooseModel(list, { chatModel: state.current?.model ?? state.current?.chat.model, saved: settings.current?.model });
    if (state.selectedModel) modelEl.value = state.selectedModel;
    const info = list.find((m) => m.name === state.selectedModel);
    const infoFit = info ? fit.fitFor(info, settings.current) : null;
    modelEl.title = info ? (infoFit ? `${modelTitle(info)}\n\n${infoFit.tooltip}` : modelTitle(info)) : 'Model for the next reply';
    setStatus('chat', ollamaStatus(state.models, { checkedAt: modelsCheckedAt }));
    renderBanner();
    ctx.syncEmpty();
    ctx.renderComposer();
    loadDetails(state.selectedModel);
    renderThink();
    ctx.renderMeter();
    tray.refresh();
  }

  // ---- the model's details and its thinking switch ------------------------------------

  async function loadDetails(name) {
    if (!name || details.has(name) || !state.models.reachable) return;
    details.set(name, null); // asked; null until known
    try {
      details.set(name, await settings.api.details(name));
    } catch {
      details.delete(name); // ask again next time
      return;
    }
    if (name === state.selectedModel) {
      renderThink();
      ctx.renderMeter();
      tray.refresh();
      devBar.render();
      ctx.syncEmpty(); // the empty screen follows the model's tool support too
    }
  }

  let thinkSaving = false;
  /** LOCAL's "thinking on/off" chip, shown for models that can think; a click switches it. */
  function renderThink() {
    const d = state.selectedModel ? details.get(state.selectedModel) : null;
    const show = Boolean(d?.thinking && settings.current);
    setHidden(thinkEl, !show);
    if (!show) return;
    const on = thinkFor(settings.current, state.selectedModel);
    thinkEl.setAttribute('aria-pressed', String(on));
    const text = on ? 'Thinking on' : 'Thinking off';
    if (thinkText.textContent !== text) thinkText.textContent = text;
    thinkEl.title = on
      ? `${state.selectedModel} thinks before answering (slower). Click to switch it off from the next message.`
      : `${state.selectedModel} answers straight away. Click to let it think first, from the next message.`;
    thinkEl.disabled = thinkSaving;
  }

  thinkEl.addEventListener('click', async () => {
    const name = state.selectedModel;
    if (!name || thinkSaving) return;
    thinkSaving = true;
    renderThink();
    try {
      await settings.saveModel({ model: name, think: !thinkFor(settings.current, name) });
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
    thinkSaving = false;
    renderThink();
  });

  // ---- "can't reach Ollama" and "no models" ------------------------------------------

  const PULL_COMMAND = 'ollama pull llama3.2';
  function renderBanner() {
    let text = null;
    const noModels = Boolean(state.models.reachable && !state.models.models?.length);
    if (state.models.reachable === false) {
      text = "Can't reach Ollama. Start Ollama, then try again.";
      if (state.models.error) text += ` (${state.models.error})`;
    } else if (noModels) {
      text = 'No local models are installed. Install one in a terminal, then try again:';
    }
    bannerEl.hidden = !text;
    if (!text) {
      bannerEl.replaceChildren();
      return;
    }
    const span = document.createElement('span');
    span.textContent = text;
    if (noModels) {
      // The command on its own, with a Copy button, so it can go straight into a terminal.
      const code = document.createElement('code');
      code.className = 'banner-command';
      code.textContent = PULL_COMMAND;
      const copy = document.createElement('button');
      copy.type = 'button';
      copy.className = 'btn btn-small';
      copy.textContent = 'Copy';
      copy.title = `Copy "${PULL_COMMAND}"`;
      copy.addEventListener('click', () => {
        navigator.clipboard.writeText(PULL_COMMAND).then(
          () => toast('Command copied. Paste it into a terminal.'),
          () => toast('Could not copy. Select the command and press Ctrl+C instead.', { kind: 'error' }),
        );
      });
      span.append(' ', code, ' ', copy);
    }
    const retry = document.createElement('button');
    retry.type = 'button';
    retry.className = 'btn btn-small';
    retry.textContent = modelsLoading ? 'Checking…' : 'Try again';
    retry.disabled = modelsLoading;
    retry.addEventListener('click', loadModels);
    bannerEl.replaceChildren(chatIcon('alert', 'md'), span, retry);
  }

  async function loadModels() {
    if (modelsLoading) return;
    modelsLoading = true;
    renderBanner();
    try {
      const result = await api.models();
      state.models = {
        reachable: Boolean(result?.reachable),
        version: result?.version ?? null,
        models: Array.isArray(result?.models) ? result.models : [],
        error: result?.error ?? null,
      };
    } catch (err) {
      state.models = { reachable: false, version: null, models: [], error: errorText(err) };
    }
    modelsCheckedAt = Date.now();
    modelsLoading = false;
    renderModels();
  }

  modelEl.addEventListener('change', () => {
    state.selectedModel = modelEl.value || null;
    if (!state.selectedModel) return;
    if (state.current) state.current.model = state.selectedModel;
    const info = state.models.models.find((m) => m.name === state.selectedModel);
    modelEl.title = info ? modelTitle(info) : '';
    loadDetails(state.selectedModel);
    renderThink();
    ctx.renderMeter();
    tray.refresh();
    devBar.render();
    // As in LOCAL, the model picked here is the default for new chats too.
    if (settings.current && settings.current.model !== state.selectedModel) {
      settings.save({ model: state.selectedModel }).catch((err) => toast(errorText(err), { kind: 'error' }));
    }
  });

  return {
    renderModels, loadModels,
    /** Names only in the picker when the conversation is narrow. */
    setCompact(on) {
      if (on === compact) return;
      compact = on;
      renderModels();
    },
  };
}
