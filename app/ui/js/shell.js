// App shell: the sidebar's page links (S12a; it was an icon rail), hash routing, the top bar's
// title and badge, and the Ctrl+K command palette. Pages register with
// `registerPage(id, { setActive })`; the shell shows one at a time.

import { STATUS_LABEL, railAreas, ROADMAP, pageById, parseRoute, paletteItems, badgeShown } from './areas.js';
import { svgIcon } from './icons.js';
import { highlight } from './pages/roadmap.js';
import { announce } from './announce.js';
import { startSidebar } from './sidebar.js';
import { holdsUnsaved, settleUnsaved } from './leaveguard.js';

const handlers = new Map();
let current = null;
let showLabs = true;
let showWorkflows = true;

/** `workflows`: whether Labs shows its Workflows page. */
export function setLabsVisible(visible, workflows = true) {
  if (showLabs === visible && showWorkflows === workflows) return;
  showLabs = visible;
  showWorkflows = workflows;
  const link = document.querySelector('.side-link[data-route="labs"]');
  if (link) link.hidden = !visible;
  if (!visible && (current === 'labs' || current === 'workflows')) navigate('monitor');
  else if (!workflows && current === 'workflows') navigate('labs');
}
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
export function currentPage() {
  return current;
}

export function runAction(id) {
  const action = actions.find((item) => item.id === id);
  if (action?.route) navigate(action.route, action.run);
  else action?.run?.();
}

export function setChatSource(fn) {
  chatSource = fn;
}

// ---- Page status: each page says what its own dot means ----------------------------------
// Monitor shows telemetry freshness, Chat shows Ollama; Settings and the Roadmap have no live
// source. S12a: the top bar shows only the one status chip (Local AI, js/statuschip.js), so the
// Monitor's freshness is drawn beside its "Now" heading and Chat's Ollama status is not drawn
// (the chip and its panel say it); both are still announced on a change, as before.
const statuses = new Map(); // page id → { state, text, title? }

/**
 * Sets the topbar status for `pageId` ({ state, text, title } or null). Writes only changes.
 * The status is not a live region (the Monitor's stale age changes every second);
 * screen readers hear it only when its state changes, say fresh → stale (S6b, review 05 S4).
 */
export function setStatus(pageId, status) {
  const before = statuses.get(pageId)?.state ?? null;
  statuses.set(pageId, status);
  if (pageId === 'monitor') renderStatus();
  for (const fn of statusListeners) fn(pageId, status);
  if (pageId === current) {
    if (status && before && before !== 'none' && status.state !== before) announce(status.text, { key: `status:${pageId}` });
  }
}

const statusListeners = new Set();
/** Calls `fn(pageId, status)` whenever a page sets its status. */
export function onStatus(fn) {
  statusListeners.add(fn);
}

/** The status a page set last (the status chip's panel reads Chat's). */
export function statusOf(pageId) {
  return statuses.get(pageId) ?? null;
}

function renderStatus() {
  const box = document.querySelector('#status');
  if (!box) return;
  const s = statuses.get('monitor') ?? null;
  if (box.hidden !== !s) box.hidden = !s;
  if (!s) return;
  if (box.dataset.state !== s.state) box.dataset.state = s.state;
  const text = document.querySelector('#status-text');
  if (text.textContent !== s.text) text.textContent = s.text;
  const title = s.title ?? '';
  if (box.title !== title) box.title = title;
}

export function navigate(id, then) {
  if ((id === 'labs' || id === 'workflows') && !showLabs) return;
  if (id === 'workflows' && !showWorkflows) return;
  if (then) afterNavigate.set(id, then);
  const hash = `#/${id}`;
  if (location.hash === hash) show(id);
  else location.hash = hash;
}

/** A page link in the sidebar: its icon and name (the name hides when the sidebar is folded). */
function sideLink(area) {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'side-item side-link';
  button.dataset.route = area.id;
  button.title = area.title;
  button.setAttribute('aria-label', area.title); // the text is hidden when the sidebar is folded
  button.append(svgIcon(area.icon));
  const text = document.createElement('span');
  text.className = 'side-item-text';
  text.textContent = area.title;
  button.append(text);
  button.addEventListener('click', () => navigate(area.id));
  return button;
}

/**
 * Polish C: stays on a page with unsaved text and asks. The switch happens only once the text
 * is saved or discarded; the address goes back to the page that is still shown.
 */
function hold(target) {
  const then = afterNavigate.get(target);
  afterNavigate.delete(target);
  history.replaceState(history.state, '', `#/${current}`);
  settleUnsaved(current).then((leave) => { if (leave) navigate(target, then); });
}

function show(id) {
  const page = pageById(id);
  if (current && current !== page.id && holdsUnsaved(current)) {
    hold(page.id);
    return;
  }
  if (current !== page.id) {
    if (current) handlers.get(current)?.setActive?.(false);
    current = page.id;
    // Only the pages: `.content` carries data-page too (below), and must never be hidden.
    for (const el of document.querySelectorAll('.page[data-page]')) el.hidden = el.dataset.page !== page.id;
    for (const el of document.querySelectorAll('.side-link')) {
      if (el.dataset.route === (page.parent ?? page.id)) el.setAttribute('aria-current', 'page');
      else el.removeAttribute('aria-current');
    }
    document.querySelector('#page-title').textContent = page.title;
    const badge = document.querySelector('#page-badge');
    badge.className = `badge ${page.status}`;
    badge.textContent = STATUS_LABEL[page.status] ?? page.status;
    // S12a: a quieter top bar: only a page still marked experimental carries a badge, and not
    // Chat (the Roadmap still lists Chat as experimental). See areas.js badgeShown.
    badge.hidden = !badgeShown(page);
    document.title = `${page.title} · Observatory`;
    document.querySelector('.shell')?.setAttribute('data-page', page.id);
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
    items = paletteItems(input.value, actions, input.value.trim() ? chatSource() : [], showLabs, showWorkflows);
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
    if (item.kind === 'action') {
      runAction(item.id);
    } else if (item.kind === 'chat') {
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

let sidebar = null;
/** The sidebar's fold (sidebar.js), once the shell has started. */
export function sidebarControl() {
  return sidebar;
}

export function startShell() {
  // Until the Monitor starts, its status says so (the page starts after the settings load).
  if (!statuses.has('monitor')) statuses.set('monitor', { state: 'none', text: 'Waiting for the first measurement' });
  // S12a: the pages at the top of the sidebar; the Roadmap and Settings at the bottom.
  const areas = railAreas();
  document.querySelector('#rail-areas').replaceChildren(...areas.filter((a) => a.id !== 'settings').map(sideLink));
  document.querySelector('#rail-bottom').replaceChildren(sideLink(ROADMAP), ...areas.filter((a) => a.id === 'settings').map(sideLink));
  sidebar = startSidebar({
    onSearch: () => {
      const input = document.querySelector('#chat-search');
      input?.focus();
      input?.select();
    },
  });
  setupPalette();
  window.addEventListener('hashchange', () => show(parseRoute(location.hash, showLabs, showWorkflows)));
  show(parseRoute(location.hash, showLabs));
}
