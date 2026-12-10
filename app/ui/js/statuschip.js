// S12a: the one status chip in the top bar and the small Local AI panel it opens. The chip shows
// Local AI's state (statuschipfmt.js) and, while it runs, what Ollama has loaded; clicking it
// opens a non-modal panel under it with the On/Off switch, the reason, what is loaded and
// installed, and links to the setup, Settings › Local AI and the Monitor. Everything goes
// through the existing Local AI control (localai.js), which still announces each change
// (announce.js) exactly as before; the chip itself is not a live region.
//
// Escape or a click outside closes the panel and gives the focus back to the chip.

import { statusChipView, statusPanelLines } from './statuschipfmt.js';
import { localAiView } from './setup/setupfmt.js';
import { statusOf, onStatus } from './shell.js';
import { el, setText, setHidden } from './dom.js';

/**
 * Mounts the chip (`#status-chip`) and its panel (`#status-panel`). `localAi` is createLocalAi's
 * control, `loaded` the shared loaded-models source (pages/loadedsource.js), `openSetup(step)`,
 * `openSettings()` and `openMonitor()` the links. Returns { close() }.
 */
export function mountStatusChip(chip, panel, { localAi, loaded = null, openSetup, openSettings, openMonitor }) {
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
  panel.replaceChildren(head, detail, loadedLine, modelsLine, action, links);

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
    setText(loadedLine, lines.loadedText);
    setHidden(loadedLine, !lines.loadedText);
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
