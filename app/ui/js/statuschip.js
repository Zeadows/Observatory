// S12a: the one status chip in the top bar and the small Local AI panel it opens. The chip shows
// Local AI's state (statuschipfmt.js) and, while it runs, what Ollama has loaded; clicking it
// opens a non-modal panel under it with the On/Off switch, the reason, what is loaded and
// installed, and links to the setup, Settings › Local AI and the Monitor. Each loaded model
// says when it unloads and has an Unload button (the Models page's command), with "Unload all"
// for several. Everything else goes
// through the existing Local AI control (localai.js), which still announces each change
// (announce.js) exactly as before; the chip itself is not a live region.
//
// Escape or a click outside closes the panel and gives the focus back to the chip.

import { statusChipView, statusPanelLines, unloadedText } from './statuschipfmt.js';
import { toast } from './chat/dialog.js';
import { errorText } from './chat/chatfmt.js';
import { localAiView } from './setup/setupfmt.js';
import { statusOf, onStatus } from './shell.js';
import { el, setText, setHidden } from './dom.js';

/**
 * Mounts the chip (`#status-chip`) and its panel (`#status-panel`). `localAi` is createLocalAi's
 * control, `loaded` the shared loaded-models source (pages/loadedsource.js), `openSetup(step)`,
 * `openSettings()` and `openMonitor()` the links, `unload(name)` the Models page's Unload.
 * Returns { close() }.
 */
export function mountStatusChip(chip, panel, { localAi, loaded = null, unload, openSetup, openSettings, openMonitor }) {
  const stateEl = chip.querySelector('.status-chip-state');
  const hintEl = chip.querySelector('.status-chip-hint');
  let loadedState = loaded?.state ?? null;

  // ---- the panel ----
  const head = el('div', 'status-panel-head');
  const title = el('h2', 'status-panel-title', 'Local AI');
  title.id = 'status-panel-title';
  // The On/Off switch: a real switch for on and off; Set up or Retry when that is what helps.
  const switchLabel = el('label', 'switch status-panel-switch');
  const input = el('input');
  input.type = 'checkbox';
  input.setAttribute('role', 'switch');
  input.setAttribute('aria-label', 'Local AI on');
  switchLabel.append(input, el('span', 'switch-slider'));
  head.append(title, switchLabel);
  const detail = el('p', 'status-panel-detail');
  const loadedLine = el('p', 'status-panel-line');
  const loadedList = el('ul', 'status-panel-models');
  loadedList.setAttribute('aria-label', 'Loaded models');
  const unloadAll = el('button', 'btn btn-small status-panel-action', 'Unload all');
  unloadAll.type = 'button';
  const rows = new Map(); // name → { node, until, button }
  const unloading = new Set();
  const modelsLine = el('p', 'status-panel-line');
  const action = el('button', 'btn btn-small btn-primary status-panel-action');
  action.type = 'button';
  const links = el('div', 'status-panel-links');
  const link = (text, fn) => {
    const b = el('button', 'btn-link status-panel-link', text);
    b.type = 'button';
    b.addEventListener('click', () => {
      close({ focus: false });
      fn();
    });
    links.append(b);
    return b;
  };
  link('Local AI settings', openSettings);
  link('Run setup', () => openSetup('welcome'));
  link('Open Monitor', openMonitor);
  panel.replaceChildren(head, detail, loadedLine, loadedList, unloadAll, modelsLine, action, links);
  unloadAll.addEventListener('click', () => unloadModels([...rows.keys()]));

  // Ollama itself waits for a model that is answering, so a reply is never cut off.
  async function unloadModels(names) {
    const wanted = names.filter((name) => !unloading.has(name));
    if (!wanted.length) return;
    wanted.forEach((name) => unloading.add(name));
    render();
    const done = [];
    for (const name of wanted) {
      try {
        await unload(name);
        done.push(name);
      } catch (err) {
        toast(errorText(err), { kind: 'error' });
      }
    }
    const now = await loaded.refresh();
    wanted.forEach((name) => unloading.delete(name));
    if (done.length) {
      const listed = new Set((now?.models ?? []).map((m) => m.name));
      toast(unloadedText(done, done.filter((name) => listed.has(name))));
    }
    render();
  }

  function makeRow(name) {
    const node = el('li', 'status-panel-model');
    const text = el('div', 'status-panel-model-text');
    const title = el('span', 'status-panel-model-name', name);
    title.title = name;
    const until = el('span', 'status-panel-model-until num');
    text.append(title, until);
    const button = el('button', 'btn btn-small', 'Unload');
    button.type = 'button';
    button.setAttribute('aria-label', `Unload ${name}`);
    button.addEventListener('click', () => unloadModels([name]));
    node.append(text, button);
    return { node, until, button };
  }

  // Rows are built once per model and only their text changes, so the focus stays put.
  function renderModels(list) {
    const names = new Set(list.map((m) => m.name));
    let lostFocus = false;
    for (const [name, row] of rows) {
      if (names.has(name)) continue;
      lostFocus ||= row.node.contains(document.activeElement);
      row.node.remove();
      rows.delete(name);
    }
    list.forEach((model, i) => {
      let row = rows.get(model.name);
      if (!row) {
        row = makeRow(model.name);
        rows.set(model.name, row);
      }
      if (loadedList.children[i] !== row.node) loadedList.insertBefore(row.node, loadedList.children[i] ?? null);
      setText(row.until, model.until);
      const busy = unloading.has(model.name);
      // aria-disabled keeps the focus on the button while it works.
      row.button.setAttribute('aria-disabled', String(busy));
      setText(row.button, busy ? 'Unloading…' : 'Unload');
    });
    setHidden(loadedList, !list.length);
    setHidden(unloadAll, list.length < 2);
    unloadAll.setAttribute('aria-disabled', String(list.some((m) => unloading.has(m.name))));
    if (lostFocus && !panel.hidden) (rows.values().next().value?.button ?? chip).focus();
  }

  input.addEventListener('change', () => {
    if (input.checked) localAi.start();
    else localAi.stop();
    // The switch follows the control's answer (render below), not the click.
    render();
  });
  action.addEventListener('click', () => localAi.act());

  function render() {
    const s = localAi.status;
    const chipView = statusChipView(s, loadedState);
    setHidden(chip, !chipView);
    if (!chipView) return;
    chip.dataset.state = chipView.state;
    chip.dataset.dot = chipView.dot;
    setText(stateEl, chipView.label);
    setText(hintEl, chipView.hint);
    setHidden(hintEl, !chipView.hint);
    if (chip.getAttribute('aria-label') !== chipView.name) chip.setAttribute('aria-label', chipView.name);
    if (chip.title !== chipView.title) chip.title = chipView.title;
    // The panel.
    const lines = statusPanelLines(s, loadedState, statusOf('chat'));
    setText(title, lines.heading);
    setText(detail, lines.detail);
    setText(loadedLine, lines.rows.length ? 'Loaded now' : lines.loadedText);
    setHidden(loadedLine, !lines.loadedText);
    renderModels(lines.rows);
    setText(modelsLine, lines.modelsText);
    setHidden(modelsLine, !lines.modelsText);
    const v = localAiView(s);
    const busy = v.busy;
    // On and Off with the switch; "Set up" (not installed) and "Retry" (failed) as a button.
    const switchable = s?.state === 'on' || s?.state === 'off' || busy;
    setHidden(switchLabel, !switchable);
    input.checked = s?.state === 'on' || s?.state === 'starting';
    input.disabled = busy;
    setHidden(action, switchable);
    if (!switchable) setText(action, v.actionLabel);
    // Only ask Ollama what is loaded while it runs (one shared poll with the Monitor).
    loaded?.want('status-chip', s?.state === 'on');
  }

  // ---- open and close ----
  function open() {
    if (!panel.hidden) return;
    render();
    // Ask at once, so the panel never opens on an old answer.
    if (localAi.status?.state === 'on') loaded?.refresh();
    panel.hidden = false;
    chip.setAttribute('aria-expanded', 'true');
    place();
    (switchLabel.hidden ? action : input).focus();
  }

  function close({ focus = true } = {}) {
    if (panel.hidden) return;
    panel.hidden = true;
    chip.setAttribute('aria-expanded', 'false');
    if (focus) chip.focus();
  }

  /** Under the chip, kept inside the window. */
  function place() {
    const r = chip.getBoundingClientRect();
    const width = panel.offsetWidth || 320;
    const left = Math.max(8, Math.min(r.left, window.innerWidth - width - 8));
    panel.style.left = `${Math.round(left)}px`;
    panel.style.top = `${Math.round(r.bottom + 6)}px`;
  }

  chip.addEventListener('click', () => (panel.hidden ? open() : close()));
  panel.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      close();
    }
  });
  document.addEventListener('pointerdown', (e) => {
    if (!panel.hidden && !panel.contains(e.target) && !chip.contains(e.target)) close({ focus: false });
  });
  window.addEventListener('resize', () => { if (!panel.hidden) place(); });

  localAi.onChange(render);
  loaded?.subscribe((st) => {
    loadedState = st;
    render();
  });
  onStatus((page) => { if (page === 'chat' && !panel.hidden) render(); });
  render();
  return { close, open };
}
