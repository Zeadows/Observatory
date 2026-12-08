// The Chat page's context meter (pages/chat.js is the coordinator): LOCAL's meter in the
// header, its 75 % "start a new chat" banner (built once, only its text changes) and the
// details dialog behind a click.

import { contextUsage, contextLevel, meterText, meterLabel, bannerText, contextDetails, growthRows } from './context.js';
import { chatIcon, iconButton } from './view.js';
import { setHidden } from '../dom.js';

export function startMeter(ctx) {
  const { meterEl, meterFill, meterTextEl, ctxBannerEl } = ctx.dom;
  const { state, details } = ctx;

  const dismissed = new Set(); // chat ids whose context banner was closed (this session)

  /** The messages the meter counts: stored ones only (not the optimistic question). */
  const countedMessages = () => (state.current?.chat.messages ?? []).filter((m) => !m.pending);

  function usage() {
    const fallback = state.selectedModel ? details.get(state.selectedModel)?.configuredContext ?? null : null;
    return contextUsage(countedMessages(), fallback);
  }

  // The banner is built once; only its text changes.
  const ctxBannerText = document.createElement('span');
  const ctxBannerNew = document.createElement('button');
  ctxBannerNew.type = 'button';
  ctxBannerNew.className = 'btn btn-small';
  ctxBannerNew.textContent = 'New chat';
  ctxBannerNew.addEventListener('click', () => ctx.newChat());
  const ctxBannerClose = iconButton('close', 'Hide this message', () => {
    if (state.current?.chat.id) dismissed.add(state.current.chat.id);
    renderMeter();
  });
  ctxBannerEl.append(chatIcon('gauge', 'md'), ctxBannerText, ctxBannerNew, ctxBannerClose);

  /** LOCAL's context meter (top right) and its 75 % banner. */
  function renderMeter() {
    const u = usage();
    const show = Boolean(state.current) && (Boolean(u.last) || Boolean(u.limit));
    setHidden(meterEl, !show);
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
    const id = state.current?.chat.id;
    const banner = id && !dismissed.has(id) ? bannerText(u) : null;
    setHidden(ctxBannerEl, !banner);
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
      ctx.newChat();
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

  return { renderMeter };
}
