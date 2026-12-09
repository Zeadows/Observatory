// App shell: side rail, hash routing, topbar title/badge and the Ctrl+K command palette.
// Pages register with `registerPage(id, { setActive })`; the shell shows one at a time.

import { STATUS_LABEL, railAreas, ROADMAP, pageById, parseRoute, paletteItems } from './areas.js';
import { svgIcon } from './icons.js';
import { highlight } from './pages/roadmap.js';
import { announce } from './announce.js';

const handlers = new Map();
let current = null;
let actions = [];
const afterNavigate = new Map(); // route -> one-shot callback (e.g. highlight a roadmap row)

export function registerPage(id, handler) {
  handlers.set(id, handler);
  if (id === current) handler.setActive?.(true);
}

export function addActions(list) {
  actions = actions.concat(list);
}

let chatSource = () => [];
/** Where the palette gets chats to find by title (the Chat page's newest chats). */
export function setChatSource(fn) {
  chatSource = fn;
}

// ---- Topbar status: each page says what its own dot means ---------------------------------
// Monitor shows telemetry freshness, Chat shows Ollama; Settings and the Roadmap have no live
// source, so they show nothing rather than a green dot that would read as "connected".
const statuses = new Map(); // page id → { state, text, title? }

/**
 * Sets the topbar status for `pageId` ({ state, text, title } or null). Writes only changes.
 * The status is not a live region (the Monitor's "Updated 0.3 s ago" changes every second);
 * screen readers hear it only when its state changes, say fresh → stale (S6b, review 05 S4).
 */
export function setStatus(pageId, status) {
  const before = statuses.get(pageId)?.state ?? null;
  statuses.set(pageId, status);
  if (pageId === current) {
    renderStatus();
    if (status && before && before !== 'none' && status.state !== before) announce(status.text, { key: `status:${pageId}` });
  }
}

function renderStatus() {
  const box = document.querySelector('#status');
  const s = statuses.get(current) ?? null;
  if (box.hidden !== !s) box.hidden = !s;
  if (!s) return;
  if (box.dataset.state !== s.state) box.dataset.state = s.state;
  const text = document.querySelector('#status-text');
  if (text.textContent !== s.text) text.textContent = s.text;
  const title = s.title ?? '';
  if (box.title !== title) box.title = title;
}

export function navigate(id, then) {
  if (then) afterNavigate.set(id, then);
  const hash = `#/${id}`;
  if (location.hash === hash) show(id);
  else location.hash = hash;
}

function railButton(area) {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'rail-item';
  button.dataset.route = area.id;
  button.title = area.title;
  button.setAttribute('aria-label', area.title);
  button.append(svgIcon(area.icon));
  button.addEventListener('click', () => navigate(area.id));
  return button;
}

function show(id) {
  const page = pageById(id);
  if (current !== page.id) {
    if (current) handlers.get(current)?.setActive?.(false);
    current = page.id;
    // Only the pages: `.content` carries data-page too (below), and must never be hidden.
    for (const el of document.querySelectorAll('.page[data-page]')) el.hidden = el.dataset.page !== page.id;
    for (const el of document.querySelectorAll('.rail-item')) {
      if (el.dataset.route === page.id) el.setAttribute('aria-current', 'page');
      else el.removeAttribute('aria-current');
    }
    document.querySelector('#page-title').textContent = page.title;
    const badge = document.querySelector('#page-badge');
    badge.className = `badge ${page.status}`;
    badge.textContent = STATUS_LABEL[page.status] ?? page.status;
    // The Roadmap is a reference view, not a feature, so it carries no status badge.
    badge.hidden = page.id === ROADMAP.id;
    document.title = `${page.title} · Observatory`;
    const content = document.querySelector('.content');
    content.dataset.page = page.id; // full-bleed layouts (Chat) key their CSS on this
    content.scrollTop = 0;
    renderStatus();
    handlers.get(page.id)?.setActive?.(true);
  }
  const then = afterNavigate.get(page.id);
  afterNavigate.delete(page.id);
  if (then) requestAnimationFrame(then);
}

// ---- Command palette -------------------------------------------------------------------

function setupPalette() {
  const dialog = document.querySelector('#palette');
  const input = document.querySelector('#palette-input');
  const list = document.querySelector('#palette-list');
  let items = [];
  let selected = 0;

  function render() {
    items = paletteItems(input.value, actions, input.value.trim() ? chatSource() : []);
    selected = Math.min(selected, Math.max(0, items.length - 1));
    if (!items.length) {
      const empty = document.createElement('li');
      empty.className = 'palette-empty';
      empty.textContent = 'Nothing matches';
      list.replaceChildren(empty);
      input.removeAttribute('aria-activedescendant');
      return;
    }
    list.replaceChildren(...items.map((item, i) => {
      const li = document.createElement('li');
      li.id = `palette-item-${i}`;
      li.setAttribute('role', 'option');
      li.setAttribute('aria-selected', String(i === selected));
      li.className = `palette-item ${item.kind}`;
      const icon = document.createElement('span');
      icon.className = 'palette-icon';
      icon.append(svgIcon(item.icon ?? []));
      const text = document.createElement('span');
      text.className = 'palette-text';
      const label = document.createElement('span');
      label.className = 'palette-label';
      label.textContent = item.label;
      const hint = document.createElement('span');
      hint.className = 'palette-hint';
      hint.textContent = item.hint ?? '';
      text.append(label, hint);
      // The shortcut, right-aligned as key caps ("Ctrl+Shift+O" → Ctrl Shift O).
      const keys = document.createElement('span');
      keys.className = 'palette-keys';
      if (item.keys) {
        keys.setAttribute('aria-label', `Shortcut ${item.keys}`);
        for (const k of item.keys.split('+')) {
          const kbd = document.createElement('kbd');
          kbd.textContent = k;
          keys.append(kbd);
        }
      }
      li.append(icon, text, keys);
      li.addEventListener('mousemove', () => select(i));
      li.addEventListener('click', () => run(i));
      return li;
    }));
    input.setAttribute('aria-activedescendant', `palette-item-${selected}`);
  }

  function select(i) {
    if (i === selected || !items.length) return;
    list.children[selected]?.setAttribute('aria-selected', 'false');
    selected = (i + items.length) % items.length;
    const li = list.children[selected];
    li.setAttribute('aria-selected', 'true');
    li.scrollIntoView({ block: 'nearest' });
    input.setAttribute('aria-activedescendant', li.id);
  }

  function run(i) {
    const item = items[i];
    if (!item) return;
    dialog.close();
    if (item.kind === 'action' || item.kind === 'chat') {
      // Page actions open their page first; app-wide ones (the theme) just run.
      if (item.route) navigate(item.route, item.run);
      else item.run?.();
    } else if (item.kind === 'planned') {
      const id = item.id.slice('planned:'.length);
      navigate('roadmap', () => highlight(id));
    } else {
      navigate(item.route);
    }
  }

  function open() {
    if (dialog.open) return;
    input.value = '';
    selected = 0;
    render();
    dialog.showModal();
    input.focus();
  }

  input.addEventListener('input', () => { selected = 0; render(); });
  input.addEventListener('keydown', (event) => {
    if (event.key === 'ArrowDown') { event.preventDefault(); select(selected + 1); }
    else if (event.key === 'ArrowUp') { event.preventDefault(); select(selected - 1); }
    else if (event.key === 'Enter') { event.preventDefault(); run(selected); }
  });
  // Clicking the dimmed backdrop (the dialog element itself, outside the box) closes it.
  dialog.addEventListener('click', (event) => { if (event.target === dialog) dialog.close(); });
  document.querySelector('#palette-open').addEventListener('click', open);
  document.addEventListener('keydown', (event) => {
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k') {
      event.preventDefault();
      if (dialog.open) dialog.close(); else open();
    }
  });
}

export function startShell() {
  // Until the Monitor starts, its status says so (the page starts after the settings load).
  if (!statuses.has('monitor')) statuses.set('monitor', { state: 'none', text: 'Waiting for the first measurement' });
  document.querySelector('#rail-areas').replaceChildren(...railAreas().map(railButton));
  document.querySelector('#rail-bottom').replaceChildren(railButton(ROADMAP));
  setupPalette();
  window.addEventListener('hashchange', () => show(parseRoute(location.hash)));
  show(parseRoute(location.hash));
}
