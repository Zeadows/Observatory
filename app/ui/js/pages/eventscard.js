// The Monitor's "Recent events" card (S5, review 04 observability item 1): model loads and
// unloads, retries, errors, context overflows, possible truncation, summaries and stopped
// replies from this session (`diag_events`, an in-memory ring buffer; no message content).
// It asks for new events every 3 seconds, only while the Monitor is shown and the window is
// visible. Rows are drawn by sequence number and only added or removed (the live-view rule).

import { el, setText, setHidden } from '../dom.js';
import { filterChoices, eventRows, mergeEvents, emptyText } from './eventsfmt.js';
import { failedTo } from '../errorfmt.js';

export const REFRESH_MS = 3000;

/**
 * Adds the card to the Monitor page, after the "Loaded models" card when there is one.
 * `invoke(cmd, args)` is the bridge. Returns { setActive(bool), refresh(), section }.
 */
export function startEventsCard(invoke, page = document.querySelector('.page[data-page="monitor"]')) {
  const section = el('section', 'events-card');
  section.id = 'recent-events';
  section.setAttribute('aria-labelledby', 'events-title');
  const head = el('div', 'section-head');
  const title = el('h2', 'section-title', 'Recent events');
  title.id = 'events-title';
  const tools = el('div', 'events-tools');
  const filter = el('select', 'set-select events-filter');
  filter.setAttribute('aria-label', 'Show events of this kind');
  const checked = el('span', 'loaded-checked num');
  tools.append(checked, filter);
  head.append(title, tools);
  const box = el('div', 'loaded-box');
  const list = el('ol', 'events-list');
  const empty = el('p', 'loaded-empty');
  const dropped = el('p', 'loaded-empty');
  dropped.hidden = true;
  box.append(list, empty, dropped);
  section.append(head, box);
  // S6b: after the charts (beside them in a wide window; css/app.css "Monitor layout").
  const after = page?.querySelector('.monitor-trend') ?? page?.querySelector('#loaded-models');
  const sources = page?.querySelector('.sources');
  if (after) after.after(section);
  else if (sources) sources.before(section);
  else page?.append(section);

  let events = [];
  let last = 0;
  let droppedCount = 0;
  let active = false;
  let timer = 0;
  let choicesKey = '';
  const rows = new Map(); // seq → li

  function fillFilter() {
    const choices = filterChoices(events);
    const key = choices.map(([v]) => v).join(',');
    if (key === choicesKey) return;
    choicesKey = key;
    const keep = filter.value || 'all';
    filter.replaceChildren(...choices.map(([v, label]) => {
      const o = el('option', null, label);
      o.value = v;
      return o;
    }));
    filter.value = choices.some(([v]) => v === keep) ? keep : 'all';
  }

  function render() {
    fillFilter();
    const shown = eventRows(events, filter.value || 'all');
    const want = new Set(shown.map((r) => r.seq));
    for (const [seq, li] of rows) {
      if (!want.has(seq)) {
        li.remove();
        rows.delete(seq);
      }
    }
    shown.forEach((r, i) => {
      let li = rows.get(r.seq);
      if (!li) {
        li = el('li', `events-row tone-${r.tone}`);
        li.dataset.kind = r.kind;
        const dot = el('span', 'dot');
        dot.setAttribute('aria-hidden', 'true');
        li.append(dot, el('span', 'events-time num', r.time), el('span', 'events-kind', r.label), el('span', 'events-text', r.text));
        rows.set(r.seq, li);
      }
      if (list.children[i] !== li) list.insertBefore(li, list.children[i] ?? null);
    });
    setHidden(empty, shown.length > 0);
    if (!shown.length) setText(empty, emptyText(filter.value || 'all', events.length));
    setHidden(dropped, droppedCount === 0);
    if (droppedCount) setText(dropped, `${droppedCount.toLocaleString('en-GB')} older events were dropped (only the newest are kept).`);
  }

  async function refresh() {
    try {
      const got = await invoke('diag_events', last ? { since: last } : {});
      const fresh = Array.isArray(got?.events) ? got.events : [];
      events = mergeEvents(events, fresh, got?.capacity ?? 500);
      if (events.length) last = events.at(-1).seq;
      droppedCount = typeof got?.dropped === 'number' ? got.dropped : droppedCount;
      setText(checked, `Checked ${new Date().toLocaleTimeString('en-GB')} · this session only`);
    } catch (err) {
      setText(checked, `${failedTo('read the events', err)} Trying again in 3 s.`);
    }
    render();
  }

  filter.addEventListener('change', render);

  const visible = () => active && !document.hidden;
  function schedule() {
    clearInterval(timer);
    timer = 0;
    if (!visible()) return;
    refresh();
    timer = setInterval(() => { if (visible()) refresh(); }, REFRESH_MS);
  }
  document.addEventListener('visibilitychange', schedule);
  render();

  return {
    section,
    refresh,
    setActive(on) {
      if (active === on) return;
      active = on;
      schedule();
    },
  };
}
