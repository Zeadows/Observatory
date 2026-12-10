// The Monitor's "Loaded models" card: what Ollama holds in memory now, how much of it sits on
// the graphics card, when it unloads by itself, and an Unload button (with a confirmation).
// It asks Ollama (`models_loaded`, which only reads /api/ps) every 5 seconds, and only while
// the Monitor is shown and the window is visible. The rows are built once per model and only
// their text changes after that (the live-view rule). S10: the asking is shared with the
// Monitor strip (pages/loadedsource.js), and the pop-out Monitor shows the card without Unload
// (`readOnly`; that window may not unload anything).

import { el, setText } from '../dom.js';
import { button } from '../settings/ui.js';
import { confirmDialog, toast } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';
import { untilUnloadText, vramText, loadedErrorText } from './loadedfmt.js';
import { createLoadedSource } from './loadedsource.js';

const UNLOAD_MESSAGE = 'This frees its memory now. Ollama is shared, so another app using this same model will have to '
  + 'load it again (a few seconds). Ollama itself keeps running, and other models are not touched.';

/**
 * Adds the card to the Monitor page (right after "Now"). `api` is settingsApi
 * (loaded, unload). `source` is the shared loaded-models source (one is made when none is
 * given); `readOnly` leaves out Unload. Returns { setActive(bool), refresh(), section }.
 */
export function startLoadedCard(api, page = document.querySelector('.page[data-page="monitor"]'), {
  source = createLoadedSource(() => api.loaded()), readOnly = false,
} = {}) {
  const section = el('section', 'loaded-card');
  section.id = 'loaded-models';
  section.setAttribute('aria-labelledby', 'loaded-title');
  const head = el('div', 'section-head');
  const title = el('h2', 'section-title', 'Loaded models');
  title.id = 'loaded-title';
  const checked = el('span', 'loaded-checked num');
  head.append(title, checked);
  const box = el('div', 'loaded-box');
  const list = el('div', 'loaded-list');
  const empty = el('p', 'loaded-empty');
  empty.hidden = true;
  box.append(list, empty);
  section.append(head, box);
  // S6b (review 05 M1): at the top, right after "Now", so it is visible without scrolling.
  const now = page?.querySelector('.monitor-now');
  const sources = page?.querySelector('.sources');
  if (now) now.after(section);
  else if (sources) sources.before(section);
  else page?.append(section);

  const rows = new Map(); // name → { row, vram, until, ctx, unload }
  let models = [];
  let active = false;
  const busy = new Set(); // names being unloaded

  function makeRow(name) {
    const r = el('div', 'loaded-row');
    const dot = el('span', 'dot dot-on');
    dot.setAttribute('aria-hidden', 'true');
    const body = el('div', 'loaded-body');
    const nameEl = el('div', 'loaded-name', name);
    nameEl.title = name;
    const facts = el('div', 'loaded-facts');
    const vram = el('span', 'num');
    const until = el('span', 'num');
    const ctx = el('span', 'num');
    facts.append(vram, until, ctx);
    body.append(nameEl, facts);
    r.append(dot, body);
    let unload = null;
    if (!readOnly) {
      unload = button('Unload');
      unload.addEventListener('click', () => unloadModel(name));
      r.append(unload);
    }
    return { row: r, vram, until, ctx, unload };
  }

  function render(now = Date.now()) {
    const names = new Set(models.map((m) => m.name));
    for (const [name, r] of rows) {
      if (!names.has(name)) {
        r.row.remove();
        rows.delete(name);
      }
    }
    models.forEach((m, i) => {
      let r = rows.get(m.name);
      if (!r) {
        r = makeRow(m.name);
        rows.set(m.name, r);
      }
      if (list.children[i] !== r.row) list.insertBefore(r.row, list.children[i] ?? null);
      setText(r.vram, vramText(m));
      setText(r.until, untilUnloadText(m.expiresAt, now));
      setText(r.ctx, m.contextLength ? `context ${Number(m.contextLength).toLocaleString('en-GB')}` : '');
      r.ctx.hidden = !m.contextLength;
      if (!r.unload) return;
      const unloading = busy.has(m.name);
      if (r.unload.disabled !== unloading) r.unload.disabled = unloading;
      setText(r.unload, unloading ? 'Unloading…' : 'Unload');
    });
  }

  function showEmpty(text, kind = 'info') {
    empty.hidden = !text;
    if (text) setText(empty, text);
    const cls = `loaded-empty${kind === 'error' ? ' is-error' : ''}`;
    if (empty.className !== cls) empty.className = cls;
  }

  function show(s) {
    models = s.error ? [] : s.models;
    render();
    if (s.error) showEmpty(loadedErrorText(s.error), 'error');
    else showEmpty(models.length ? '' : 'No models are loaded. Ollama loads one when it is sent a message.');
    setText(checked, `Checked ${new Date(s.at ?? Date.now()).toLocaleTimeString('en-GB')} · every 5 s while shown`);
  }
  source.subscribe(show);
  const refresh = () => source.refresh();

  async function unloadModel(name) {
    const ok = await confirmDialog({ title: `Unload ${name}?`, message: UNLOAD_MESSAGE, confirmLabel: 'Unload' });
    if (!ok) return;
    busy.add(name);
    render();
    try {
      await api.unload(name);
      toast(`${name} unloaded.`);
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
    busy.delete(name);
    await refresh();
  }

  return {
    section,
    refresh,
    setActive(on) {
      if (active === on) return;
      active = on;
      source.want('monitor-card', on); // asks at once when shown, then every 5 s
    },
  };
}
