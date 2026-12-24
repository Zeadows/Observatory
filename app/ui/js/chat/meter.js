// The Chat page's context meter (pages/chat.js is the coordinator): the meter in the header, the
// banner above the message box (built once, only its text and buttons change) and the details
// dialog behind a click.
//
// S5 (D15): before sending, the meter shows the core's estimate of the whole next request
// (`chat_estimate`: system prompt, skills, tools, earlier messages with summaries applied,
// attached files and the message being typed, plus a reply allowance) against the effective
// context. It warns from ~85% and holds the message back above 100% with the ways out
// (summarise older messages, a new chat with a summary, more context) and "Send anyway"
// (Ollama then refuses; nothing is ever cut silently). Without an estimate (Ollama off, no
// model) it falls back to LOCAL's meter: the real counts of the last reply.

import { contextUsage, contextLevel, meterText, meterLabel, lastReplyLabel, bannerText, contextDetails, growthRows, measuredContext, meterShown } from './context.js';
import {
  estimateUsage, estimateMeterLevel, estimateMeterText, estimateHeadline, estimateLabel, estimateRows,
  estimateBanner, overBlocker, estimateKey, sendAnywayTitle, notFittingText,
} from './estimatefmt.js';
import { attachmentIds } from './attachfmt.js';
import { isServerId } from './chatfmt.js';
import { chatIcon, iconButton } from './view.js';
import { setHidden, setText, el } from '../dom.js';

const ESTIMATE_WAIT_MS = 350; // after the last keystroke or change

export function startMeter(ctx) {
  const { meterEl, meterFill, meterTextEl, compactButton, ctxBannerEl, inputEl } = ctx.dom;
  const { state, details, turns } = ctx;

  const dismissed = new Set(); // chat ids whose context banner was closed (this session)

  /** The messages the meter counts: stored ones only (not the optimistic question). */
  const countedMessages = () => (state.current?.chat.messages ?? []).filter((m) => !m.pending);

  function usage() {
    const estimate = current();
    const fallback = estimate?.limit ?? details.get(state.selectedModel)?.configuredContext ?? null;
    return measuredContext(countedMessages(), state.selectedModel, state.current?.activeSummaries ?? [], fallback,
      estimate?.source ?? (fallback ? 'model' : null))
      ?? contextUsage([], fallback);
  }

  // ---- the estimate (S5) ------------------------------------------------------------------

  let estimate = null; // { key, chatId, model, reply }
  let wantKey = '';
  let timer = 0;
  let seq = 0;
  let overrideKey = null; // "Send anyway" for exactly this draft

  /** What the next estimate would be for (null: nothing to estimate now). */
  function request() {
    const view = state.current;
    if (!view || view.readOnly || !state.models.reachable || !state.selectedModel) return null;
    if (turns.has(view) || ctx.compactingNow?.(view)) return null; // the chat changes while a reply is written
    const draft = inputEl.value.trim() ? inputEl.value : '';
    const attachments = attachmentIds(ctx.tray?.ready?.() ?? []);
    const chatId = view.chat.id ?? null;
    if (!chatId && !draft && !attachments.length) return null;
    const args = { chatId, model: state.selectedModel, draft, attachments };
    const ids = ctx.knowledge?.ids() ?? []; // S16: a saved chat's own choice is read by the core
    if (!chatId && ids.length) args.knowledge = ids;
    return { args, key: estimateKey({ ...args, knowledge: ids, memory: ctx.settings?.current?.memory ?? null, messages: countedMessages(), summaries: view.chat.summaries }) };
  }

  /** The estimate for the chat and model on screen, or null (then the meter uses real counts). */
  function current() {
    const view = state.current;
    if (!estimate || !view) return null;
    if (estimate.chatId !== (view.chat.id ?? null) || estimate.model !== state.selectedModel) return null;
    return estimateUsage(estimate.reply, { server: isServerId(state.selectedModel) });
  }

  /** Asks for a new estimate after a short pause, when what it depends on changed. */
  function scheduleEstimate() {
    const r = request();
    const key = r?.key ?? '';
    if (key === wantKey) return;
    wantKey = key;
    const mine = ++seq;
    clearTimeout(timer);
    if (!r) return;
    timer = setTimeout(async () => {
      try {
        const reply = await ctx.api.estimate(r.args);
        if (mine !== seq) return;
        estimate = { key: r.key, chatId: r.args.chatId, model: r.args.model, reply };
      } catch {
        if (mine !== seq) return;
        estimate = null; // the real counts are shown instead
      }
      renderMeter();
      ctx.renderComposer();
    }, ESTIMATE_WAIT_MS);
  }

  /** Forgets the estimate and asks again (after a summary was saved or removed). */
  function refreshEstimate() {
    wantKey = '';
    estimate = null;
    scheduleEstimate();
  }

  /** Why Send is held back (over 100%, not overridden for this draft), or null. */
  function estimateBlocker() {
    const u = current();
    return overBlocker(u, Boolean(overrideKey) && overrideKey === estimate?.key);
  }

  /** "Send anyway": sends this draft once although it will probably not fit. */
  function sendAnyway() {
    overrideKey = estimate?.key ?? null;
    ctx.renderComposer();
    ctx.send();
  }

  // ---- the banner (built once; only its text and buttons change) ---------------------------

  const ctxBannerText = document.createElement('span');
  const bannerButton = (label, onClick, primary = false) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = `btn btn-small${primary ? ' btn-primary' : ''}`;
    b.textContent = label;
    b.addEventListener('click', onClick);
    return b;
  };
  const ctxBannerSummarise = bannerButton('Summarise older messages…', () => ctx.openCompact(state.current, 'summarise'));
  const ctxBannerSummaryChat = bannerButton('New chat with a summary', () => ctx.openCompact(state.current, 'newChat'));
  const ctxBannerContext = bannerButton('Increase context', () => ctx.openContextSetting());
  const ctxBannerAnyway = bannerButton('Send anyway', () => sendAnyway());
  const ctxBannerNew = bannerButton('New chat', () => ctx.newChat());
  const ctxBannerClose = iconButton('close', 'Hide this message', () => {
    if (state.current?.chat.id) dismissed.add(state.current.chat.id);
    renderMeter();
  });
  const ctxBannerActions = el('span', 'context-banner-actions');
  ctxBannerActions.append(ctxBannerSummarise, ctxBannerSummaryChat, ctxBannerContext, ctxBannerAnyway, ctxBannerNew);
  ctxBannerEl.append(chatIcon('gauge', 'md'), ctxBannerText, ctxBannerActions, ctxBannerClose);

  /** Whether the open chat has whole turns that could be summarised. */
  const canSummarise = () => Boolean(state.current?.chat.id) && !state.current.readOnly
    && Boolean(ctx.compactRange?.(state.current));

  function renderBanner(u) {
    const id = state.current?.chat.id;
    const est = estimateBanner(u);
    const level = est?.level ?? null;
    let text = est?.text ?? null;
    if (u?.canAutoCompact && level === 'over') {
      text = 'This request may exceed the model’s context. Sending will first try to compact older messages.';
    }
    if (!est && !u && id && usage().last) text = bannerText(usage(), isServerId(state.selectedModel)); // LOCAL's 75% banner from real counts
    // "Over" holds the message back, so it cannot be hidden; a warning can.
    const hide = !text || (level !== 'over' && id && dismissed.has(id));
    setHidden(ctxBannerEl, Boolean(hide));
    if (hide) return;
    setText(ctxBannerText, text);
    ctxBannerAnyway.title = sendAnywayTitle(isServerId(state.selectedModel));
    ctxBannerEl.dataset.level = level ?? 'warn';
    const summarise = Boolean(level) && canSummarise();
    setHidden(ctxBannerSummarise, !summarise);
    setHidden(ctxBannerSummaryChat, !summarise);
    setHidden(ctxBannerContext, level !== 'over');
    setHidden(ctxBannerAnyway, level !== 'over' || u?.canAutoCompact || !inputEl.value.trim());
    setHidden(ctxBannerNew, level === 'over' && summarise);
    setHidden(ctxBannerClose, level === 'over');
  }

  // ---- the meter ----------------------------------------------------------------------

  function renderMeter() {
    scheduleEstimate();
    const u = current();
    const real = usage();
    const view = state.current;
    const running = ctx.compactingNow?.(view);
    setHidden(compactButton, !running && (!u?.canCompact || !state.models.reachable || view?.readOnly));
    const compactLabel = running ? 'Stop compacting' : 'Compact now';
    if (compactButton.getAttribute('aria-label') !== compactLabel || !compactButton.firstChild) {
      compactButton.setAttribute('aria-label', compactLabel);
      compactButton.replaceChildren(chatIcon(running ? 'stop' : 'compact'));
    }
    compactButton.disabled = Boolean(!running && (turns.has(view) || ctx.waiting.has(view) || ctx.approvingPlan(view)));
    compactButton.title = compactLabel;
    const show = meterShown(state.current, u, real) || Boolean(view?.chat.id);
    setHidden(meterEl, !show);
    if (show) {
      const level = real.last || !u ? contextLevel(real.last ? real.pct : null) : estimateMeterLevel(u);
      if (meterEl.dataset.level !== level) meterEl.dataset.level = level;
      // Width through the CSSOM is allowed by the page's CSP (no inline style attribute).
      const pct = real.last ? real.pct : u ? Math.round(u.used / u.limit * 100) : null;
      const width = `${Math.min(100, pct ?? 0)}%`;
      if (meterFill.style.width !== width) meterFill.style.width = width;
      setText(meterTextEl, real.last ? meterText(real) : u ? estimateMeterText(u) : '—');
      const label = real.last ? `${lastReplyLabel(real, isServerId(real.last.model))}. ${meterLabel(real)}`
        : u ? estimateLabel(u) : 'Context usage unavailable. Click for details.';
      if (meterEl.getAttribute('aria-label') !== label) meterEl.setAttribute('aria-label', label);
      if (meterEl.title !== label) meterEl.title = label;
    }
    renderBanner(u);
  }

  // ---- the details dialog -------------------------------------------------------------

  function kv(rows) {
    const dl = document.createElement('dl');
    dl.className = 'kv';
    for (const [k, v] of rows) {
      const dt = document.createElement('dt');
      dt.textContent = k;
      const dd = document.createElement('dd');
      dd.textContent = v;
      dl.append(dt, dd);
    }
    return dl;
  }

  function contextDialog() {
    const u = current();
    const real = usage();
    const info = contextDetails(real);
    const view = state.current;
    const dlg = document.createElement('dialog');
    dlg.className = 'dialog context-dialog';
    const box = document.createElement('div');
    box.className = 'dialog-box';
    const head = document.createElement('div');
    head.className = 'context-head';
    const titles = document.createElement('div');
    const h = document.createElement('h2');
    h.textContent = 'Context: how much of this chat the model can take in at once (its working memory)';
    const sub = document.createElement('p');
    sub.className = 'dialog-message';
    sub.textContent = u
      ? 'An estimate of the next request, made before sending. Real counts follow each reply.'
      : 'Real counts, updated after each reply.';
    titles.append(h, sub);
    const close = iconButton('close', 'Close', () => dlg.close());
    head.append(titles, close);

    const big = document.createElement('div');
    big.className = 'context-big';
    big.dataset.level = u ? estimateMeterLevel(u) : contextLevel(real.pct);
    const bar = document.createElement('span');
    bar.className = 'meter-bar wide';
    const fill = document.createElement('span');
    fill.className = 'meter-fill';
    fill.style.width = `${Math.min(100, u ? u.pct : real.pct ?? 0)}%`;
    bar.append(fill);
    const nums = document.createElement('p');
    nums.className = 'context-nums num';
    nums.textContent = !u && !real.last ? '—' : u ? `${estimateHeadline(u)} · estimate` : info.headline;
    big.append(bar, nums);
    box.append(head, big);

    if (u) {
      box.append(kv(estimateRows(u)));
      if (u.summaries.length && view) {
        box.append(el('h3', 'context-h3', 'Summaries sent instead of older messages'));
        const list = el('ul', 'context-summaries');
        for (const s of u.summaries) {
          const li = el('li', 'context-summary');
          li.append(el('span', 'context-summary-text',
            `Messages ${s.firstIndex + 1}–${s.lastIndex + 1} (${s.count} messages, ${s.chars.toLocaleString('en-GB')} characters, by ${s.model || 'unknown model'})`));
          const a = { summary: { ...s, ids: [] }, first: s.firstIndex, last: s.lastIndex };
          const viewBtn = el('button', 'btn btn-small', 'View');
          viewBtn.type = 'button';
          viewBtn.addEventListener('click', () => ctx.summaryView(view, a, s.text));
          const undo = el('button', 'btn btn-small', 'Undo');
          undo.type = 'button';
          undo.disabled = Boolean(view.readOnly || turns.has(view));
          undo.addEventListener('click', () => {
            dlg.close();
            ctx.summaryUndo(view, a);
          });
          li.append(viewBtn, undo);
          list.append(li);
        }
        box.append(list);
      }
      if (real.last) {
        box.append(el('h3', 'context-h3', lastReplyLabel(real, isServerId(real.last.model))));
        box.append(kv(info.rows.slice(0, 3)));
      }
    } else {
      box.append(kv(info.rows));
    }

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
    explain.textContent = 'Every message sends the chat so far to the model again, with a summary in place of the messages it covers '
      + 'and without messages you chose to leave out for another computer. '
      + `${notFittingText(isServerId(state.selectedModel))} `
      + 'To make room, summarise older messages '
      + '(the originals stay in the chat, and removing the summary sends them again), start a new chat, or give the model more context.';
    const actions = document.createElement('div');
    actions.className = 'dialog-actions';
    const closeThen = (fn) => () => {
      dlg.close();
      fn();
    };
    if (view && canSummarise()) {
      const sm = el('button', 'btn', 'Summarise older messages…');
      sm.type = 'button';
      sm.addEventListener('click', closeThen(() => ctx.openCompact(view, 'summarise')));
      const sc = el('button', 'btn', 'New chat with a summary');
      sc.type = 'button';
      sc.addEventListener('click', closeThen(() => ctx.openCompact(view, 'newChat')));
      actions.append(sm, sc);
    }
    const nc = document.createElement('button');
    nc.type = 'button';
    nc.className = 'btn btn-primary';
    nc.textContent = 'Start a new chat';
    nc.addEventListener('click', closeThen(() => ctx.newChat()));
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
  compactButton.addEventListener('click', () => ctx.compactNow(state.current));

  return { renderMeter, scheduleEstimate, refreshEstimate, estimateBlocker, sendAnyway, currentEstimate: current };
}
