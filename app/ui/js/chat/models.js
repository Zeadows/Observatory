// The Chat page's model picker (pages/chat.js is the coordinator): the installed models with
// their fit labels, the "can't reach Ollama" / "no models" banner, the model's details and its
// thinking switch. The model picked here is also the default for new chats, as in LOCAL.

import { modelLabel, modelTitle, modelDisplayName, chooseModel, errorText, ollamaStatus, selectedModelBlocker, remoteCodingNotice } from './chatfmt.js';
import { previewShell } from './toolchips.js';
import { el, setText } from '../dom.js';
import { chatIcon } from './view.js';
import { toast } from './dialog.js';
import { setStatus } from '../shell.js';
import { setHidden } from '../dom.js';

export function startModelPicker(ctx) {
  const { modelEl, bannerEl, thinkEl, thinkText, destinationNoteEl } = ctx.dom;
  const { api, state, settings, details, tray, devBar, fit } = ctx;

  let modelsLoading = false;
  let reloadModels = false;
  let modelsCheckedAt = null;
  let compact = false; // the conversation is narrow: names only in the picker

  function renderModels() {
    ctx.side?.sync();
    const list = state.models.models ?? [];
    const options = [];
    const settingsReady = Boolean(settings.current || settings.error);
    const selected = chooseModel(settingsReady ? list : [], {
      chatModel: state.current?.model ?? state.current?.chat.model, saved: settings.current?.model,
    });
    if (selected && !list.some((model) => model.name === selected)) {
      const unavailable = new Option(modelDisplayName(selected) + ' · unavailable', selected);
      unavailable.disabled = true;
      options.push(unavailable);
    }
    if (modelsLoading && state.models.reachable === null) {
      options.push(new Option('Loading models…', ''));
    } else if (!state.models.reachable) {
      options.push(new Option('No model available', ''));
    } else if (!list.length) {
      options.push(new Option('No models installed', ''));
    } else {
      if (!selected) {
        const prompt = new Option(settingsReady ? 'Choose a model…' : 'Loading settings…', '');
        prompt.disabled = true;
        options.push(prompt);
      }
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
    modelEl.disabled = !settingsReady || !list.length || !state.models.reachable;
    // A status line instead of models ("No models installed") is short and must be read in full,
    // so the width caps meant for long model names do not apply to it (tools.css).
    modelEl.classList.toggle('is-status', !options.some((o) => o.value));
    // Once a draft has a choice, keep it even when one machine stops answering.
    state.selectedModel = selected;
    if (state.current && selected) state.current.model = selected;
    state.current?.refresh();
    modelEl.value = state.selectedModel ?? '';
    const info = list.find((m) => m.name === state.selectedModel);
    const infoFit = info ? fit.fitFor(info, settings.current) : null;
    const notice = remoteCodingNotice(selected);
    modelEl.title = [info ? modelTitle(info) : notice || 'Model for the next reply',
      infoFit?.tooltip].filter(Boolean).join('\n\n');
    setText(destinationNoteEl, notice);
    setHidden(destinationNoteEl, !notice);
    setStatus('chat', ollamaStatus(state.models, { checkedAt: modelsCheckedAt }));
    renderBanner();
    ctx.syncEmpty();
    ctx.renderComposer();
    if (info) loadDetails(state.selectedModel);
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

  let effortSaving = false;
  const levels = [
    ['low', 'Low', 'Fewer steps and quicker replies.'],
    ['medium', 'Medium', 'More steps with a test run after edits.'],
    ['high', 'High', 'The largest step budget, test reruns and a diff review.'],
  ];
  const currentEffort = () => settings.current?.chatEffort?.[state.current?.chat.id ?? 'next']
    ?? settings.current?.effort ?? 'medium';

  function renderThink() {
    setHidden(thinkEl, !state.selectedModel);
    const level = levels.find(([id]) => id === currentEffort()) ?? levels[1];
    thinkText.textContent = level[1];
    thinkEl.title = `Effort: ${level[1]}. ${level[2]}`;
    thinkEl.setAttribute('aria-label', thinkEl.title);
    thinkEl.disabled = effortSaving;
  }

  thinkEl.setAttribute('aria-haspopup', 'dialog');
  thinkEl.removeAttribute('aria-pressed');
  thinkEl.addEventListener('click', () => {
    if (effortSaving) return;
    const chatId = state.current?.chat.id ?? null;
    const { dlg, body, close } = previewShell('Effort', 'Applies to the next reply in this chat.');
    const own = settings.current?.chatEffort?.[chatId ?? 'next'];
    const choices = [...levels, ['default', 'Use default', 'Follow the default effort in Settings.']];
    const options = choices.map(([id, label, description]) => {
      const button = el('button', 'perm-option');
      button.type = 'button';
      button.setAttribute('aria-pressed', String(id === (own ?? 'default')));
      const text = el('span', 'perm-option-text');
      text.append(el('strong', null, label), el('span', 'perm-option-summary', description));
      button.append(text);
      button.addEventListener('click', async () => {
        if (effortSaving) return;
        effortSaving = true;
        options.forEach((option) => { option.disabled = true; });
        try {
          settings.adopt(await settings.api.setChatEffort(chatId, id));
          dlg.close();
        } catch (err) {
          toast(errorText(err), { kind: 'error' });
        } finally {
          effortSaving = false;
          options.forEach((option) => { option.disabled = false; });
          renderThink();
        }
      });
      return button;
    });
    const list = el('div', 'perm-options');
    list.append(...options);
    body.append(list);
    dlg.showModal();
    (options.find((o) => o.getAttribute('aria-pressed') === 'true') ?? close).focus();
  });

  // ---- "can't reach Ollama" and "no models" ------------------------------------------

  // S8a: both problems point at the fix in the app (the Local AI switch, the setup's model
  // step) instead of a terminal command.
  function bannerButton(label, onClick, primary = false) {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = primary ? 'btn btn-small btn-primary' : 'btn btn-small';
    b.textContent = label;
    b.addEventListener('click', onClick);
    return b;
  }
  function renderBanner() {
    let text = null;
    const noModels = Boolean(state.models.reachable && !state.models.models?.length);
    const remoteIssue = state.models.remoteError ?? (settings.current?.remoteOllama?.only && noModels
      ? 'No models are installed on the other Ollama machine.' : null);
    const selectedUnavailable = state.selectedModel && state.models.reachable !== null
      && selectedModelBlocker(state.models, state.selectedModel);
    const localIssue = settings.current?.remoteOllama?.only !== true
      && (state.models.error || (state.models.reachable === false && !remoteIssue))
      ? ["Can't reach local Ollama. Turn on local AI, then try again.", state.models.error].filter(Boolean).join(' ')
      : null;
    if (localIssue || remoteIssue || selectedUnavailable) {
      text = [localIssue, remoteIssue, selectedUnavailable].filter(Boolean).join(' ');
    } else if (noModels) {
      text = 'No local models are installed yet. The setup helps you pick one that fits this PC.';
    }
    bannerEl.hidden = !text;
    if (!text) {
      bannerEl.replaceChildren();
      return;
    }
    const span = document.createElement('span');
    span.textContent = text;
    const fix = !localIssue && (remoteIssue || selectedUnavailable) ? null : noModels && !localIssue
      ? bannerButton('Get a model…', () => window.dispatchEvent(new CustomEvent('observatory:open-setup', { detail: { step: 'model' } })), true)
      : bannerButton('Turn on local AI', () => window.dispatchEvent(new CustomEvent('observatory:local-ai-on')), true);
    const retry = document.createElement('button');
    retry.type = 'button';
    retry.className = 'btn btn-small';
    retry.textContent = modelsLoading ? 'Checking…' : 'Try again';
    retry.disabled = modelsLoading;
    retry.addEventListener('click', loadModels);
    bannerEl.replaceChildren(chatIcon('alert', 'md'), span, ...(fix ? [fix] : []), retry);
  }

  async function loadModels() {
    if (modelsLoading) { reloadModels = true; return; }
    modelsLoading = true;
    renderBanner();
    try {
      const result = await api.models();
      state.models = {
        reachable: Boolean(result?.reachable),
        version: result?.version ?? null,
        models: Array.isArray(result?.models) ? result.models : [],
        error: result?.error ?? null,
        remoteError: result?.remote_error ?? null,
      };
    } catch (err) {
      state.models = { reachable: false, version: null, models: [], error: errorText(err) };
    }
    modelsCheckedAt = Date.now();
    modelsLoading = false;
    renderModels();
    if (reloadModels) {
      reloadModels = false;
      loadModels();
    }
  }

  modelEl.addEventListener('change', () => {
    state.selectedModel = modelEl.value || null;
    if (!state.selectedModel) return;
    if (state.current) state.current.model = state.selectedModel;
    renderModels();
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
