// The anchored dropdown list shared by the message box's pickers (model, effort, permission).
// It opens beside its chip (below, or above when there is no room), marks the current choice,
// and closes on a pick, Esc, an outside click or when focus leaves it.
//
// Keyboard: without a search box, focus moves along the options (arrows, Home, End, Enter or
// Space, and each option's number key). With one, focus stays in the box and the arrows move the
// highlighted option (aria-activedescendant). Esc closes and returns focus to the chip.
//
// Only one popover is open at a time. It draws and reports; every choice goes to `onPick`.

import { el, setText, setHidden } from './dom.js';

const MARGIN = 8;
const GAP = 6;
const MAX_HEIGHT = 440;

let openOne = null;
let serial = 0;

/** Where to put a popover of `size` beside `anchor` in a window of `view`: below when it fits
 *  or there is more room there, else above. Returns { left, top | bottom, maxHeight }. Pure. */
export function placePopover(anchor, size, view) {
  const below = view.height - anchor.bottom - GAP - MARGIN;
  const above = anchor.top - GAP - MARGIN;
  const wanted = Math.min(size.height, MAX_HEIGHT);
  const down = wanted <= below || below >= above;
  const maxHeight = Math.max(0, Math.min(MAX_HEIGHT, down ? below : above));
  const left = Math.max(MARGIN, Math.min(anchor.left, view.width - size.width - MARGIN));
  return down
    ? { left, top: anchor.bottom + GAP, maxHeight }
    : { left, bottom: view.height - anchor.top + GAP, maxHeight };
}

/**
 * Opens a list beside `anchor`. Options:
 *   label      accessible name of the list
 *   heading    visible title (optional)     note  one line under it (optional)
 *   groups     [{ label?, options: [{ id, main, sub?, tail?, lead?, key?, title?, name?,
 *                search?, selected?, tone?, action? }] }]. `main`/`sub`/`tail`/`lead` are text or nodes;
 *              `action` is { label, node, on?, run() }: a mouse button on the row (the same thing
 *              is offered to the keyboard in the footer); `on` keeps it visible.
 *   search     { label, placeholder, empty } to filter while typing, else null. With
 *              `rank(option, query)` (lower is better, null: no match) the groups give way to
 *              one list, the best match first
 *   footer     (activeOption) => [nodes], redrawn as the highlight moves (optional)
 *   multiple   several options can be on at once (the caller redraws with `update`)
 *   onPick     (id, picker) => void; the caller closes the list when the choice is taken
 *   onClose    () => void
 * Returns { close(), isOpen(), update(groups), setStatus(text), setBusy(bool), el }.
 */
export function openPopover({
  anchor, label, heading = null, note = null, groups, search = null, footer = null,
  className = '', multiple = false, onPick, onClose,
}) {
  openOne?.close({ focus: false });
  serial += 1;
  const uid = `pop-${serial}`;
  const root = el('div', `popover ${className}`.trim());
  root.id = uid;
  let busy = false;
  let closed = false;
  let rows = []; // [{ option, node }] in the order shown
  let active = null; // the highlighted option's id
  let query = '';
  let data = groups;

  if (heading) root.append(el('div', 'popover-heading', heading));
  const noteEl = note ? el('p', 'popover-note', note) : null;
  if (noteEl) {
    noteEl.id = `${uid}-note`;
    root.append(noteEl);
  }
  let input = null;
  if (search) {
    input = el('input', 'popover-search');
    input.type = 'search';
    input.placeholder = search.placeholder;
    input.autocomplete = 'off';
    input.spellcheck = false;
    input.setAttribute('role', 'combobox');
    input.setAttribute('aria-expanded', 'true');
    input.setAttribute('aria-autocomplete', 'list');
    input.setAttribute('aria-controls', `${uid}-list`);
    input.setAttribute('aria-label', search.label);
    root.append(input);
  }
  const list = el('div', 'popover-list');
  list.id = `${uid}-list`;
  list.setAttribute('role', 'listbox');
  list.setAttribute('aria-label', label);
  if (multiple) list.setAttribute('aria-multiselectable', 'true');
  if (noteEl) list.setAttribute('aria-describedby', noteEl.id);
  const empty = el('p', 'popover-empty', search?.empty ?? '');
  empty.setAttribute('role', 'status');
  empty.hidden = true;
  const status = el('p', 'popover-status');
  status.setAttribute('role', 'status');
  status.hidden = true;
  const foot = el('div', 'popover-foot');
  foot.hidden = true;
  root.append(list, empty, status, foot);

  const part = (cls, value) => {
    const span = el('span', cls);
    if (typeof value === 'string') span.textContent = value;
    else if (value) span.append(value);
    return span;
  };

  function optionNode(option, index) {
    const node = el('div', 'popover-option');
    node.id = `${uid}-o${index}`;
    node.setAttribute('role', 'option');
    node.setAttribute('aria-selected', String(Boolean(option.selected)));
    node.dataset.id = option.id;
    node.tabIndex = -1;
    if (option.title) node.title = option.title;
    if (option.name) node.setAttribute('aria-label', option.name);
    if (option.key) node.setAttribute('aria-keyshortcuts', String(option.key));
    const text = el('span', 'popover-text');
    text.append(part('popover-main', option.main));
    if (option.sub) text.append(part('popover-sub', option.sub));
    if (option.lead) node.append(part('popover-lead', option.lead));
    node.append(text);
    if (option.tail) node.append(part('popover-tail', option.tail));
    const check = el('span', 'popover-check', option.selected ? '✓' : '');
    check.setAttribute('aria-hidden', 'true');
    node.append(check);
    if (option.action) {
      // A mouse shortcut only: an option may not hold a focusable control.
      const act = el('span', 'popover-action');
      act.title = option.action.label;
      act.setAttribute('aria-hidden', 'true');
      if (option.action.on) act.classList.add('is-on');
      act.append(option.action.node);
      act.addEventListener('click', (e) => {
        e.stopPropagation();
        if (!busy) option.action.run();
      });
      node.append(act);
    }
    if (option.tone) node.dataset.tone = option.tone;
    node.addEventListener('click', () => pick(option.id));
    node.addEventListener('pointermove', () => {
      if (active !== option.id) setActive(option.id, { scroll: false });
    });
    return node;
  }

  const matches = (option) => {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    const hay = String(option.search ?? option.id).toLowerCase();
    return words.every((word) => hay.includes(word));
  };

  /** With `search.rank`, what is typed gives one list, the best match first. */
  function bestFirst() {
    if (!search?.rank || !query.trim()) return null;
    const ranked = data.flatMap((group) => group.options)
      .map((option) => ({ option, score: search.rank(option, query) }))
      .filter((x) => x.score !== null);
    return [{ options: ranked.sort((a, b) => a.score - b.score).map((x) => x.option) }];
  }

  function draw() {
    const hadFocus = list.contains(document.activeElement);
    rows = [];
    let index = 0;
    let groupIndex = 0;
    const nodes = [];
    for (const group of bestFirst() ?? data) {
      const options = search?.rank ? group.options : group.options.filter(matches);
      if (!options.length) continue;
      const children = options.map((option) => {
        const node = optionNode(option, index);
        index += 1;
        rows.push({ option, node });
        return node;
      });
      if (!group.label) {
        nodes.push(...children);
        continue;
      }
      groupIndex += 1;
      const box = el('div', 'popover-group');
      const title = el('div', 'popover-group-label', group.label);
      title.id = `${uid}-g${groupIndex}`;
      title.setAttribute('role', 'presentation');
      box.setAttribute('role', 'group');
      box.setAttribute('aria-labelledby', title.id);
      box.append(title, ...children);
      nodes.push(box);
    }
    list.replaceChildren(...nodes);
    setHidden(empty, rows.length > 0 || !search);
    if (!rows.some((row) => row.option.id === active)) {
      active = (query ? rows[0] : rows.find((row) => row.option.selected) ?? rows[0])?.option.id ?? null;
    }
    setActive(active, { focus: hadFocus && !input });
  }

  function setActive(id, { focus = false, scroll = true } = {}) {
    active = id;
    for (const row of rows) {
      const on = row.option.id === id;
      row.node.classList.toggle('is-active', on);
      row.node.tabIndex = on && !input ? 0 : -1;
      if (!on) continue;
      if (input) input.setAttribute('aria-activedescendant', row.node.id);
      if (focus) row.node.focus({ preventScroll: true });
      if (scroll) row.node.scrollIntoView({ block: 'nearest' });
    }
    if (!rows.length) input?.removeAttribute('aria-activedescendant');
    drawFooter();
  }

  function drawFooter() {
    if (!footer || foot.contains(document.activeElement)) return;
    const nodes = footer(rows.find((row) => row.option.id === active)?.option ?? null) ?? [];
    foot.replaceChildren(...nodes);
    setHidden(foot, !nodes.length);
  }

  function pick(id) {
    if (busy || closed || id === null) return;
    onPick(id, picker);
  }

  function move(by) {
    if (!rows.length) return;
    const at = rows.findIndex((row) => row.option.id === active);
    const next = rows[(at + by + rows.length) % rows.length];
    setActive(next.option.id, { focus: !input });
  }

  function reposition() {
    if (closed) return;
    root.style.maxHeight = '';
    const place = placePopover(
      anchor.getBoundingClientRect(),
      { width: root.offsetWidth, height: root.scrollHeight },
      { width: window.innerWidth, height: window.innerHeight },
    );
    root.style.left = `${place.left}px`;
    root.style.top = place.top === undefined ? 'auto' : `${place.top}px`;
    root.style.bottom = place.bottom === undefined ? 'auto' : `${place.bottom}px`;
    root.style.maxHeight = `${place.maxHeight}px`;
  }

  const inside = (node) => node instanceof Node && (root.contains(node) || anchor.contains(node));
  const onOutside = (e) => {
    if (!inside(e.target)) close({ focus: false });
  };
  // Capture on the document, so Esc closes the list and does not also stop a reply.
  const onEscape = (e) => {
    if (e.key !== 'Escape') return;
    e.preventDefault();
    e.stopPropagation();
    close({ focus: true });
  };
  const onLeave = (e) => {
    if (e.relatedTarget && !inside(e.relatedTarget)) close({ focus: false });
  };
  const onNavigate = () => close({ focus: false });
  const onScroll = (e) => {
    if (!root.contains(e.target)) reposition();
  };

  root.addEventListener('keydown', (e) => {
    if (e.ctrlKey || e.metaKey || e.altKey || e.isComposing) return;
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      move(e.key === 'ArrowDown' ? 1 : -1);
    } else if (!input && (e.key === 'Home' || e.key === 'End')) {
      e.preventDefault();
      const row = rows[e.key === 'Home' ? 0 : rows.length - 1];
      if (row) setActive(row.option.id, { focus: true });
    } else if (e.key === 'Tab') {
      // Tab moves between the box and the footer; past either end it returns to the chip.
      const stops = [input ?? rows.find((r) => r.option.id === active)?.node, ...foot.querySelectorAll('button:not(:disabled)')].filter(Boolean);
      const at = stops.indexOf(document.activeElement);
      const next = stops[at + (e.shiftKey ? -1 : 1)];
      e.preventDefault();
      if (next) next.focus();
      else close({ focus: true });
    } else if (e.target === input || list.contains(e.target)) {
      if (e.key === 'Enter' || (e.key === ' ' && !input)) {
        e.preventDefault();
        pick(active);
      } else if (!input) {
        const row = rows.find((r) => String(r.option.key) === e.key);
        if (!row) return;
        e.preventDefault();
        pick(row.option.id);
      }
    }
  });
  root.addEventListener('focusout', onLeave);
  anchor.addEventListener('focusout', onLeave);
  input?.addEventListener('input', () => {
    query = input.value;
    active = null;
    draw();
    reposition();
  });

  function close({ focus = true } = {}) {
    if (closed) return;
    closed = true;
    openOne = null;
    document.removeEventListener('pointerdown', onOutside, true);
    document.removeEventListener('keydown', onEscape, true);
    window.removeEventListener('resize', reposition);
    window.removeEventListener('hashchange', onNavigate);
    window.removeEventListener('scroll', onScroll, true);
    anchor.removeEventListener('focusout', onLeave);
    const held = root.contains(document.activeElement);
    anchor.setAttribute('aria-expanded', 'false');
    anchor.removeAttribute('aria-controls');
    if (focus && held) anchor.focus();
    root.remove();
    onClose?.();
  }

  const picker = {
    el: root,
    close,
    isOpen: () => !closed,
    update(next) {
      data = next;
      draw();
      reposition();
    },
    setStatus(text) {
      setHidden(status, !text);
      setText(status, text ?? '');
      reposition();
    },
    setBusy(on) {
      busy = on;
      root.classList.toggle('is-busy', on);
      list.setAttribute('aria-busy', String(on));
    },
  };

  document.body.append(root);
  anchor.setAttribute('aria-expanded', 'true');
  anchor.setAttribute('aria-controls', list.id);
  draw();
  reposition();
  document.addEventListener('pointerdown', onOutside, true);
  document.addEventListener('keydown', onEscape, true);
  window.addEventListener('resize', reposition);
  window.addEventListener('hashchange', onNavigate);
  window.addEventListener('scroll', onScroll, true);
  if (input) input.focus();
  else rows.find((row) => row.option.id === active)?.node.focus();
  openOne = picker;
  return picker;
}
