// Chat page: LOCAL's chat (public/js/chat.js, sidebar.js and context.js) as an Observatory page.
// Chat list with search, rename and delete; a conversation per chat, built once and patched;
// streaming replies with reasoning, stop, edit the last message, regenerate and copy; a model
// picker with the model's thinking switch; the context meter and its "start a new chat"
// banner; attachments (chat/attachments.js: attach button, paste, drag and drop, chips and
// their preview). Chats go through chat/api.js, settings through settings/store.js (the contract in
// docs/architecture/2026-12-09-phase2c-chat-contract.md).
//
// Live-view rule (as on the Monitor): stream events only update the turn's state; the reply is
// drawn at most once per animation frame, and not at all while the page or the window is
// hidden or another chat is shown. It catches up when it becomes visible.

import { chatApi } from '../chat/api.js';
import {
  groupChats, resultsLabel, modelLabel, modelTitle, chooseModel, lastIndexOfRole, errorText, linkForBrowser,
  deceptiveLinkDialog, ollamaStatus,
} from '../chat/chatfmt.js';
import { devSuggestions } from '../chat/toolfmt.js';
import { toolIcon } from '../chat/toolchips.js';
import {
  contextUsage, contextLevel, meterText, meterLabel, bannerText, contextDetails, growthRows,
} from '../chat/context.js';
import { thinkFor } from '../settings/prefs.js';
import { newTurn, applyEvent, isLive, measuredFirstToken, liveMessage } from '../chat/stream.js';
import { ChatView, chatIcon, iconButton } from '../chat/view.js';
import { svgIcon } from '../icons.js';
import { AttachmentTray, sentChip, previewAttachment } from '../chat/attachments.js';
import { attachmentIds } from '../chat/attachfmt.js';
import { confirmDialog, promptDialog, toast } from '../chat/dialog.js';
import { navigate, setStatus } from '../shell.js';
import { startSideChat } from '../chat/side.js';
import { openPreview } from '../chat/preview.js';
import { startDevBar } from '../chat/devbar.js';
import { openExportDialog } from '../chat/exportdialog.js';
import { startFind } from '../chat/find.js';
import { startFitCheck } from '../chat/fitpicker.js';
import { isSendKey } from '../settings/interfacefmt.js';
import { sendKeyNow } from '../settings/interface.js';
import { openShortcuts } from '../shortcuts.js';

const SEARCH_DEBOUNCE_MS = 180;
const BUSY_POLL_MS = 1500; // re-check a chat whose reply this page did not start
const SAVE_WAIT_MS = 15000; // after turn_finished; then the reply shows as interrupted
const MAX_CACHED_VIEWS = 12;
// The conversation's own width (not the window's: the chat list and the side chat take room):
// below COMPACT_BELOW the header drops labels and the model picker shows names only; below
// NARROW_BELOW the context meter hides its numbers too.
const COMPACT_BELOW = 780;
const NARROW_BELOW = 620;
// below TIGHT_BELOW the header controls move to a second row under the title.
const TIGHT_BELOW = 520;
// Below this window width the chat list folds away behind its toggle (Ctrl+B); matches app.css.
const FOLD_LIST_MEDIA = '(max-width: 960px)';
const LIST_KEY = 'chat.listCollapsed';
const NEEDS_MODEL = 'Install a model first (see the message above)';
const NEEDS_OLLAMA = 'Ollama is not running, so nothing can be sent yet';
const SUGGESTIONS = [
  'Explain how a rainbow forms, simply',
  'Help me write a short, friendly email',
  'Give me three ideas for a weekend project',
];

const $ = (sel) => document.querySelector(sel);

const now = () => performance.now();

/**
 * Starts the Chat page against the Tauri bridge and the shared settings (settings/store.js).
 * Returns { setActive(bool), actions } for the shell. Never throws for "Ollama is off": that
 * is a state the page shows.
 */
export function startChat(tauri, settings) {
  const api = chatApi(tauri);
  const page = $('[data-page="chat"]');
  const listEl = $('#chat-list');
  const searchEl = $('#chat-search');
  const titleEl = $('#chat-title');
  const renameBtn = $('#chat-rename');
  const modelEl = $('#chat-model');
  const bannerEl = $('#chat-banner');
  const scrollEl = $('#chat-scroll');
  const jumpEl = $('#chat-jump');
  const formEl = $('#chat-composer');
  const inputEl = $('#chat-input');
  const sendEl = $('#chat-send');
  const meterEl = $('#chat-meter');
  const meterFill = $('#chat-meter-fill');
  const meterTextEl = $('#chat-meter-text');
  const thinkEl = $('#chat-think');
  const thinkText = $('#chat-think-text');
  const ctxBannerEl = $('#chat-context-banner');
  const mainEl = $('.chat-main');
  const attachBtn = $('#chat-attach');
  const fileInput = $('#chat-file');
  const dropEl = $('#chat-drop');

  let active = false;
  let summaries = [];
  let listError = null;
  let listLoaded = false;
  let query = '';
  let models = { reachable: null, version: null, models: [], error: null };
  let modelsLoading = false;
  let modelsCheckedAt = null;
  let selectedModel = null;
  let compact = false; // the conversation is narrow (see COMPACT_BELOW)
  let recentChats = []; // the newest chats (unfiltered list), for the Ctrl+K palette
  const views = new Map(); // chat id → ChatView (built once)
  const turns = new Map(); // ChatView → running turn controller
  const waiting = new Map(); // ChatView → { timer, stopping } for replies this page did not start
  const details = new Map(); // model → its details (thinking, context) or null when unknown
  const dismissed = new Set(); // chat ids whose context banner was closed (this session)
  let current = null; // the ChatView on screen (chat.id null = a new chat not sent yet)
  let openToken = 0;
  let pendingIds = 0;
  let side = null; // the side chat panel (chat/side.js), started further down
  let find = null; // find in this chat (chat/find.js), started further down

  /** Whether the model picked now can see images (null until its details are known). */
  const modelVision = () => {
    const d = selectedModel ? details.get(selectedModel) : null;
    return d ? Boolean(d.vision) : null;
  };
  const openAttachment = (meta) => previewAttachment(api, meta, { vision: modelVision() });
  const tray = new AttachmentTray({
    api,
    el: $('#chat-tray'),
    onChange: () => renderComposer(),
    vision: modelVision,
    model: () => selectedModel,
    onOpen: openAttachment,
  });

  // 2d-4: the Chat / Developer switch and the folders bar above the message box.
  const devBar = startDevBar({
    settings,
    formEl,
    headTools: $('.chat-head-tools'),
    tray,
    details: () => (selectedModel ? details.get(selectedModel) ?? null : null),
    busy: () => turns.size > 0,
  });

  // The fit labels in the model picker (chat/fitpicker.js): reads only, never loads a model.
  const fit = startFitCheck({
    invoke: (cmd, args) => tauri.core.invoke(cmd, args),
    api: settings.api,
    details,
    onChange: () => renderModels(),
  });

  const visible = () => active && !document.hidden;
  const shown = (view) => visible() && view === current;

  // ---- helpers ------------------------------------------------------------------------

  async function copyText(text, button) {
    try {
      await navigator.clipboard.writeText(text);
      if (!button) return;
      button.classList.add('copied');
      if (button.classList.contains('md-copy')) {
        button.textContent = 'Copied';
        setTimeout(() => { button.textContent = 'Copy'; button.classList.remove('copied'); }, 1400);
      } else {
        const old = button.firstElementChild;
        button.replaceChildren(chatIcon('check'));
        setTimeout(() => { button.replaceChildren(old); button.classList.remove('copied'); }, 1400);
      }
    } catch {
      toast('Could not copy. Select the text and press Ctrl+C instead.', { kind: 'error' });
    }
  }

  const nearBottom = () => scrollEl.scrollHeight - scrollEl.scrollTop - scrollEl.clientHeight < 120;
  const scrollToBottom = () => { scrollEl.scrollTop = scrollEl.scrollHeight; };

  function busyIds() {
    const ids = new Set();
    for (const ctl of turns.values()) if (ctl.view.chat.id) ids.add(ctl.view.chat.id);
    for (const view of waiting.keys()) ids.add(view.chat.id);
    return ids;
  }

  const showReasoning = () => settings.current?.showReasoning === true;

  // ---- chat list ----------------------------------------------------------------------

  function listItem(chat) {
    const row = document.createElement('div');
    row.className = 'chat-item';
    row.dataset.id = chat.id;
    const open = document.createElement('button');
    open.type = 'button';
    open.className = 'chat-open';
    const title = document.createElement('span');
    title.className = 'chat-item-title';
    title.textContent = chat.title || 'New chat';
    open.append(title);
    if (chat.snippet) {
      const snip = document.createElement('span');
      snip.className = 'chat-item-snippet';
      snip.textContent = chat.snippet;
      open.append(snip);
    }
    open.addEventListener('click', () => openChat(chat.id));
    const actions = document.createElement('div');
    actions.className = 'chat-item-actions';
    const pinned = chat.pinned === true;
    if (pinned) row.classList.add('is-pinned');
    const pin = iconButton('pin', `${pinned ? 'Unpin' : 'Pin'} "${chat.title}"`, () => pinChat(chat.id, !pinned));
    pin.title = pinned ? 'Unpin' : 'Pin to the top';
    pin.setAttribute('aria-pressed', String(pinned));
    const exp = iconButton('download', `Export "${chat.title}"`, () => openExportDialog(api, chat.id, chat.title));
    exp.title = 'Export…';
    const rename = iconButton('pencil', `Rename "${chat.title}"`, () => renameChat(chat.id, chat.title));
    const del = iconButton('trash', `Delete "${chat.title}"`, () => deleteChat(chat.id, chat.title), 'danger');
    rename.title = 'Rename';
    del.title = 'Delete';
    actions.append(pin, exp, rename, del);
    row.append(open, actions);
    return row;
  }

  function listNote(text, retry) {
    const p = document.createElement('div');
    p.className = 'chat-list-empty';
    p.textContent = text;
    if (retry) {
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'btn btn-small';
      b.textContent = 'Try again';
      b.addEventListener('click', refreshList);
      p.append(b);
    }
    return p;
  }

  function renderList() {
    const frag = document.createDocumentFragment();
    if (listError) {
      frag.append(listNote(`Could not load your chats. ${listError}`, true));
    } else if (!listLoaded) {
      frag.append(listNote('Loading chats…'));
    } else if (!summaries.length) {
      frag.append(listNote(query ? `No chats match "${query}".` : 'No chats yet. Say hello to start one.'));
    } else if (query) {
      const h = document.createElement('h3');
      h.className = 'chat-group';
      h.textContent = resultsLabel(summaries.length);
      frag.append(h, ...summaries.map(listItem));
    } else {
      for (const group of groupChats(summaries)) {
        const h = document.createElement('h3');
        h.className = 'chat-group';
        h.textContent = group.label;
        frag.append(h, ...group.chats.map(listItem));
      }
    }
    listEl.replaceChildren(frag);
    markList();
  }

  /** Active and busy marks only; the list itself is not rebuilt. */
  function markList() {
    const busy = busyIds();
    for (const row of listEl.querySelectorAll('.chat-item')) {
      const on = row.dataset.id === current?.chat.id;
      row.classList.toggle('active', on);
      row.classList.toggle('busy', busy.has(row.dataset.id));
      const open = row.firstElementChild;
      if (on) open.setAttribute('aria-current', 'true'); else open.removeAttribute('aria-current');
    }
  }

  let listSeq = 0;
  async function refreshList() {
    const seq = ++listSeq;
    try {
      const result = await api.list(query || undefined);
      if (seq !== listSeq) return;
      summaries = Array.isArray(result) ? result : [];
      if (!query) recentChats = summaries;
      listError = null;
    } catch (err) {
      if (seq !== listSeq) return;
      listError = errorText(err);
    }
    listLoaded = true;
    renderList();
  }

  let searchTimer = 0;
  searchEl.addEventListener('input', () => {
    clearTimeout(searchTimer);
    searchTimer = setTimeout(() => {
      query = searchEl.value.trim();
      refreshList();
    }, SEARCH_DEBOUNCE_MS);
  });
  searchEl.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') {
      // Search now instead of waiting for the typing pause.
      e.preventDefault();
      clearTimeout(searchTimer);
      query = searchEl.value.trim();
      refreshList();
    } else if (e.key === 'Escape' && searchEl.value) {
      e.preventDefault();
      e.stopPropagation();
      searchEl.value = '';
      clearTimeout(searchTimer);
      query = '';
      refreshList();
    }
  });

  async function renameChat(id, oldTitle) {
    const title = await promptDialog({ title: 'Rename chat', label: 'Name', value: oldTitle });
    if (!title || title === oldTitle) return;
    try {
      await api.rename(id, title);
      const view = views.get(id);
      if (view) {
        view.chat.title = title;
        view.chat.titleSetByUser = true;
      }
      if (current?.chat.id === id) renderHead();
      await refreshList();
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
  }

  async function pinChat(id, pinned) {
    try {
      await api.pin(id, pinned);
      await refreshList();
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
  }

  async function deleteChat(id, title) {
    const running = busyIds().has(id);
    const ok = await confirmDialog({
      title: 'Delete this chat?',
      message: `"${title}" will be permanently deleted from this PC. This can't be undone.`
        + (running ? ' The reply being written will be stopped.' : ''),
      confirmLabel: 'Delete',
      danger: true,
    });
    if (!ok) return;
    try {
      await api.remove(id);
      const view = views.get(id);
      views.delete(id);
      if (view) {
        const ctl = turns.get(view);
        if (ctl) endTurn(ctl, { deleted: true });
        stopWatching(view);
        if (view === current) newChat();
      }
      await refreshList();
      toast('Chat deleted.');
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
  }

  // ---- models and Ollama --------------------------------------------------------------

  function renderModels() {
    side?.sync();
    const list = models.models ?? [];
    const options = [];
    if (modelsLoading && models.reachable === null) {
      options.push(new Option('Loading models…', ''));
    } else if (!models.reachable) {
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
    modelEl.disabled = !list.length || !models.reachable;
    // The open chat's model, else the default model from Settings, else the first installed.
    selectedModel = chooseModel(list, { chatModel: current?.model ?? current?.chat.model, saved: settings.current?.model });
    if (selectedModel) modelEl.value = selectedModel;
    const info = list.find((m) => m.name === selectedModel);
    const infoFit = info ? fit.fitFor(info, settings.current) : null;
    modelEl.title = info ? (infoFit ? `${modelTitle(info)}\n\n${infoFit.tooltip}` : modelTitle(info)) : 'Model for the next reply';
    setStatus('chat', ollamaStatus(models, { checkedAt: modelsCheckedAt }));
    renderBanner();
    syncEmpty();
    renderComposer();
    loadDetails(selectedModel);
    renderThink();
    renderMeter();
    tray.refresh();
  }

  // ---- the model's details, its thinking switch and the context meter -------------------

  async function loadDetails(name) {
    if (!name || details.has(name) || !models.reachable) return;
    details.set(name, null); // asked; null until known
    try {
      details.set(name, await settings.api.details(name));
    } catch {
      details.delete(name); // ask again next time
      return;
    }
    if (name === selectedModel) {
      renderThink();
      renderMeter();
      tray.refresh();
      devBar.render();
    }
  }

  function setHiddenEl(node, hidden) {
    if (node.hidden !== hidden) node.hidden = hidden;
  }

  let thinkSaving = false;
  /** LOCAL's "thinking on/off" chip, shown for models that can think; a click switches it. */
  function renderThink() {
    const d = selectedModel ? details.get(selectedModel) : null;
    const show = Boolean(d?.thinking && settings.current);
    setHiddenEl(thinkEl, !show);
    if (!show) return;
    const on = thinkFor(settings.current, selectedModel);
    thinkEl.setAttribute('aria-pressed', String(on));
    const text = on ? 'Thinking on' : 'Thinking off';
    if (thinkText.textContent !== text) thinkText.textContent = text;
    thinkEl.title = on
      ? `${selectedModel} thinks before answering (slower). Click to switch it off from the next message.`
      : `${selectedModel} answers straight away. Click to let it think first, from the next message.`;
    thinkEl.disabled = thinkSaving;
  }

  thinkEl.addEventListener('click', async () => {
    const name = selectedModel;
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

  /** The messages the meter counts: stored ones only (not the optimistic question). */
  const countedMessages = () => (current?.chat.messages ?? []).filter((m) => !m.pending);

  function usage() {
    const fallback = selectedModel ? details.get(selectedModel)?.configuredContext ?? null : null;
    return contextUsage(countedMessages(), fallback);
  }

  // The banner is built once; only its text changes.
  const ctxBannerText = document.createElement('span');
  const ctxBannerNew = document.createElement('button');
  ctxBannerNew.type = 'button';
  ctxBannerNew.className = 'btn btn-small';
  ctxBannerNew.textContent = 'New chat';
  ctxBannerNew.addEventListener('click', () => newChat());
  const ctxBannerClose = iconButton('close', 'Hide this message', () => {
    if (current?.chat.id) dismissed.add(current.chat.id);
    renderMeter();
  });
  ctxBannerEl.append(chatIcon('gauge', 'md'), ctxBannerText, ctxBannerNew, ctxBannerClose);

  /** LOCAL's context meter (top right) and its 75 % banner. */
  function renderMeter() {
    const u = usage();
    const show = Boolean(current) && (Boolean(u.last) || Boolean(u.limit));
    setHiddenEl(meterEl, !show);
    if (show) {
      const level = contextLevel(u.pct);
      if (meterEl.dataset.level !== level) meterEl.dataset.level = level;
      // Width through the CSSOM is allowed by the page's CSP (no inline style attribute).
      const width = `${u.pct ?? 0}%`;
      if (meterFill.style.width !== width) meterFill.style.width = width;
      const text = meterText(u);
      if (meterTextEl.textContent !== text) meterTextEl.textContent = text;
      meterEl.setAttribute('aria-label', meterLabel(u));
      meterEl.title = 'How much of the model’s memory this chat uses. Click for details.';
    }
    const id = current?.chat.id;
    const banner = id && !dismissed.has(id) ? bannerText(u) : null;
    setHiddenEl(ctxBannerEl, !banner);
    if (banner && ctxBannerText.textContent !== banner) ctxBannerText.textContent = banner;
  }

  /** LOCAL's context details dialog. */
  function contextDialog() {
    const u = usage();
    const info = contextDetails(u);
    const dlg = document.createElement('dialog');
    dlg.className = 'dialog context-dialog';
    const box = document.createElement('div');
    box.className = 'dialog-box';
    const head = document.createElement('div');
    head.className = 'context-head';
    const titles = document.createElement('div');
    const h = document.createElement('h2');
    h.textContent = 'Context: the model’s memory for this chat';
    const sub = document.createElement('p');
    sub.className = 'dialog-message';
    sub.textContent = 'Real counts from Ollama, updated after each reply.';
    titles.append(h, sub);
    const close = iconButton('close', 'Close', () => dlg.close());
    head.append(titles, close);

    const big = document.createElement('div');
    big.className = 'context-big';
    big.dataset.level = contextLevel(u.pct);
    const bar = document.createElement('span');
    bar.className = 'meter-bar wide';
    const fill = document.createElement('span');
    fill.className = 'meter-fill';
    fill.style.width = `${u.pct ?? 0}%`;
    bar.append(fill);
    const nums = document.createElement('p');
    nums.className = 'context-nums num';
    nums.textContent = info.headline;
    big.append(bar, nums);

    const dl = document.createElement('dl');
    dl.className = 'kv';
    for (const [k, v] of info.rows) {
      const dt = document.createElement('dt');
      dt.textContent = k;
      const dd = document.createElement('dd');
      dd.textContent = v;
      dl.append(dt, dd);
    }
    box.append(head, big, dl);

    const rows = growthRows(countedMessages());
    if (rows.length > 1) {
      const h3 = document.createElement('h3');
      h3.className = 'context-h3';
      h3.textContent = 'How it grew (last replies)';
      const table = document.createElement('table');
      table.className = 'context-table num';
      const tr = document.createElement('tr');
      for (const c of ['Reply', 'Sent', 'Written', 'Total']) {
        const th = document.createElement('th');
        th.textContent = c;
        tr.append(th);
      }
      table.append(tr);
      for (const r of rows) {
        const row = document.createElement('tr');
        for (const v of r) {
          const td = document.createElement('td');
          td.textContent = v;
          row.append(td);
        }
        table.append(row);
      }
      box.append(h3, table);
    }
    const explain = document.createElement('p');
    explain.className = 'context-explain';
    explain.textContent = 'Every message re-sends the whole chat to the model. When it no longer fits, Ollama drops the '
      + 'oldest messages, so the model forgets how the chat began. A new chat starts from zero.';
    const actions = document.createElement('div');
    actions.className = 'dialog-actions';
    const nc = document.createElement('button');
    nc.type = 'button';
    nc.className = 'btn btn-primary';
    nc.textContent = 'Start a new chat';
    nc.addEventListener('click', () => {
      dlg.close();
      newChat();
    });
    actions.append(nc);
    box.append(explain, actions);
    dlg.append(box);
    dlg.addEventListener('click', (e) => { if (e.target === dlg) dlg.close(); });
    dlg.addEventListener('close', () => dlg.remove());
    document.body.append(dlg);
    dlg.showModal();
    nc.focus();
  }
  meterEl.addEventListener('click', contextDialog);

  const PULL_COMMAND = 'ollama pull llama3.2';
  function renderBanner() {
    let text = null;
    const noModels = Boolean(models.reachable && !models.models?.length);
    if (models.reachable === false) {
      text = "Can't reach Ollama. Start Ollama, then try again.";
      if (models.error) text += ` (${models.error})`;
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
      models = {
        reachable: Boolean(result?.reachable),
        version: result?.version ?? null,
        models: Array.isArray(result?.models) ? result.models : [],
        error: result?.error ?? null,
      };
    } catch (err) {
      models = { reachable: false, version: null, models: [], error: errorText(err) };
    }
    modelsCheckedAt = Date.now();
    modelsLoading = false;
    renderModels();
  }

  modelEl.addEventListener('change', () => {
    selectedModel = modelEl.value || null;
    if (!selectedModel) return;
    if (current) current.model = selectedModel;
    const info = models.models.find((m) => m.name === selectedModel);
    modelEl.title = info ? modelTitle(info) : '';
    loadDetails(selectedModel);
    renderThink();
    renderMeter();
    tray.refresh();
    devBar.render();
    // As in LOCAL, the model picked here is the default for new chats too.
    if (settings.current && settings.current.model !== selectedModel) {
      settings.save({ model: selectedModel }).catch((err) => toast(errorText(err), { kind: 'error' }));
    }
  });

  // ---- conversation ---------------------------------------------------------------------

  // The empty state, built once. Chat mode and Developer mode each have their own icon, words
  // and starter questions (Developer's are named after the allowed folders); the parts are
  // rewritten only when the mode or the folders change.
  let emptyEl = null;
  const emptyParts = { mark: null, h: null, p: null, chips: null, key: null };

  function suggestionChip(text) {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'suggestion';
    b.textContent = text;
    b.addEventListener('click', () => {
      if (b.getAttribute('aria-disabled') === 'true') return;
      inputEl.value = text;
      autosize();
      renderComposer();
      inputEl.focus();
    });
    return b;
  }

  /** Why starter questions can't be used now (nothing could be sent), or null. */
  function chipBlocker() {
    if (models.reachable === false) return NEEDS_OLLAMA;
    if (models.reachable && !models.models.length) return NEEDS_MODEL;
    return null;
  }

  function emptyState() {
    if (!emptyEl) {
      emptyEl = document.createElement('div');
      emptyEl.className = 'chat-empty';
      emptyParts.mark = document.createElement('div');
      emptyParts.mark.className = 'chat-empty-mark';
      emptyParts.h = document.createElement('h2');
      emptyParts.p = document.createElement('p');
      emptyParts.chips = document.createElement('div');
      emptyParts.chips.className = 'suggestions';
      emptyEl.append(emptyParts.mark, emptyParts.h, emptyParts.p, emptyParts.chips);
    }
    syncEmpty();
    return emptyEl;
  }

  function syncEmpty() {
    if (!emptyEl) return;
    const s = settings.current;
    const dev = s?.mode === 'developer';
    const folders = dev && Array.isArray(s?.allowedFolders) ? s.allowedFolders : [];
    const key = dev ? `dev\n${folders.join('\n')}` : 'chat';
    if (emptyParts.key !== key) {
      emptyParts.key = key;
      emptyEl.classList.toggle('is-dev', dev);
      emptyParts.mark.replaceChildren(dev ? toolIcon('code', 'lg') : chatIcon('chat', 'lg'));
      emptyParts.h.textContent = dev ? 'What should I look up?' : 'What can I help with?';
      const n = folders.length;
      emptyParts.p.textContent = !dev
        ? 'Everything stays on this PC. No internet needed.'
        : n
          ? `Developer mode: the model can read the ${n === 1 ? 'folder' : `${n} folders`} above the message box, read-only.`
          : 'Developer mode: add a folder above the message box and the model can read it, read-only.';
      emptyParts.chips.replaceChildren(...(dev ? devSuggestions(folders) : SUGGESTIONS).map(suggestionChip));
    }
    const blocker = chipBlocker();
    for (const b of emptyParts.chips.children) {
      // aria-disabled rather than disabled, so the tooltip with the reason still shows.
      const off = String(Boolean(blocker));
      if (b.getAttribute('aria-disabled') !== off) b.setAttribute('aria-disabled', off);
      const title = blocker ?? 'Put this question in the message box';
      if (b.title !== title) b.title = title;
    }
  }

  /** Puts the current chat (or the empty state) in the scroller, without rebuilding it. */
  function renderStage() {
    const want = !current || current.isEmpty ? emptyState() : current.el;
    if (scrollEl.firstElementChild !== want) scrollEl.replaceChildren(want);
    scrollEl.classList.toggle('is-empty', want === emptyEl);
  }

  function renderHead() {
    const title = current?.chat.title || 'New chat';
    if (titleEl.textContent !== title) titleEl.textContent = title;
    titleEl.title = title;
    renameBtn.hidden = !current?.chat.id;
    side?.sync();
  }

  const handlers = {
    copy: copyText,
    edit: (view, msg, text) => editLast(view, msg, text),
    regenerate: (view) => regenerate(view),
    retry: (view) => regenerate(view),
    fileChip: (meta) => sentChip(api, meta, openAttachment),
    requestBody: (chatId, messageId) => api.requestBody(chatId, messageId),
  };

  // "Ask before each lookup": the Allow / Deny card (chat/askcard.js) answers for the chat on screen.
  scrollEl.addEventListener('observatory:lookup-answer', async (e) => {
    const { lookupId, allow, stale, failed } = e.detail ?? {};
    const chatId = current?.chat.id;
    if (!chatId || !lookupId) return;
    try {
      const waited = await api.lookupAnswer(chatId, lookupId, allow);
      if (!waited) stale?.();
    } catch (err) {
      failed?.(errorText(err));
    }
  });

  function newDraft() {
    return new ChatView({ id: null, title: 'New chat', messages: [] }, handlers);
  }

  function show(view, { focus = true } = {}) {
    if (current && current !== view) current.scrollTop = scrollEl.scrollTop;
    current?.cancelEdit();
    current = view;
    renderStage();
    renderHead();
    renderModels();
    markList();
    const ctl = turns.get(view);
    if (ctl) drawTurn(ctl);
    if (view.scrollTop === null || ctl || waiting.has(view)) scrollToBottom();
    else scrollEl.scrollTop = view.scrollTop;
    updateJump();
    renderMeter();
    find?.refresh();
    if (focus && active && !find?.isOpen) inputEl.focus();
  }

  function newChat() {
    if (current && current.chat.id === null && current.isEmpty) {
      inputEl.focus();
      return;
    }
    show(newDraft());
  }

  function trimCache() {
    if (views.size <= MAX_CACHED_VIEWS) return;
    for (const [id, view] of views) {
      if (views.size <= MAX_CACHED_VIEWS) break;
      if (view !== current && !turns.has(view) && !waiting.has(view)) views.delete(id);
    }
  }

  async function openChat(id) {
    if (current?.chat.id === id) {
      inputEl.focus();
      return;
    }
    const token = ++openToken;
    let view = views.get(id);
    if (!view) {
      try {
        const { chat, busy, asking } = (await api.get(id)) ?? {};
        if (token !== openToken) return;
        if (!chat) {
          toast('That chat no longer exists.', { kind: 'error' });
          refreshList();
          return;
        }
        chat.messages = Array.isArray(chat.messages) ? chat.messages : [];
        view = new ChatView(chat, handlers);
        views.set(id, view);
        trimCache();
        if (busy) {
          watchBusy(view);
          view.setAsking(asking ?? null); // a lookup waiting for Allow / Deny since before a reload
        }
      } catch (err) {
        if (token === openToken) toast(`Could not open the chat. ${errorText(err)}`, { kind: 'error' });
        return;
      }
    }
    show(view);
  }

  // ---- a reply this page did not start (it was running before a reload) -----------------

  /** Shows the chat as busy and re-reads it until the reply has been saved. */
  function watchBusy(view) {
    if (waiting.has(view)) return;
    waiting.set(view, { timer: 0, stopping: false });
    view.setWaiting(true);
    pollBusy(view, BUSY_POLL_MS);
    markList();
  }

  function stopWatching(view) {
    const w = waiting.get(view);
    if (!w) return;
    clearTimeout(w.timer);
    waiting.delete(view);
  }

  function pollBusy(view, delay) {
    const w = waiting.get(view);
    if (!w) return;
    clearTimeout(w.timer);
    w.timer = setTimeout(async () => {
      if (!waiting.has(view)) return;
      let reply = null;
      try {
        reply = await api.get(view.chat.id);
      } catch {
        pollBusy(view, BUSY_POLL_MS * 2); // try again a little later
        return;
      }
      if (!waiting.has(view)) return;
      if (reply?.busy) {
        view.setAsking(reply.asking ?? null);
        pollBusy(view, BUSY_POLL_MS);
        return;
      }
      // Finished (or deleted): swap in the chat as stored.
      stopWatching(view);
      const id = view.chat.id;
      if (!reply?.chat) {
        views.delete(id);
        if (view === current) newChat();
      } else {
        reply.chat.messages = Array.isArray(reply.chat.messages) ? reply.chat.messages : [];
        const fresh = new ChatView(reply.chat, handlers);
        views.set(id, fresh);
        if (view === current) show(fresh, { focus: false });
      }
      markList();
      renderComposer();
      refreshList();
    }, delay);
  }

  // ---- composer -------------------------------------------------------------------------

  function autosize() {
    inputEl.style.height = 'auto';
    inputEl.style.height = `${Math.min(inputEl.scrollHeight, 240)}px`;
  }

  function sendBlocker() {
    if (current && waiting.has(current)) return 'A reply is still being written in this chat';
    if (!models.reachable) return models.reachable === null ? 'Checking Ollama…' : 'Ollama is not running';
    if (!selectedModel) return 'Install a model first';
    if (tray.reading) return 'Wait until the attached files have been read';
    if (!inputEl.value.trim() && !tray.ready().length) return 'Type a message first';
    return null;
  }

  function renderComposer() {
    const ctl = current && turns.get(current);
    const wait = current && waiting.get(current);
    const stopMode = Boolean(ctl || wait);
    sendEl.classList.toggle('is-stop', stopMode);
    const icon = stopMode ? 'stop' : 'send';
    if (sendEl.dataset.icon !== icon) {
      sendEl.dataset.icon = icon;
      sendEl.replaceChildren(chatIcon(icon, 'md'));
    }
    if (stopMode) {
      const stopping = (ctl || wait).stopping;
      sendEl.disabled = stopping;
      sendEl.setAttribute('aria-label', 'Stop');
      sendEl.title = stopping ? 'Stopping…' : 'Stop (Esc)';
    } else {
      const blocker = sendBlocker();
      sendEl.disabled = Boolean(blocker);
      sendEl.setAttribute('aria-label', 'Send');
      sendEl.title = blocker ?? 'Send (Enter)';
    }
    inputEl.placeholder = models.reachable === false ? 'Start Ollama to chat' : 'Message your local AI';
  }

  // ---- turns ----------------------------------------------------------------------------

  /** Draws the live reply for `ctl` now, if its chat is on screen. */
  function drawTurn(ctl) {
    ctl.frame = 0;
    if (!ctl.live || !shown(ctl.view)) {
      ctl.dirty = true;
      return;
    }
    ctl.dirty = false;
    const stick = nearBottom();
    ctl.live.render(ctl.turn, { stopping: ctl.stopping, showReasoning: showReasoning() });
    if (stick) scrollToBottom();
    updateJump();
  }

  function schedule(ctl) {
    if (ctl.frame || !shown(ctl.view)) {
      ctl.dirty = true;
      return;
    }
    ctl.frame = requestAnimationFrame(() => drawTurn(ctl));
  }

  function onStart(ctl) {
    const { view, turn } = ctl;
    if (!view.chat.id && turn.chatId) {
      view.chat.id = turn.chatId;
      views.set(turn.chatId, view);
    }
    if (turn.summary?.title) view.chat.title = turn.summary.title;
    if (turn.userMessage && ctl.pendingId) view.replace(ctl.pendingId, turn.userMessage);
    ctl.pendingId = null;
    ctl.live.setId(turn.assistantId);
    if (view === current) renderHead();
    if (ctl.stopRequested) stop(view);
    refreshList();
  }

  /** Ends a turn: swaps in the stored (or interrupted) message and frees the chat. */
  function endTurn(ctl, { message = null, deleted = false } = {}) {
    if (ctl.ended) return;
    ctl.ended = true;
    clearTimeout(ctl.saveTimer);
    if (ctl.frame) cancelAnimationFrame(ctl.frame);
    const { view, turn } = ctl;
    turns.delete(view);
    if (deleted) return;
    const extra = { firstTokenMs: turn.stats?.time_to_first_token_ms ?? measuredFirstToken(turn) };
    const stick = view === current && nearBottom();
    view.finishLive(message ?? liveMessage(turn, { model: ctl.model, interrupted: true }), extra);
    if (turn.summary?.title) view.chat.title = turn.summary.title;
    view.chat.model = ctl.model;
    view.setBusy(false);
    if (view === current) {
      renderHead();
      renderComposer();
      renderMeter();
      if (stick) scrollToBottom();
      updateJump();
    } else if (message?.error) {
      toast(`A reply in "${view.chat.title}" failed: ${message.error}`, { kind: 'error', timeout: 7000 });
    }
    markList();
    refreshList();
  }

  function onEvent(ctl, ev) {
    if (ctl.ended) return;
    const changed = applyEvent(ctl.turn, ev, now());
    if (changed.has('start')) onStart(ctl);
    if (changed.has('saved')) {
      endTurn(ctl, { message: ctl.turn.saved ?? liveMessage(ctl.turn, { model: ctl.model }) });
      return;
    }
    if (changed.has('finished')) {
      // The stored message should follow at once. If it never comes, say so.
      clearTimeout(ctl.saveTimer);
      ctl.saveTimer = setTimeout(() => endTurn(ctl), SAVE_WAIT_MS);
    }
    if (changed.size) schedule(ctl);
  }

  /**
   * Runs one reply in `view`. `call(onEvent)` starts it (chat_send / chat_edit /
   * chat_regenerate); `undo()` puts the view back if the core refuses before it starts.
   */
  async function runTurn(view, { call, undo, pendingId = null }) {
    const ctl = {
      view, turn: newTurn(now()), model: selectedModel, pendingId,
      live: null, frame: 0, dirty: false, stopping: false, stopRequested: false, ended: false, saveTimer: 0,
    };
    turns.set(view, ctl);
    ctl.live = view.startLive();
    view.setBusy(true);
    renderStage();
    if (view === current) {
      renderComposer();
      scrollToBottom();
    }
    markList();
    schedule(ctl);
    try {
      await call((ev) => onEvent(ctl, ev));
    } catch (err) {
      if (ctl.ended) return;
      const text = errorText(err);
      if (ctl.turn.chatId) {
        // Refused after it started (should not happen): keep what was written.
        ctl.turn.error = text;
        endTurn(ctl);
        return;
      }
      ctl.ended = true;
      if (ctl.frame) cancelAnimationFrame(ctl.frame);
      turns.delete(view);
      view.dropLive();
      undo();
      view.setBusy(false);
      if (view === current) {
        renderStage();
        renderComposer();
      }
      markList();
      toast(text, { kind: 'error', timeout: 7000 });
      if (/model|ollama/i.test(text)) loadModels();
    }
  }

  function send() {
    const view = current;
    if (!view || turns.has(view) || sendBlocker()) return;
    // With files attached the text may be empty, as in LOCAL.
    const text = inputEl.value.trim() ? inputEl.value : '';
    const files = tray.takeReady();
    inputEl.value = '';
    autosize();
    const pendingId = `pending-${++pendingIds}`;
    const optimistic = { id: pendingId, role: 'user', content: text, createdAt: new Date().toISOString(), pending: true };
    if (files.length) optimistic.attachments = files;
    view.append(optimistic);
    const chatId = view.chat.id;
    const model = selectedModel;
    runTurn(view, {
      pendingId,
      call: (onEv) => api.send({ chatId, content: text, model, attachments: attachmentIds(files) }, onEv),
      undo: () => {
        const i = view.rows.findIndex((r) => r.msg.id === pendingId);
        if (i >= 0) view.truncate(i);
        tray.restore(files); // not used: they can be sent again
        // Give the words back, as LOCAL does, unless something new was typed meanwhile.
        if (view === current && !inputEl.value) {
          inputEl.value = text;
          autosize();
        }
      },
    });
  }

  function editLast(view, msg, text) {
    if (turns.has(view) || !view.chat.id || !selectedModel || !models.reachable) {
      if (!models.reachable || !selectedModel) toast(sendBlocker() ?? 'Not available right now.', { kind: 'error' });
      return;
    }
    const i = view.chat.messages.indexOf(msg);
    if (i < 0 || i !== lastIndexOfRole(view.chat.messages, 'user')) return;
    const before = view.chat.messages.slice();
    view.truncate(i);
    const pendingId = `pending-${++pendingIds}`;
    view.append({ ...msg, id: pendingId, content: text, pending: true });
    const chatId = view.chat.id;
    const model = selectedModel;
    runTurn(view, {
      pendingId,
      call: (onEv) => api.edit({ chatId, messageId: msg.id, content: text, model }, onEv),
      undo: () => view.restore(before),
    });
  }

  function regenerate(view) {
    if (turns.has(view) || !view.chat.id) return;
    if (!models.reachable || !selectedModel) {
      toast(sendBlocker() ?? 'Not available right now.', { kind: 'error' });
      return;
    }
    const before = view.chat.messages.slice();
    const last = before.length - 1;
    if (before[last]?.role === 'assistant') view.truncate(last);
    const chatId = view.chat.id;
    const model = selectedModel;
    runTurn(view, {
      call: (onEv) => api.regenerate({ chatId, model }, onEv),
      undo: () => view.restore(before),
    });
  }

  function stop(view = current) {
    const wait = view && waiting.get(view);
    if (wait) {
      if (wait.stopping) return;
      wait.stopping = true;
      view.setWaiting(true, { stopping: true });
      api.stop(view.chat.id)
        .then(() => pollBusy(view, 200))
        .catch((err) => {
          wait.stopping = false;
          view.setWaiting(true);
          toast(errorText(err), { kind: 'error' });
        })
        .finally(() => { if (view === current) renderComposer(); });
      if (view === current) renderComposer();
      return;
    }
    const ctl = view && turns.get(view);
    if (!ctl || ctl.stopping || !isLive(ctl.turn)) return;
    if (!ctl.turn.chatId) {
      ctl.stopRequested = true; // sent as soon as the core says which chat it is
    } else {
      api.stop(ctl.turn.chatId).catch((err) => toast(errorText(err), { kind: 'error' }));
    }
    ctl.stopping = true;
    schedule(ctl);
    if (view === current) renderComposer();
  }

  const replyRunning = () => Boolean(current && (turns.has(current) || waiting.has(current)));
  formEl.addEventListener('submit', (e) => {
    e.preventDefault();
    if (replyRunning()) stop();
    else send();
  });
  inputEl.addEventListener('input', () => {
    autosize();
    renderComposer();
  });
  inputEl.addEventListener('keydown', (e) => {
    if (isSendKey(e, sendKeyNow())) {
      e.preventDefault();
      if (!replyRunning()) send();
    } else if (e.key === 'Enter' && e.ctrlKey && !e.isComposing) {
      // Ctrl+Enter while Enter sends: a new line, as Shift+Enter (a textarea ignores Ctrl+Enter).
      e.preventDefault();
      inputEl.setRangeText('\n', inputEl.selectionStart, inputEl.selectionEnd, 'end');
      inputEl.dispatchEvent(new Event('input', { bubbles: true }));
    } else if (e.key === 'ArrowUp' && !e.shiftKey && !e.ctrlKey && !e.altKey && !e.metaKey && !inputEl.value && current?.editLast()) {
      e.preventDefault(); // Up in an empty box: edit your last message
    }
  });
  document.addEventListener('keydown', (e) => {
    if (e.ctrlKey && e.shiftKey && !e.altKey && e.key.toLowerCase() === 'o') {
      e.preventDefault();
      navigate('chat', newChat);
      return;
    }
    if (e.key === 'Escape' && active && replyRunning() && !document.querySelector('dialog[open]') && linkMenu.hidden) {
      stop();
    }
  });

  // ---- attaching files: the button, paste and drag and drop (LOCAL's wiring) ----------------

  attachBtn.append(chatIcon('clip', 'md'));
  attachBtn.addEventListener('click', () => fileInput.click());
  fileInput.addEventListener('change', () => {
    tray.addFiles(Array.from(fileInput.files || []));
    fileInput.value = '';
    inputEl.focus();
  });
  // Paste: files (screenshots, copied files) are attached; plain text pastes as normal.
  inputEl.addEventListener('paste', (e) => {
    const files = Array.from(e.clipboardData?.files || []);
    if (!files.length) return;
    e.preventDefault();
    tray.addFiles(files);
  });
  const dragHasFiles = (e) => Array.from(e.dataTransfer?.types || []).includes('Files');
  let dragDepth = 0;
  const showDrop = (on) => {
    if (dropEl.hidden !== !on) dropEl.hidden = !on;
  };
  mainEl.addEventListener('dragenter', (e) => {
    if (!dragHasFiles(e)) return;
    e.preventDefault();
    dragDepth += 1;
    showDrop(true);
  });
  mainEl.addEventListener('dragover', (e) => {
    if (!dragHasFiles(e)) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = 'copy';
  });
  mainEl.addEventListener('dragleave', (e) => {
    if (!dragHasFiles(e)) return;
    dragDepth = Math.max(0, dragDepth - 1);
    if (dragDepth === 0) showDrop(false);
  });
  mainEl.addEventListener('drop', (e) => {
    if (!dragHasFiles(e)) return;
    e.preventDefault();
    dragDepth = 0;
    showDrop(false);
    tray.addFiles(Array.from(e.dataTransfer.files || []));
    inputEl.focus();
  });
  // A file dropped anywhere else must never open in the window (it would replace the app).
  window.addEventListener('dragover', (e) => { if (dragHasFiles(e)) e.preventDefault(); });
  window.addEventListener('drop', (e) => { if (dragHasFiles(e)) e.preventDefault(); });

  $('#chat-new').addEventListener('click', newChat);
  renameBtn.addEventListener('click', () => {
    if (current?.chat.id) renameChat(current.chat.id, current.chat.title);
  });

  // Code-block Copy buttons and links inside replies (delegated: replies are built once).
  // Links never navigate the app window: the core checks the address and opens it in the
  // default browser. Right-click (or the context-menu key) offers Open and Copy link.
  async function linkAction(link) {
    const href = link.dataset.href;
    if (!href) return;
    // Security review 2026-12-09: words that read as another address ask first.
    if (link.dataset.deceptive && !(await confirmDialog(deceptiveLinkDialog(link.textContent, href)))) return;
    api.openExternal(linkForBrowser(href))
      .catch((err) => toast(`Could not open the link. ${errorText(err)}`, { kind: 'error', timeout: 6000 }));
  }

  // One small menu for every link, built once.
  const linkMenu = document.createElement('div');
  linkMenu.className = 'ctx-menu';
  linkMenu.setAttribute('role', 'menu');
  linkMenu.hidden = true;
  let menuLink = null;
  const menuItem = (label, icon, run) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.setAttribute('role', 'menuitem');
    b.append(chatIcon(icon), document.createTextNode(label));
    b.addEventListener('click', () => {
      const link = menuLink;
      closeLinkMenu();
      if (link) run(link);
    });
    return b;
  };
  const menuHost = document.createElement('div');
  menuHost.className = 'ctx-menu-host';
  linkMenu.append(
    menuHost,
    menuItem('Open in browser', 'external', linkAction),
    menuItem('Copy link', 'copy', (link) => {
      navigator.clipboard.writeText(link.dataset.href).then(
        () => toast('Link copied.'),
        () => toast('Could not copy the link.', { kind: 'error' }),
      );
    }),
  );
  document.body.append(linkMenu);

  function openLinkMenu(link, x, y) {
    menuLink = link;
    let host = link.dataset.href;
    try { host = new URL(host).host; } catch { /* shown as is */ }
    menuHost.textContent = host;
    linkMenu.hidden = false;
    // Kept inside the window; positioned through the CSSOM (allowed by the CSP).
    const r = linkMenu.getBoundingClientRect();
    linkMenu.style.left = `${Math.max(8, Math.min(x, innerWidth - r.width - 8))}px`;
    linkMenu.style.top = `${Math.max(8, Math.min(y, innerHeight - r.height - 8))}px`;
    linkMenu.querySelector('[role="menuitem"]').focus();
  }

  function closeLinkMenu() {
    if (linkMenu.hidden) return;
    const refocus = linkMenu.contains(document.activeElement);
    linkMenu.hidden = true;
    const link = menuLink;
    menuLink = null;
    if (refocus && link?.isConnected) link.focus();
  }
  document.addEventListener('pointerdown', (e) => { if (!linkMenu.contains(e.target)) closeLinkMenu(); });
  document.addEventListener('keydown', (e) => {
    if (linkMenu.hidden) return;
    if (e.key === 'Escape') {
      e.preventDefault();
      closeLinkMenu();
    } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      const items = [...linkMenu.querySelectorAll('[role="menuitem"]')];
      const i = items.indexOf(document.activeElement);
      items[(i + (e.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length].focus();
    }
  });
  window.addEventListener('blur', closeLinkMenu);
  scrollEl.addEventListener('scroll', closeLinkMenu, { passive: true });
  scrollEl.addEventListener('contextmenu', (e) => {
    const link = e.target.closest('a.md-link');
    if (!link) return;
    e.preventDefault();
    if (e.clientX === 0 && e.clientY === 0) {
      // From the keyboard (context-menu key): open below the link.
      const r = link.getBoundingClientRect();
      openLinkMenu(link, r.left, r.bottom + 4);
    } else {
      openLinkMenu(link, e.clientX, e.clientY);
    }
  });

  scrollEl.addEventListener('click', (e) => {
    const link = e.target.closest('a.md-link');
    if (link) {
      e.preventDefault();
      linkAction(link);
      return;
    }
    const code = () => e.target.closest('.md-code')?.querySelector('pre')?.textContent ?? '';
    const copy = e.target.closest('[data-copy="code"]');
    if (copy) copyText(code(), copy);
    else if (e.target.closest('[data-preview="code"]')) preview(code());
  });
  scrollEl.addEventListener('keydown', (e) => {
    const link = e.target.closest?.('a.md-link');
    if (link && e.key === 'Enter') {
      e.preventDefault();
      linkAction(link);
    }
  });

  // ---- side chat and HTML preview (2d-5: chat/side.js, chat/preview.js) ------------------
  function preview(code) {
    openPreview(code, api.previewCreate);
  }
  side = startSideChat({
    api,
    mainChatId: () => current?.chat.id ?? null,
    reachable: () => models.reachable,
    isVisible: () => active,
    onCopy: copyText,
    onLink: linkAction,
    onPreview: preview,
  });
  document.addEventListener('keydown', (e) => {
    if (e.ctrlKey && e.shiftKey && !e.altKey && e.key.toLowerCase() === 's' && active && !document.querySelector('dialog[open]')) {
      e.preventDefault();
      side.toggle();
    }
  });

  // ---- find in this chat (Ctrl+F) and search all chats (Ctrl+Shift+F): chat/find.js ------
  find = startFind({ host: mainEl, root: () => (current && !current.isEmpty ? current.el : null), scroller: scrollEl });
  const searchAll = () => {
    navigate('chat', () => {
      searchEl.focus();
      searchEl.select();
    });
  };
  document.addEventListener('keydown', (e) => {
    if (!e.ctrlKey || e.altKey || e.key.toLowerCase() !== 'f' || document.querySelector('dialog[open]')) return;
    if (e.shiftKey) {
      e.preventDefault();
      searchAll();
    } else if (active) {
      e.preventDefault();
      find.open();
    }
  });

  // "Jump to latest" when scrolled up from the end of a long chat.
  let jumpFrame = 0;
  function updateJump() {
    const hide = !current || current.isEmpty || nearBottom();
    if (jumpEl.hidden !== hide) jumpEl.hidden = hide;
  }
  scrollEl.addEventListener('scroll', () => {
    if (jumpFrame) return;
    jumpFrame = requestAnimationFrame(() => {
      jumpFrame = 0;
      updateJump();
    });
  }, { passive: true });
  jumpEl.append(chatIcon('arrowDown'), document.createTextNode('Latest'));
  jumpEl.addEventListener('click', () => {
    scrollEl.scrollTo({ top: scrollEl.scrollHeight, behavior: 'smooth' });
  });

  // ---- the chat list: docked, or folded behind its toggle (Ctrl+B) ----------------------
  // Wide windows: the toggle hides or shows the docked list (remembered). Narrow windows
  // (FOLD_LIST_MEDIA): the list is folded away and the toggle shows it over the conversation;
  // picking a chat, Esc or a click outside folds it again.
  const listToggle = $('#chat-list-toggle');
  const sideEl = $('.chat-side');
  const narrowList = matchMedia(FOLD_LIST_MEDIA);
  let listCollapsed = false;
  try { listCollapsed = localStorage.getItem(LIST_KEY) === '1'; } catch { /* preference only */ }
  let listOpen = false;
  const listShown = () => (narrowList.matches ? listOpen : !listCollapsed);

  function renderListFold() {
    const narrow = narrowList.matches;
    page.classList.toggle('list-collapsed', !narrow && listCollapsed);
    page.classList.toggle('list-open', narrow && listOpen);
    const shown = listShown();
    listToggle.setAttribute('aria-expanded', String(shown));
    const label = shown ? 'Hide the chat list' : 'Show the chat list';
    listToggle.setAttribute('aria-label', label);
    listToggle.title = `${label} (Ctrl+B)`;
  }

  function toggleList(show = !listShown()) {
    if (narrowList.matches) {
      listOpen = show;
    } else {
      listCollapsed = !show;
      try { localStorage.setItem(LIST_KEY, listCollapsed ? '1' : '0'); } catch { /* preference only */ }
    }
    renderListFold();
    if (show && narrowList.matches) searchEl.focus();
  }

  function foldListOverlay() {
    if (!listOpen) return;
    listOpen = false;
    renderListFold();
  }

  listToggle.append(svgIcon(['M4 5h16v14H4Z', 'M10 5v14']));
  listToggle.firstElementChild.classList.add('icon-sm');
  listToggle.addEventListener('click', () => toggleList());
  narrowList.addEventListener('change', () => { listOpen = false; renderListFold(); });
  listEl.addEventListener('click', (e) => { if (e.target.closest('.chat-open')) foldListOverlay(); });
  $('#chat-new').addEventListener('click', foldListOverlay);
  mainEl.addEventListener('pointerdown', (e) => { if (listOpen && !sideEl.contains(e.target)) foldListOverlay(); });
  document.addEventListener('keydown', (e) => {
    if (!active || document.querySelector('dialog[open]')) return;
    if (e.ctrlKey && !e.shiftKey && !e.altKey && e.key.toLowerCase() === 'b') {
      e.preventDefault();
      toggleList();
    } else if (e.key === 'Escape' && listOpen && sideEl.contains(document.activeElement)) {
      foldListOverlay();
      inputEl.focus();
    }
  });
  renderListFold();

  // ---- a narrow conversation: fewer labels in the header and under the message box ----------
  new ResizeObserver(() => {
    const width = mainEl.clientWidth;
    if (!width) return; // hidden page
    const c = width < COMPACT_BELOW;
    mainEl.classList.toggle('is-narrow', width < NARROW_BELOW);
    mainEl.classList.toggle('is-tight', width < TIGHT_BELOW);
    if (c === compact) return;
    compact = c;
    mainEl.classList.toggle('is-compact', c);
    renderModels(); // names only in the model picker
  }).observe(mainEl);

  // Settings changed (here or on the Settings page): reasoning, thinking, default model.
  function applySettings() {
    page.classList.toggle('hide-reasoning', !showReasoning());
    renderModels();
    syncEmpty();
    devBar.render();
    for (const ctl of turns.values()) schedule(ctl);
  }
  settings.onChange(applySettings);

  function catchUp() {
    if (!visible()) return;
    const ctl = current && turns.get(current);
    if (ctl?.dirty) drawTurn(ctl);
    side?.catchUp();
    updateJump();
    // Ollama may have been started meanwhile (LOCAL re-checks when the tab comes back).
    if (models.reachable === false || (models.reachable && !models.models.length)) loadModels();
  }
  document.addEventListener('visibilitychange', catchUp);
  window.addEventListener('observatory:chats-changed', () => refreshList()); // after an import
  // Settings › Data › Delete all chats: forget every open chat and start afresh.
  window.addEventListener('observatory:chats-deleted', () => {
    for (const view of [...waiting.keys()]) stopWatching(view);
    views.clear();
    show(newDraft(), { focus: false });
    refreshList();
  });

  show(newDraft(), { focus: false });
  page.classList.toggle('hide-reasoning', !showReasoning());
  renderList();
  refreshList();
  loadModels();
  page.dataset.ready = 'true';

  return {
    setActive(on) {
      active = on;
      if (on) {
        catchUp();
        if (!document.querySelector('dialog[open]')) inputEl.focus();
      }
    },
    actions: [
      {
        id: 'chat:new', label: 'Chat: new chat', hint: 'Start a new conversation', keys: 'Ctrl+Shift+O',
        route: 'chat', run: newChat,
      },
      {
        id: 'chat:search', label: 'Chat: search chats', hint: 'Find a chat by its title or what was said',
        route: 'chat', run: () => { if (!listShown()) toggleList(true); searchEl.focus(); searchEl.select(); },
      },
      {
        id: 'chat:side', label: 'Chat: side chat', hint: 'Open the side chat for quick questions', keys: 'Ctrl+Shift+S',
        route: 'chat', run: () => side.setOpen(true),
      },
      {
        id: 'chat:list', label: 'Chat: show or hide the chat list', hint: 'Fold the list of chats away, or bring it back', keys: 'Ctrl+B',
        route: 'chat', run: () => toggleList(),
      },
      {
        id: 'chat:find', label: 'Chat: find in this chat', hint: 'Highlight words in the open chat (Ctrl+F)',
        route: 'chat', run: () => find.open(),
      },
      {
        id: 'chat:search-all', label: 'Chat: search all chats', hint: 'Search every chat for words (Ctrl+Shift+F)',
        route: 'chat', run: searchAll,
      },
      {
        id: 'chat:export', label: 'Chat: export this chat…', hint: 'Save the open chat as Markdown or JSON',
        route: 'chat',
        run: () => {
          if (current?.chat.id) openExportDialog(api, current.chat.id, current.chat.title);
          else toast('Open a saved chat first: this one has no messages yet.');
        },
      },
      {
        id: 'chat:pin', label: 'Chat: pin or unpin this chat', hint: 'Keep the open chat at the top of the list',
        route: 'chat',
        run: () => {
          const id = current?.chat.id;
          if (!id) return toast('Open a saved chat first: this one has no messages yet.');
          const s = summaries.find((x) => x.id === id);
          return pinChat(id, !(s?.pinned === true));
        },
      },
      {
        id: 'help:shortcuts', label: 'Keyboard shortcuts', hint: 'Every keyboard shortcut in Observatory',
        run: openShortcuts,
      },
    ],
    /** The newest chats, for the palette ("open a chat by its title"). */
    recentChats: () => recentChats.map((c) => ({
      id: c.id, title: c.title || 'New chat', updatedAt: c.updated_at ?? c.updatedAt ?? null,
      open: () => openChat(c.id),
    })),
  };
}
