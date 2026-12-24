// The Chat page's model picker (pages/chat.js is the coordinator): the installed models that can
// chat, grouped by computer with their fit dots, search and pins (chat/modelpick.js decides the
// names and order), the "can't reach Ollama" / "no models" banner, the model's details and the
// effort picker.

import { modelTitle, modelDisplayName, modelsFromReply, chooseModel, errorText, ollamaStatus, selectedModelBlocker, remoteCodingNotice, isServerId } from './chatfmt.js';
import { openPopover } from '../popover.js';
import { fitDot } from '../fitdot.js';
import { FIT_LABEL } from './fit.js';
import { shortName, embeddingOnly, isPinned, groupModels, sourceName, THIS_COMPUTER } from './modelpick.js';
import { el, setText } from '../dom.js';
import { chatIcon } from './view.js';
import { toast } from './dialog.js';
import { setStatus } from '../shell.js';
import { setHidden } from '../dom.js';

const FIT_UNKNOWN = 'Fit not checked';

export function startModelPicker(ctx) {
  const { modelEl, bannerEl, thinkEl, thinkText, destinationNoteEl } = ctx.dom;
  const { api, state, settings, details, tray, devBar, fit } = ctx;

  let modelsLoading = false;
  let reloadModels = false;
  let modelsCheckedAt = null;
  let compact = false; // the conversation is narrow: names only in the picker
  let picker = null; // the open model list
  let pinSaving = false;
  let defaultSaving = false;

  const isEmbedding = (name) => Boolean(name) && embeddingOnly(details.get(name));
  /** The installed models that can chat. Embedding-only models stay on the Models page. */
  const chatModels = () => (state.models.models ?? []).filter((m) => !isEmbedding(m.name));
  const fitOf = (info) => fit.fitFor(info, settings.current);
  const fitWords = (check) => (check ? FIT_LABEL[check.level] : FIT_UNKNOWN);
  const pinned = (name) => isPinned(settings.current, name);

  // ---- the closed picker -------------------------------------------------------------

  /** The chip: the fit dot, the model's short name and its tag. The full name is the value. */
  function drawChip({ status = null, selected = null, check = null, unavailable = false }) {
    const parts = [];
    const full = selected ? modelDisplayName(selected) : '';
    if (status) parts.push(el('span', 'model-chip-name', status));
    else {
      const { name, prefix, tag } = shortName(selected);
      if (check) parts.push(fitDot(check.level, fitWords(check)));
      parts.push(el('span', 'model-chip-name', name));
      const small = [tag, prefix, unavailable ? 'unavailable' : ''].filter(Boolean).join(' · ');
      if (small && !(compact && !unavailable)) parts.push(el('span', 'model-chip-sub', small));
    }
    const key = parts.map((n) => `${n.className}:${n.textContent}:${n.dataset?.fit ?? ''}`).join('|') + full;
    if (modelEl.dataset.key !== key) {
      modelEl.dataset.key = key;
      modelEl.replaceChildren(...parts, el('span', 'model-chip-caret'));
    }
    modelEl.dataset.value = selected ?? '';
    modelEl.classList.toggle('is-status', Boolean(status));
    modelEl.setAttribute('aria-label', status ?? `Model: ${full}${unavailable ? ', unavailable' : ''}${check ? `, ${fitWords(check)}` : ''}`);
  }

  // ---- the open list -----------------------------------------------------------------

  function pinButton(name) {
    return {
      label: `${pinned(name) ? 'Unpin' : 'Pin'} ${modelDisplayName(name)}`,
      node: chatIcon('pin'),
      on: pinned(name),
      run: () => setPinned([name], !pinned(name)),
    };
  }

  function optionFor({ model }, groupLabel) {
    const check = fitOf(model);
    const full = modelDisplayName(model.name);
    const { name, prefix, tag } = shortName(model.name);
    const main = el('span', 'model-option-name');
    main.append(el('span', null, name));
    if (tag) main.append(el('span', 'model-option-tag', tag));
    // A pinned model sits outside its computer's group, so it says which computer it is on.
    const machine = groupLabel === 'Pinned' && model.machine && model.machine !== THIS_COMPUTER ? sourceName(model) : '';
    const isDefault = model.name === settings.current?.model;
    const facts = [machine, prefix, model.parameter_size, model.quantization, isDefault ? 'Default' : ''].filter(Boolean);
    return {
      id: model.name,
      main,
      sub: facts.join(' · '),
      lead: fitDot(check?.level, fitWords(check)),
      tail: check ? fitWords(check) : '',
      selected: model.name === state.selectedModel,
      name: [full, model.server ? sourceName(model) : model.machine, model.parameter_size, model.quantization, fitWords(check), pinned(model.name) ? 'pinned' : '', isDefault ? 'default' : '']
        .filter(Boolean).join(', '),
      title: [full, modelTitle(model).split('\n').slice(1).join('\n'), check?.tooltip].filter(Boolean).join('\n\n'),
      search: [model.name, model.display_name, model.machine, model.family, model.parameter_size, model.quantization].filter(Boolean).join(' '),
      action: pinButton(model.name),
    };
  }

  const pickerGroups = () => groupModels(chatModels(), { levelOf: (m) => fitOf(m)?.level, pinned })
    .map((group) => ({
      label: group.label,
      options: group.entries.map((entry) => optionFor(entry, group.label)),
    }));

  /** Default and pin controls for the highlighted model. */
  function pickerFooter(option) {
    const buttons = [];
    const footButton = (text, run) => {
      const b = el('button', 'btn btn-small btn-ghost', text);
      b.type = 'button';
      b.disabled = pinSaving;
      b.addEventListener('click', run);
      return b;
    };
    if (option) {
      const { name, tag } = shortName(option.id);
      const short = [name, tag].filter(Boolean).join(' ');
      if (settings.current && settings.current.model !== option.id) {
        const makeDefault = footButton('Make default', () => setDefault(option.id));
        makeDefault.classList.add('model-make-default');
        makeDefault.setAttribute('aria-label', `Make ${modelDisplayName(option.id)} the default`);
        buttons.push(makeDefault);
      }
      const b = footButton(`${pinned(option.id) ? 'Unpin' : 'Pin'} ${short}`, () => setPinned([option.id], !pinned(option.id)));
      b.classList.add('model-pin-active');
      buttons.push(b);
    }
    const all = Object.keys(settings.current?.perModel ?? {}).filter(pinned);
    if (all.length) buttons.push(footButton('Unpin all', () => setPinned(all, false)));
    return buttons;
  }

  async function setDefault(name) {
    if (defaultSaving || pinSaving) return;
    const list = picker;
    defaultSaving = true;
    list.setBusy(true);
    list.setStatus('Saving default…');
    try {
      await settings.save({ model: name });
      list.close();
      toast(`Default model set to ${modelDisplayName(name)}.`);
    } catch (err) {
      if (list.isOpen()) list.setStatus(errorText(err));
      else toast(errorText(err), { kind: 'error' });
    } finally {
      list.setBusy(false);
      defaultSaving = false;
    }
  }

  async function setPinned(names, on) {
    if (pinSaving || defaultSaving) return;
    pinSaving = true;
    // Focus leaves the footer first, so the list can redraw it.
    picker?.el.querySelector('.popover-search')?.focus();
    try {
      for (const model of names) await settings.saveModel({ model, pinned: on });
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    } finally {
      pinSaving = false;
      picker?.update(pickerGroups());
    }
  }

  function openModels() {
    fit.refresh(state.models.models ?? []);
    picker = openPopover({
      anchor: modelEl,
      label: 'Model for the next reply',
      heading: 'Model for this chat',
      note: 'The default is used for new chats and Side Chat.',
      className: 'model-popover',
      search: { label: 'Search models', placeholder: 'Search models', empty: 'No model matches.' },
      groups: pickerGroups(),
      footer: pickerFooter,
      onPick: (name, list) => {
        list.close();
        choose(name);
      },
      onClose: () => { picker = null; },
    });
  }

  function choose(name) {
    if (!name) return;
    state.selectedModel = name;
    if (state.current) state.current.model = name;
    renderModels();
    devBar.render();
  }

  modelEl.setAttribute('aria-haspopup', 'listbox');
  modelEl.setAttribute('aria-expanded', 'false');
  modelEl.addEventListener('click', () => (picker ? picker.close() : openModels()));
  // Arrow keys on the closed chip open the list, as on a native list box.
  modelEl.addEventListener('keydown', (e) => {
    if ((e.key !== 'ArrowDown' && e.key !== 'ArrowUp') || picker) return;
    e.preventDefault();
    openModels();
  });


  function renderModels() {
    ctx.side?.sync();
    const installed = state.models.models ?? [];
    const list = chatModels();
    const settingsReady = Boolean(settings.current || settings.error);
    // An embedding model can't chat: never the pick, even if it was saved or a draft's fallback.
    const usable = (name) => (isEmbedding(name) ? null : name);
    const selected = chooseModel(settingsReady ? list : [], {
      chatModel: usable(state.current?.model ?? state.current?.chat.model), saved: usable(settings.current?.model),
    });
    // Details (what a model can do) and fit readings arrive on their own and redraw this.
    if (state.models.reachable && installed.length) fit.refresh(installed);
    // Keep explicit picks in the view. An untouched draft follows the default.
    state.selectedModel = selected;
    state.current?.refresh();
    const info = list.find((m) => m.name === selected);
    const infoFit = info ? fitOf(info) : null;
    let status = null;
    if (modelsLoading && state.models.reachable === null) status = 'Loading models…';
    else if (!state.models.reachable) status = selected ? null : 'No model available';
    else if (!list.length) status = installed.length ? 'No chat models installed' : 'No models installed';
    else if (!selected) status = settingsReady ? 'Choose a model…' : 'Loading settings…';
    const unavailable = Boolean(selected && !info && state.models.reachable !== null);
    drawChip({ status: unavailable ? null : status, selected, check: infoFit, unavailable });
    modelEl.disabled = !settingsReady || !list.length || !state.models.reachable;
    if (modelEl.disabled) picker?.close();
    else picker?.update(pickerGroups());
    const notice = remoteCodingNotice(selected);
    modelEl.title = [info ? modelDisplayName(info.name) : null, info ? modelTitle(info).split('\n').slice(1).join('\n') : notice || 'Model for the next reply',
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
    thinkEl.setAttribute('aria-busy', String(effortSaving));
  }

  thinkEl.setAttribute('aria-haspopup', 'listbox');
  thinkEl.setAttribute('aria-expanded', 'false');
  thinkEl.removeAttribute('aria-pressed');
  let effortList = null;
  thinkEl.addEventListener('click', () => {
    if (effortList) {
      effortList.close();
      return;
    }
    if (effortSaving) return;
    const chatId = state.current?.chat.id ?? null;
    const own = settings.current?.chatEffort?.[chatId ?? 'next'];
    const current = own ?? 'default';
    const choices = [...levels, ['default', 'Use default', 'Follow the default effort in Settings.']];
    effortList = openPopover({
      anchor: thinkEl,
      label: 'Effort',
      heading: 'Effort',
      note: 'Applies to the next reply in this chat.',
      className: 'effort-popover',
      groups: [{ options: choices.map(([id, label, description], index) => ({
        id,
        main: label,
        sub: description,
        key: index + 1,
        lead: el('kbd', null, String(index + 1)),
        selected: id === current,
      })) }],
      onClose: () => { effortList = null; },
      onPick: async (id, list) => {
        if (effortSaving || chatId !== (state.current?.chat.id ?? null)) return;
        effortSaving = true;
        list.setBusy(true);
        let failure = null;
        try {
          settings.adopt(await settings.api.setChatEffort(chatId, id));
        } catch (err) {
          failure = errorText(err);
        }
        effortSaving = false;
        list.setBusy(false);
        renderThink();
        if (!failure) list.close();
        else if (list.isOpen()) list.setStatus(failure);
        else toast(failure, { kind: 'error' });
      },
    });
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
    // Your own server is only worth a banner when it is what this chat would use, and while it
    // answers, Ollama being off is no problem for this chat.
    const wantsServer = isServerId(state.selectedModel);
    const serverIssue = wantsServer || noModels || state.models.reachable === false ? state.models.serverError : null;
    const localIssue = settings.current?.remoteOllama?.only !== true && !(wantsServer && !selectedUnavailable)
      && (state.models.error || (state.models.reachable === false && !remoteIssue))
      ? ["Can't reach local Ollama. Turn on local AI, then try again.", state.models.error].filter(Boolean).join(' ')
      : null;
    if (localIssue || remoteIssue || serverIssue || selectedUnavailable) {
      text = [localIssue, remoteIssue, serverIssue, selectedUnavailable].filter(Boolean).join(' ');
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
    const fix = !localIssue && (remoteIssue || serverIssue || selectedUnavailable) ? null : noModels && !localIssue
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
      state.models = modelsFromReply(await api.models());
    } catch (err) {
      state.models = { reachable: false, version: null, models: [], error: errorText(err) };
    }
    modelsCheckedAt = Date.now();
    modelsLoading = false;
    renderModels();
    ctx.side?.refreshDestination();
    if (reloadModels) {
      reloadModels = false;
      loadModels();
    }
  }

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
