// The editor: the canvas with its graph, undo, the clipboard, the "add a box" search, menus,
// keyboard commands, the small map and the cards over wires. It edits one document at a time and
// says when that changed; saving, running and the side panel are the page's (pages/workflows.js).

import { el, setHidden } from '../dom.js';
import { svgIcon } from '../icons.js';
import { openPopover } from '../popover.js';
import { announce } from '../announce.js';
import { promptDialog, toast } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';
import {
  DEFAULT_VIEW, acceptSetting, boundsOf, contentKey, copyPart, firstView, freshId, isDefault, partFor, partIsEmpty, pastePart, readingOrder, socketsOf, touchedBoxes,
} from './wfdoc.js';
import { createUndo } from './wfhistory.js';
import { boxChoices, boxScore, socketFor } from './wfsearch.js';
import { wfKeyOf } from './wfkeys.js';
import { wireCard } from './wfrun.js';
import { WF_COLOURS, watchPalette } from './wftheme.js';
import { stepNumber } from './wffield.js';
import { createInline } from './wfinline.js';
import { createMinimap } from './wfminimap.js';
import { GRID, TITLE_H, circleIn, createGraphKit, defaultWidth } from './wfgraph.js';

const EDGE = 60;

// One clipboard for every workflow, in memory: what was copied can be pasted into another one.
let clipboard = null;
let pastes = 0;
let pastedAt = null; // where the pointer was then

export const WF_ICONS = {
  plus: ['M12 5v14M5 12h14'],
  minus: ['M5 12h14'],
  fit: ['M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5'],
  map: ['M4 5h16v14H4z', 'M12 12h5v4h-5z'],
  snap: ['M4 9h16M4 15h16M9 4v16M15 4v16'],
};

/**
 * `lg` is the vendored library, `host` an empty element that fills its place. `on`:
 *   changed(touched)    something is different and should be saved; `touched`: the boxes (a Set of
 *                       ids) with another setting or wire
 *   chooseAgain(ids)    boxes pasted from another workflow, without the file or folder they had
 *   looked()            only the view moved
 *   selection()         another selection
 *   command(id)         a command that is the page's: run, stop, save, help, panel, edit, runFrom, sent
 *   shown(value)        "read all of it" for what a Show box shows
 * `runOf(id)`: what the shown run says of a box; `problemOf(id)`: why it can't run, or null.
 */
export function createEditor({ lg, host, catalogue, sources, runOf, problemOf, on }) {
  const scaleOfText = () => parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--t-scale')) || 1;
  const still = matchMedia('(prefers-reduced-motion: reduce)');
  let head = {};
  let view = { ...DEFAULT_VIEW };
  let history = null;
  let loading = false;
  let textScale = scaleOfText();

  // ---- what the graph asks -------------------------------------------------------------------

  const pen = document.createElement('canvas').getContext('2d');
  const env = {
    catalogue,
    palette: null,
    look: 0,
    canvas: null,
    hoverField: null,
    hoverWire: null,
    measure: (font) => {
      pen.font = font;
      const own = pen.font;
      return (text) => {
        if (pen.font !== own) pen.font = own;
        return pen.measureText(text).width;
      };
    },
    runOf,
    problemOf,
    describe: (node, setting, value) => sources.describe(setting, value),
    shownOf(id) {
      const run = runOf(id);
      if (typeof run?.shown !== 'string') return null;
      return { text: run.shown, as: run.as ?? 'plain' };
    },
    textScale: () => textScale,
    shownHint: () => 'The result shows here',
    changed: () => changed(),
    circle: (from, to, socket) => circleIn(graph, from, to, socket),
    isEditing: (node, field) => inline.isEditing(node, field),
    openField(node, field) {
      if (field.setting.field === 'shown') {
        const shown = env.shownOf(node.id);
        if (shown) on.shown(node.id);
        return;
      }
      inline.openField(node, field);
    },
    openAdd: (at) => openAdd({ at }),
    menu: (node, e) => openMenu(node, e),
    wireMenu: (segment, e) => wireMenu(linkOf(segment), { x: e.clientX, y: e.clientY }),
    rename: (item) => rename(item),
    command: (id, e) => command(id, e),
    cursor: () => cursor(),
    beforeDraw: () => { if (graphCanvas.fit()) inline.follow(); },
    afterDraw() {
      inline.follow();
      minimap.draw();
      showZoom();
    },
  };
  env.palette = watchPalette((palette) => {
    env.palette = palette;
    env.look += 1;
    applyTextScale();
    graphCanvas.setDirty(true, true);
  });

  const kit = createGraphKit(lg, env);
  const { LiteGraph } = kit;
  const element = el('canvas', 'wf-canvas');
  element.tabIndex = 0;
  element.setAttribute('role', 'application');
  element.setAttribute('aria-label', 'Workflow. Press A to add a box, N for the next box, Enter to edit it, and question mark for every shortcut.');
  const stage = el('div', 'wf-stage');
  stage.append(element);
  host.append(stage);
  const graph = new lg.LGraph();
  const graphCanvas = new kit.WfCanvas(element, graph);
  env.canvas = graphCanvas;
  const { ds, linkConnector } = graphCanvas;

  const inline = createInline({
    host: stage,
    canvas: graphCanvas,
    sources,
    setValue,
    command: (id) => command(id),
    failed: (what, err) => toast(`Could not ${what}. ${errorText(err)}`, { kind: 'error' }),
  });

  // ---- changes and undo --------------------------------------------------------------------------

  const doc = () => kit.toDoc(graph, head, view);
  const selectedNodes = () => [...graphCanvas.selectedItems].filter((x) => x instanceof kit.WfNode);
  const selectedGroups = () => [...graphCanvas.selectedItems].filter((x) => x instanceof kit.WfGroup);
  const selectedIds = () => [...selectedNodes().map((n) => n.id), ...selectedGroups().map((g) => g.wid)];

  let queued = false;
  let joinKey = null;
  /** Something may have changed: once the event is over, compare, keep a step and say so. */
  function changed(key = null) {
    if (loading) return;
    joinKey = key;
    if (queued) return;
    queued = true;
    queueMicrotask(() => {
      queued = false;
      settle();
    });
  }

  function settle() {
    if (loading || !history || linkConnector.isConnecting || graphCanvas.isDragging) return;
    kit.prune(graph);
    const now = doc();
    // While a name with a wire is being typed the step stays open: it is one step when that is done.
    if (!kit.loose(graph).length) {
      if (!history.push({ doc: now, selected: selectedIds() }, joinKey)) return;
    } else if (contentKey(now) === contentKey(before)) return;
    tellChanged(now);
  }

  let before = null; // the document as the page last heard of it
  function tellChanged(now) {
    const touched = touchedBoxes(before, now);
    before = now;
    on.changed(touched);
  }

  /** Typing is over wherever it was: sockets that were only kept for it go, with their wires. */
  function finishTyping() {
    inline.finish();
    let lost = 0;
    for (const node of kit.loose(graph)) lost += node.setSockets(socketsOf(catalogue, node.box) ?? { inputs: [], outputs: [] });
    if (lost) sayLost(lost);
    settle();
  }

  const sayLost = (lost, of = 'the box') => toast(`${lost === 1 ? 'A wire' : `${lost} wires`} came off ${of}: that socket is gone or takes something else. Ctrl+Z brings it back.`);

  /** Puts a document on the canvas. The view stays. */
  function show(next, selected) {
    inline.finish();
    loading = true;
    try {
      const lost = kit.load(graph, next);
      graphCanvas.selectItems([...graph._nodes.filter((n) => selected.includes(n.id)), ...graph._groups.filter((g) => selected.includes(g.wid))]);
      return lost;
    } finally {
      loading = false;
      graphCanvas.setDirty(true, true);
    }
  }

  /** Replaces the document as one step (paste, duplicate). */
  function replace(next, selected) {
    show(next, selected);
    changed();
  }

  function step(state, word) {
    if (!state) return;
    head.description = state.doc.description;
    show(state.doc, state.selected);
    const now = doc();
    history.settle({ doc: now, selected: state.selected }); // or the next step would be this one again
    tellChanged(now);
    announce(word);
  }

  function setValue(node, setting, value, { live = false } = {}) {
    const clean = acceptSetting(setting, value);
    const { settings } = node.box;
    if (clean === undefined || isDefault(setting, clean)) delete settings[setting.id];
    else settings[setting.id] = clean;
    if (node.kind?.dynamic.setting === setting.id) {
      const lost = node.setSockets(socketsOf(catalogue, { type: node.box.type, settings }), live);
      if (lost) sayLost(lost, `“${node.title}”`);
    }
    node.layout();
    graphCanvas.setDirty(true, true);
    changed(`${node.id}.${setting.id}`);
  }

  graph.onAfterChange = (_, info) => {
    if (info instanceof kit.WfNode) info.resized();
    changed();
  };
  // Bends and group sizes change without a word from the library. It also keeps the end of a
  // press to itself, so I listen before it and look after it is done.
  element.addEventListener('pointerdown', () => {
    const over = () => {
      window.removeEventListener('pointerup', over, true);
      window.removeEventListener('pointercancel', over, true);
      setTimeout(() => {
        changed();
        cursor();
      });
    };
    window.addEventListener('pointerup', over, true);
    window.addEventListener('pointercancel', over, true);
  }, true);
  // The library asks this before it looks at a press itself; true: it is dealt with.
  graphCanvas.onMouse = (e) => {
    if (e.button !== 0 || !e.altKey || e.ctrlKey || e.shiftKey || graph.getNodeOnPos(e.canvasX, e.canvasY)) return false;
    const bend = graph.getRerouteOnPos(e.canvasX, e.canvasY);
    if (bend) takeOutBend(bend);
    return Boolean(bend);
  };

  // ---- selection ------------------------------------------------------------------------------------

  let told = '';
  graphCanvas.onSelectionChange = () => queueMicrotask(() => {
    const now = selectedIds().join(' ');
    if (now === told && !loading) return;
    told = now;
    on.selection();
  });

  function select(ids, { reveal: bring = false } = {}) {
    graphCanvas.selectItems([...graph._nodes.filter((n) => ids.includes(n.id)), ...graph._groups.filter((g) => ids.includes(g.wid))]);
    if (bring) reveal(selectedNodes()[0]);
  }

  /** Moves the view just enough to have the box on screen. */
  function reveal(node) {
    if (!node) return;
    const [w, h] = [element.clientWidth / ds.scale, element.clientHeight / ds.scale];
    const edge = Math.min(EDGE / ds.scale, w / 4, h / 4);
    const box = { x: node.pos[0], y: node.pos[1] - TITLE_H, w: node.size[0], h: node.size[1] + TITLE_H };
    const push = (at, size, offset, room) => {
      if (at + offset < edge || size > room - 2 * edge) return edge - at;
      if (at + size + offset > room - edge) return room - edge - at - size;
      return offset;
    };
    ds.offset[0] = push(box.x, box.w, ds.offset[0], w);
    ds.offset[1] = push(box.y, box.h, ds.offset[1], h);
    graphCanvas.setDirty(true, true);
  }

  function walk(by) {
    const order = readingOrder(graph._nodes.map((n) => ({ id: n.id, x: n.pos[0], y: n.pos[1], n })));
    if (!order.length) return;
    const at = order.findIndex((b) => b.id === selectedNodes()[0]?.id);
    const next = at < 0 ? (by > 0 ? 0 : order.length - 1) : (at + by + order.length) % order.length;
    select([order[next].id], { reveal: true });
    const { n } = order[next];
    const run = runOf(n.id);
    announce(`${n.title}, ${next + 1} of ${order.length}${run?.state ? `, ${run.state}` : ''}`);
  }

  // ---- the view ----------------------------------------------------------------------------------------

  const zoom = () => ds.scale / textScale;

  function zoomTo(value, centre) {
    ds.changeScale(value * textScale, centre ?? middle(), false);
    graphCanvas.setDirty(true, true);
  }

  function middle() {
    const r = element.getBoundingClientRect();
    return [r.left + r.width / 2, r.top + r.height / 2];
  }

  /** Shows all of `items`, no larger than 100%. */
  function fitTo(items, { animate = true } = {}) {
    const nodes = items.filter((x) => x instanceof kit.WfNode);
    const groups = items.filter((x) => x instanceof kit.WfGroup);
    const b = boundsOf({
      boxes: nodes.map((n) => ({ x: n.pos[0], y: n.pos[1], w: n.flags.collapsed ? n._collapsed_width : n.size[0], h: n.flags.collapsed ? 1 : n.size[1] })),
      groups: groups.map((g) => ({ x: g.pos[0], y: g.pos[1], w: g.size[0], h: g.size[1] })),
    }, TITLE_H);
    if (!b || !element.clientWidth) return;
    const most = ds.max_scale;
    ds.max_scale = textScale;
    const area = [b.x, b.y, b.w, b.h];
    if (animate && !still.matches && graphCanvas.awake) ds.animateToBounds(area, () => graphCanvas.setDirty(true, true), { duration: 220, zoom: 0.88 });
    else ds.fitToBounds(area, { zoom: 0.88 });
    ds.max_scale = most;
    graphCanvas.setDirty(true, true);
  }

  /** The first look at a workflow: all of it if that can be read, else where it begins. */
  function firstLook() {
    const size = (n) => ({ x: n.pos[0], y: n.pos[1], w: n.size[0], h: n.size[1] });
    const all = boundsOf({ boxes: graph._nodes.map(size), groups: graph._groups.map(size) }, TITLE_H);
    if (!all || !element.clientWidth) return;
    const order = readingOrder(graph._nodes.map((n) => ({ ...size(n), type: n.box.type })));
    const start = [...order.filter((b) => b.type === 'note').slice(0, 1), ...order.filter((b) => b.type !== 'note').slice(0, 2)];
    const to = firstView(all, boundsOf({ boxes: start }, TITLE_H), element.clientWidth / textScale, element.clientHeight / textScale);
    ds.scale = to.zoom * textScale;
    ds.offset = [-to.x, -to.y];
  }

  const fitAll = (options) => fitTo([...graph._nodes, ...graph._groups], options);

  function applyTextScale() {
    const next = scaleOfText();
    if (next === textScale) return;
    ds.changeScale((ds.scale * next) / textScale, middle(), false);
    textScale = next;
  }

  let looked = 0;
  ds.onChanged = () => {
    hideCard();
    clearTimeout(looked);
    if (!history) return;
    looked = setTimeout(() => {
      if (!history) return;
      readView();
      on.looked();
    }, 600);
  };

  function readView() {
    const round = (n) => Math.round(n * 100) / 100;
    view = { ...view, x: round(-ds.offset[0]), y: round(-ds.offset[1]), zoom: Math.max(0.01, round(zoom() * 100) / 100) };
  }

  function setSnap(onNow) {
    view.snap = onNow;
    LiteGraph.alwaysSnapToGrid = onNow;
    corner.snap.setAttribute('aria-pressed', String(onNow));
  }

  function setMinimap(onNow) {
    view.minimap = onNow;
    setHidden(minimap.el, !onNow);
    corner.map.setAttribute('aria-pressed', String(onNow));
    graphCanvas.setDirty(true, false);
  }

  const minimap = createMinimap({
    env,
    centre(x, y) {
      ds.offset[0] = element.clientWidth / ds.scale / 2 - x;
      ds.offset[1] = element.clientHeight / ds.scale / 2 - y;
      graphCanvas.setDirty(true, true);
    },
  });

  // The corner: zoom, fit, the map and the grid.
  const corner = {};
  const bar = el('div', 'wf-corner');
  bar.setAttribute('role', 'toolbar');
  bar.setAttribute('aria-label', 'View');
  const cornerButton = (key, label, icon, run, command_) => {
    const b = el('button', 'icon-btn small');
    b.type = 'button';
    const keys = command_ ? wfKeyOf(command_) : '';
    b.title = keys ? `${label} (${keys})` : label;
    b.setAttribute('aria-label', label);
    b.append(svgIcon(icon));
    b.addEventListener('click', run);
    corner[key] = b;
    return b;
  };
  const percent = el('button', 'wf-zoom', '100%');
  percent.type = 'button';
  percent.title = `Zoom to 100% (${wfKeyOf('zoomReset')})`;
  percent.addEventListener('click', () => command('zoomReset'));
  bar.append(
    cornerButton('out', 'Zoom out', WF_ICONS.minus, () => command('zoomOut'), 'zoomOut'),
    percent,
    cornerButton('in', 'Zoom in', WF_ICONS.plus, () => command('zoomIn'), 'zoomIn'),
    cornerButton('fit', 'Show all of it', WF_ICONS.fit, () => fitAll(), 'fit'),
    cornerButton('snap', 'Snap to the grid', WF_ICONS.snap, () => command('snap'), 'snap'),
    cornerButton('map', 'Small map', WF_ICONS.map, () => command('minimap'), 'minimap'),
  );
  corner.map.classList.add('wf-map-btn');
  const foot = el('div', 'wf-foot');
  foot.append(minimap.el, bar);
  host.append(foot);

  let zoomShown = '';
  function showZoom() {
    const text = `${Math.round(zoom() * 100)}%`;
    if (text === zoomShown) return;
    zoomShown = text;
    percent.textContent = text;
    percent.setAttribute('aria-label', `Zoom ${text}. Set it to 100%`);
  }

  // ---- adding boxes ------------------------------------------------------------------------------------

  /** A point of the window as a point of the graph. */
  const toGraph = ({ x, y }) => {
    const r = element.getBoundingClientRect();
    return [(x - r.left) / ds.scale - ds.offset[0], (y - r.top) / ds.scale - ds.offset[1]];
  };

  const room = (more = 1) => {
    if (graph._nodes.length + more <= catalogue.limits.boxes) return true;
    toast(`A workflow can have at most ${catalogue.limits.boxes.toLocaleString('en')} boxes.`, { kind: 'error' });
    return false;
  };

  const snapped = ([x, y]) => (view.snap ? [Math.round(x / GRID) * GRID, Math.round(y / GRID) * GRID] : [Math.round(x), Math.round(y)]);

  /** Where a new box goes when nobody pointed: the middle, a little further from each before it. */
  function freePlace(width) {
    const [cx, cy] = toGraph({ x: middle()[0], y: middle()[1] });
    let [x, y] = [cx - width / 2, cy - 60];
    while (graph._nodes.some((n) => Math.abs(n.pos[0] - x) < 20 && Math.abs(n.pos[1] - y) < 20)) {
      x += 40;
      y += 40;
    }
    return [x, y];
  }

  function makeNode(type, [x, y]) {
    const id = freshId('b', new Set(graph._nodes.map((n) => n.id)));
    const node = new kit.WfNode({ id, type: type.id, x, y, w: defaultWidth(type), h: 0, settings: {} }, socketsOf(catalogue, { type: type.id, settings: {} }));
    graph.add(node);
    return node;
  }

  /**
   * Adds a box. `at`: a point of the window, or null for the middle. `wire`: { node, socket,
   * side, bend }, the end of a wire dropped there, which is then joined to `socket` of the box.
   */
  function addBox(type, { at = null, wire = null, socket = null } = {}) {
    if (!room()) return null;
    const node = makeNode(type, snapped(at ? toGraph(at) : freePlace(defaultWidth(type))));
    if (wire && socket) {
      const out = wire.side === 'output';
      const index = (out ? node.inputs : node.outputs).findIndex((s) => s.name === socket.id);
      // Its socket comes to where the wire was let go.
      const [sx, sy] = out ? node.getInputPos(index) : node.getOutputPos(index);
      node.pos = snapped([2 * node.pos[0] - sx, 2 * node.pos[1] - sy]);
      if (out) wire.node.connect(wire.index, node, index, wire.bend);
      else node.connect(index, wire.node, wire.index);
    } else if (at) {
      node.pos = snapped([node.pos[0] - 20, node.pos[1] + TITLE_H / 2]);
    }
    select([node.id]);
    changed();
    announce(`${node.title} added`);
    return node;
  }

  /** The list of boxes at a point; `wire` keeps those it can go to. */
  function openAdd({ at = null, wire = null, anchor = null, onClose = null } = {}) {
    const kind = wire ? (wire.side === 'output' ? wire.node.outputs : wire.node.inputs)[wire.index].type.replace('>', '') : null;
    const groups = boxChoices(catalogue, wire ? { side: wire.side, kind } : null).map((group) => ({
      label: group.label,
      options: group.options.map(({ type, socket }) => ({ id: type.id, main: type.title, sub: type.help, type, socket })),
    }));
    openPopover({
      anchor: anchor ?? pointAt(at ?? { x: middle()[0], y: middle()[1] - 120 }),
      label: 'Boxes',
      heading: wire ? 'Add a box to this wire' : 'Add a box',
      className: 'wf-add',
      search: { label: 'Search boxes', placeholder: 'Search boxes', empty: 'No box is called that.', rank: (option, query) => boxScore(option.type, query) },
      groups,
      onPick(id, list) {
        const type = catalogue.byId.get(id);
        const socket = wire ? socketFor(catalogue, type, { side: wire.side, kind }) : null;
        const { target } = wire ?? {};
        list.close({ focus: false });
        const node = addBox(type, { at, wire, socket });
        if (node && target) joinOn(node, target);
        element.focus();
      },
      onClose() {
        onClose?.();
        if (document.activeElement === document.body) element.focus();
      },
    });
  }

  /** The second half of a box put into a wire: its first output that fits goes on to `target`. */
  function joinOn(node, { node: to, index }) {
    const out = node.outputs.findIndex((s) => LiteGraph.isValidConnection(s.type, to.inputs[index].type));
    if (out >= 0) node.connect(out, to, index);
  }

  // ---- wires ----------------------------------------------------------------------------------------------

  // A new wire let go over nothing asks what to put there. It stays drawn until that is settled.
  let held = false;
  linkConnector.events.addEventListener('dropped-on-canvas', (e) => {
    const from = linkConnector.renderLinks[0];
    if (!from || linkConnector.state.draggingExistingLinks) return;
    e.preventDefault();
    const side = linkConnector.state.connectingTo === 'input' ? 'output' : 'input';
    held = true;
    linkConnector.state.snapLinksPos = [e.detail.canvasX, e.detail.canvasY];
    openAdd({
      at: { x: e.detail.clientX, y: e.detail.clientY },
      wire: { node: from.node, index: from.fromSlotIndex, side, bend: from.fromReroute?.id },
      onClose() {
        held = false;
        linkConnector.reset(true);
        graphCanvas.setDirty(true, true);
      },
    });
  });
  linkConnector.events.addEventListener('reset', (e) => {
    if (held) e.preventDefault();
    else changed();
  });
  linkConnector.events.addEventListener('after-drop-links', (e) => sayWhyNot(e.detail));

  /** A wire dropped on a box that can't take it: say why. */
  function sayWhyNot({ renderLinks, event }) {
    const link = renderLinks[0];
    const node = graph.getNodeOnPos(event.canvasX, event.canvasY);
    if (!link || !node || node === link.node) return;
    const slots = link.toType === 'input' ? node.inputs : node.outputs;
    const fits = slots.filter((s) => LiteGraph.isValidConnection(link.fromSlot.type, s.type));
    if (!fits.length) {
      toast(link.toType === 'input' ? `“${node.title}” has no input for this.` : `“${node.title}” has no output for this.`);
    } else if (link.toType === 'input' ? fits.every((s) => env.circle(link.node.id, node.id, s.name)) : env.circle(node.id, link.node.id, link.fromSlot.name)) {
      toast('That would go round in a circle. Only “Loop over a list” may repeat, through its Result input.');
    }
  }

  const linkOf = (segment) => (segment?.linkIds ? graph._links.get([...segment.linkIds][0]) : segment);

  function removeLink(link) {
    graph.getNodeById(link.target_id)?.disconnectInput(link.target_slot);
    changed();
    graphCanvas.setDirty(true, true);
  }

  // The keyboard's way to wire: the side panel's lists call these.
  function connect(fromId, output, toId, input) {
    const from = graph.getNodeById(fromId);
    const to = graph.getNodeById(toId);
    const index = to?.inputs.findIndex((s) => s.name === input) ?? -1;
    if (index < 0) return;
    if (!from) to.disconnectInput(index);
    else from.connect(from.outputs.findIndex((s) => s.name === output), to, index);
    changed();
    graphCanvas.setDirty(true, true);
  }

  /** The outputs that may go into an input: [{ box, title, socket, label, on }]. */
  function sourcesFor(toId, input) {
    const to = graph.getNodeById(toId);
    const slot = to?.inputs.find((s) => s.name === input);
    if (!slot) return [];
    const link = slot.link == null ? null : graph._links.get(slot.link);
    return readingOrder(graph._nodes.map((n) => ({ x: n.pos[0], y: n.pos[1], n }))).flatMap(({ n }) => n.outputs
      .map((s, i) => ({ box: n.id, title: n.title, socket: s.name, label: s.label, type: s.type, on: link?.origin_id === n.id && link.origin_slot === i }))
      .filter((o) => o.on || (n !== to && LiteGraph.isValidConnection(o.type, slot.type) && !env.circle(n.id, toId, input))));
  }

  // ---- the card over a wire -----------------------------------------------------------------------------------

  const card = el('div', 'wf-card');
  card.hidden = true;
  card.setAttribute('aria-hidden', 'true');
  stage.append(card);
  let cardTimer = 0;
  let cardFor = null;

  function hideCard() {
    clearTimeout(cardTimer);
    cardFor = null;
    card.hidden = true;
    if (env.hoverWire !== null) {
      env.hoverWire = null;
      graphCanvas.setDirty(false, true);
    }
  }

  function hover(e) {
    let from = null;
    let socket = null;
    let wire = null;
    const quiet = e.buttons || linkConnector.isConnecting || inline.isOpen();
    const over = graphCanvas.node_over;
    if (!quiet && over) {
      const i = over.mouseOver?.outputId ?? -1;
      if (i >= 0) [from, socket] = [over, over.outputs[i]];
    } else if (!quiet) {
      const r = element.getBoundingClientRect();
      wire = graphCanvas.wireAt(e.clientX - r.left, e.clientY - r.top);
      if (wire) {
        from = graph.getNodeById(wire.origin_id);
        socket = from?.outputs[wire.origin_slot];
      }
    }
    const key = socket ? `${from.id}\n${socket.name}\n${wire?.id ?? ''}` : null;
    if (key !== cardFor) {
      hideCard();
      cardFor = key;
      if (wire) {
        env.hoverWire = wire.id;
        graphCanvas.setDirty(false, true);
      }
      if (key) cardTimer = setTimeout(() => showCard(from, socket), 180);
    }
    if (key) {
      const r = stage.getBoundingClientRect();
      const left = Math.min(e.clientX - r.left + 14, r.width - 330);
      card.style.left = `${Math.max(8, left)}px`;
      card.style.top = `${e.clientY - r.top + 18}px`;
      card.classList.toggle('is-above', e.clientY - r.top > r.height - 190);
    }
  }

  function showCard(from, socket) {
    const { title, text } = wireCard(String(socket.type), runOf(from.id)?.outputs?.[socket.name]);
    card.replaceChildren(el('div', 'wf-card-title', `${from.title} › ${socket.label}`), el('div', 'wf-card-kind', title));
    if (text !== null) card.append(el('pre', 'wf-card-text', text.length > 700 ? `${text.slice(0, 700)}…` : text));
    card.hidden = false;
  }

  // ---- the pointer ----------------------------------------------------------------------------------------------

  let pointer = null; // where it last was, for paste

  function cursor() {
    const { pointer: p, node_over: node } = graphCanvas;
    let shape = 'default';
    if (graphCanvas.dragging_canvas) shape = 'grabbing';
    else if (graphCanvas.read_only) shape = 'grab';
    else if (p.resizeDirection) shape = p.resizeDirection === 'NE' || p.resizeDirection === 'SW' ? 'nesw-resize' : 'nwse-resize';
    else if (graphCanvas.isDragging) shape = 'move';
    else if (linkConnector.isConnecting) shape = 'crosshair';
    else if (node) {
      const over = node.mouseOver ?? {};
      const field = env.hoverField;
      if ((over.inputId ?? -1) >= 0 || (over.outputId ?? -1) >= 0) shape = 'crosshair';
      else if (field) shape = field.dragged ? 'ew-resize' : field.tall && field.setting.field !== 'shown' ? 'text' : 'pointer';
    } else if (env.hoverWire !== null) shape = 'pointer';
    if (element.style.cursor !== shape) element.style.cursor = shape;
  }

  element.addEventListener('pointermove', (e) => {
    pointer = { x: e.clientX, y: e.clientY };
    const node = graphCanvas.node_over;
    const field = node && !e.buttons ? node.fieldAt([e.canvasX - node.pos[0], e.canvasY - node.pos[1]]) : null;
    if (field !== env.hoverField) {
      env.hoverField = field;
      graphCanvas.setDirty(true, false);
    }
    hover(e);
    cursor();
  });
  element.addEventListener('pointerleave', () => {
    pointer = null;
    env.hoverField = null;
    hideCard();
  });
  element.addEventListener('pointerdown', () => {
    hideCard();
    requestAnimationFrame(cursor);
  });
  // Space let go in another window would otherwise leave the hand on.
  window.addEventListener('blur', () => {
    graphCanvas.read_only = false;
    cursor();
  });
  element.addEventListener('litegraph:canvas', (e) => {
    if (e.detail?.subType !== 'group-double-click') return;
    // Its title is renamed; the rest of a group is canvas like any other.
    const { canvasX, canvasY, clientX, clientY } = e.detail.originalEvent;
    if (e.detail.group.isPointInTitlebar(canvasX, canvasY)) rename(e.detail.group);
    else openAdd({ at: { x: clientX, y: clientY } });
  });

  // ---- number fields are dragged --------------------------------------------------------------------------------

  // Drags sideways: a step for every few pixels, or along a slider's length. A click opens the
  // box to type in, and the arrows at a number's ends take one step.
  env.pressNumber = (p, node, field) => {
    const { setting } = field;
    const start = field.value;
    const from = p.eDown.canvasX;
    const r = field.rect();
    let last = start;
    graphCanvas.processSelect(node, p.eDown, true);
    p.onDrag = (e) => {
      const dx = e.canvasX - from;
      let next;
      if (setting.field === 'slider') {
        const share = Math.min(1, Math.max(0, (e.canvasX - node.pos[0] - r.x) / r.w));
        next = stepNumber(setting, setting.min, Math.round((share * (setting.max - setting.min)) / (setting.step || 1)));
      } else {
        next = stepNumber(setting, start, Math.round(dx / 6) * (e.shiftKey ? 10 : 1));
      }
      if (Math.abs(dx) < 3 || next === last) return;
      last = next;
      setValue(node, setting, next, { live: true });
    };
    p.onDragEnd = () => setValue(node, setting, last);
    p.onClick = (e) => {
      const x = e.canvasX - node.pos[0] - r.x;
      const by = setting.field === 'number' ? (x < 24 ? -1 : x > r.w - 24 ? 1 : 0) : 0;
      if (by) setValue(node, setting, stepNumber(setting, field.value, by * (e.shiftKey ? 10 : 1)));
      else env.openField(node, field);
    };
    return true;
  };

  // ---- menus -------------------------------------------------------------------------------------------------------

  // A list needs an element beside it: this one goes where the pointer is.
  const point = el('div', 'wf-anchor');
  point.tabIndex = -1;
  point.addEventListener('focus', () => element.focus());
  stage.append(point);
  function pointAt({ x, y }) {
    const r = stage.getBoundingClientRect();
    point.style.left = `${x - r.left}px`;
    point.style.top = `${y - r.top - 4}px`;
    point.style.width = '1px';
    point.style.height = '1px';
    return point;
  }

  /** `items`: [{ main, keys?, sub?, lead?, danger?, selected?, run }] in groups. */
  function menu(at, label, groups, heading = null) {
    const all = groups.map((items) => items.filter(Boolean)).filter((items) => items.length);
    const flat = all.flat();
    openPopover({
      anchor: pointAt(at),
      label,
      heading,
      className: 'wf-menu',
      groups: all.map((items) => ({
        options: items.map((item) => ({
          id: String(flat.indexOf(item)), main: item.main, sub: item.sub, lead: item.lead, tail: item.keys ?? undefined, selected: item.selected, tone: item.danger ? 'danger' : undefined,
        })),
      })),
      onPick(id, list) {
        list.close({ focus: false });
        element.focus();
        flat[Number(id)].run();
      },
      onClose() { if (document.activeElement === document.body) element.focus(); },
    });
  }

  function setColour(items, id) {
    for (const item of items) {
      if (item.box) item.box.color = id;
      else item.tone = id || 'blue';
    }
    graphCanvas.setDirty(true, true);
    changed();
  }

  function colourMenu(at, items) {
    const now = items[0]?.box ? items[0].box.color : items[0]?.tone;
    const dot = (colour) => {
      const d = el('span', 'wf-swatch');
      d.style.background = colour;
      return d;
    };
    const choose = (id) => () => setColour(items, id);
    menu(at, 'Colour', [
      [items.some((i) => i.box) && { main: 'No colour', lead: dot('transparent'), selected: !now, run: choose('') }],
      WF_COLOURS.map(([id, name]) => ({ main: name, lead: dot(env.palette.tint.get(id)), selected: now === id, run: choose(id) })),
    ], 'Colour');
  }

  function openMenu(node, e) {
    const at = { x: e.clientX, y: e.clientY };
    const r = element.getBoundingClientRect();
    const [gx, gy] = toGraph(at);
    const bend = graph.getRerouteOnPos(gx, gy);
    const wire = node || bend ? null : graphCanvas.wireAt(at.x - r.left, at.y - r.top);
    const group = node || bend || wire ? null : graph.getGroupTitlebarOnPos(gx, gy);
    const cmd = (id, main, more = {}) => ({ main, keys: wfKeyOf(id), run: () => command(id, null, at), ...more });
    if (node) {
      const many = selectedNodes().length > 1;
      const foldAll = selectedNodes().some((n) => !n.flags.collapsed);
      menu(at, node.title, [
        [
          !many && !node.kind?.still && { main: 'Run from here', sub: 'This box and what follows it, again', run: () => on.command('runFrom', node.id) },
          !many && runOf(node.id)?.requests > 0 && { main: 'What was sent', run: () => on.command('sent', node.id) },
        ],
        [
          !many && cmd('edit', 'Settings'),
          !many && cmd('rename', 'Rename'),
          { main: 'Colour…', run: () => colourMenu(at, selectedNodes()) },
          cmd('collapse', foldAll ? 'Fold' : 'Unfold'),
          cmd('group', 'Put a group around'),
        ],
        [cmd('duplicate', 'Duplicate'), cmd('copy', 'Copy'), cmd('cut', 'Cut')],
        [cmd('delete', many ? `Delete ${selectedNodes().length} boxes` : 'Delete', { danger: true })],
      ]);
    } else if (bend) {
      menu(at, 'Bend', [[{ main: 'Take out this bend', keys: 'Alt+Click', run: () => takeOutBend(bend) }]]);
    } else if (wire) {
      wireMenu(wire, at);
    } else if (group) {
      graphCanvas.processSelect(group, e, true);
      menu(at, group.title || 'Group', [
        [cmd('rename', 'Rename'), { main: 'Colour…', run: () => colourMenu(at, [group]) }],
        [{ main: 'Fit around its boxes', run: () => wrapGroup(group) }],
        [cmd('delete', 'Take the group away', { sub: 'The boxes stay' })],
      ]);
    } else {
      menu(at, 'Canvas', [
        [cmd('add', 'Add a box…', { run: () => openAdd({ at }) }), cmd('group', selectedIds().length ? 'Put a group around the selection' : 'Add a group')],
        [!partIsEmpty(clipboard) && cmd('paste', 'Paste'), graph._nodes.length > 0 && cmd('selectAll', 'Select everything')],
        [{ ...cmd('fit', 'Show all of it'), run: () => fitAll() }, cmd('snap', 'Snap to the grid', { selected: view.snap }), cmd('minimap', 'Small map', { selected: view.minimap })],
        [cmd('help', 'Keyboard shortcuts')],
      ]);
    }
  }

  function wireMenu(link, at) {
    if (!link) return;
    const from = graph.getNodeById(link.origin_id);
    const to = graph.getNodeById(link.target_id);
    if (!from || !to) return;
    const spot = toGraph(at);
    menu(at, 'Wire', [[
      { main: 'Put a box in this wire…', run: () => openAdd({ at, wire: { node: from, index: link.origin_slot, side: 'output', target: { node: to, index: link.target_slot } } }) },
      { main: 'Add a bend here', keys: 'Alt+Click', run: () => addBend(link, spot) },
    ], [{ main: 'Take this wire off', danger: true, run: () => removeLink(link) }]], `${from.title} › ${to.title}`);
  }

  function takeOutBend(bend) {
    graph.removeReroute(bend.id);
    changed();
    graphCanvas.setDirty(true, true);
  }

  /** A bend in the piece of the wire that is there. */
  function addBend(link, at) {
    const part = graphCanvas.segmentAt((at[0] + ds.offset[0]) * ds.scale, (at[1] + ds.offset[1]) * ds.scale);
    graph.createReroute(at, part && linkOf(part) === link ? part : link);
    changed();
    graphCanvas.setDirty(true, true);
  }

  async function rename(item) {
    if (!item) return;
    const isGroup = item instanceof kit.WfGroup;
    const title = await promptDialog({
      title: isGroup ? 'Rename this group' : 'Rename this box', label: 'Name', value: item.title, confirmLabel: 'Rename', maxLength: 200,
    });
    element.focus();
    if (title !== null) setTitle(item, title);
  }

  function setTitle(item, title) {
    if (item instanceof kit.WfGroup) {
      item.title = title;
    } else {
      item.box.title = title === item.kind?.title ? '' : title;
      item.retitle();
    }
    graphCanvas.setDirty(true, true);
    changed(`${item.id}.title`);
  }

  function wrapGroup(group, items = null) {
    lookInside(group);
    const nodes = items ?? [...group.children].filter((x) => x instanceof kit.WfNode);
    const b = boundsOf({ boxes: nodes.map((n) => ({ x: n.pos[0], y: n.pos[1], w: n.flags.collapsed ? n._collapsed_width : n.size[0], h: n.flags.collapsed ? 1 : n.size[1] })) }, TITLE_H);
    if (!b) return;
    group.pos = [b.x - 20, b.y - 44];
    group.size = [b.w + 40, b.h + 80]; // room for the line under each box
    changed();
    graphCanvas.setDirty(true, true);
  }

  // ---- commands ------------------------------------------------------------------------------------------------------

  /** Finds what lies in a group. The library measures a box only when it draws it, which may be
   *  after the last move, so they are measured here first. */
  function lookInside(group) {
    for (const node of graph._nodes) node.updateArea(graphCanvas.ctx);
    group.recomputeInsideNodes();
  }

  /** What is selected with all that lies in its groups, each once. */
  function wholeSelection() {
    const all = new Set(graphCanvas.selectedItems);
    for (const item of all) { // a Set goes on to what is added on the way
      if (!(item instanceof kit.WfGroup)) continue;
      lookInside(item);
      for (const x of item.children) all.add(x);
    }
    return all;
  }

  /** A group that is copied takes its boxes along, as moving it does. */
  function copy(all = [...wholeSelection()]) {
    const ids = new Set(all.filter((x) => x instanceof kit.WfNode).map((n) => n.id));
    const groups = new Set(all.filter((x) => x instanceof kit.WfGroup).map((g) => g.wid));
    const part = copyPart(doc(), ids, groups);
    return partIsEmpty(part) ? null : part;
  }

  function paste(copied, dx, dy, wired) {
    if (!room(copied.boxes.length)) return;
    finishTyping();
    const { part, again } = partFor(catalogue, copied, head.id);
    const [sx, sy] = snapped([dx, dy]);
    const next = pastePart(doc(), part, sx, sy, wired);
    replace(next.doc, [...next.boxes, ...next.groups]);
    announce(`${part.boxes.length} box${part.boxes.length === 1 ? '' : 'es'} pasted`);
    if (again.length) on.chooseAgain(again.map((i) => next.boxes[i]));
  }

  function pasteAt(wired, at) {
    if (partIsEmpty(clipboard)) return;
    const b = boundsOf(clipboard, TITLE_H);
    const target = at ?? pointer;
    const [x, y] = toGraph(target ?? { x: middle()[0], y: middle()[1] });
    // Again at the same place: a little further, so it does not lie on the one before.
    if (target && !(pastedAt?.x === target.x && pastedAt.y === target.y)) pastes = 0;
    pastedAt = target && { x: target.x, y: target.y };
    const shift = (pastes % 10) * 30;
    pastes += 1;
    paste(clipboard, x - (target ? 0 : b.w / 2) - b.x + shift, y - (target ? 0 : b.h / 2) - b.y + shift, wired);
  }

  function move(dx, dy, far) {
    const items = graphCanvas.selectedItems;
    if (!items.size) {
      const by = (far ? 240 : 60) / ds.scale;
      ds.offset[0] -= dx * by;
      ds.offset[1] -= dy * by;
    } else {
      const by = (view.snap ? GRID : 10) * (far ? 5 : 1);
      for (const item of wholeSelection()) item.move(dx * by, dy * by, true);
      changed('move');
    }
    graphCanvas.setDirty(true, true);
  }

  const commands = {
    add: (e, at) => openAdd({ at: at ?? pointer }),
    rename: () => rename(selectedNodes()[0] ?? selectedGroups()[0]),
    duplicate() {
      const part = copy();
      if (part) paste(part, 40, 40, true);
    },
    copy() {
      const part = copy();
      if (!part) return;
      clipboard = part;
      pastes = 1;
      pastedAt = null;
      announce(`${part.boxes.length} box${part.boxes.length === 1 ? '' : 'es'} copied`);
    },
    cut() {
      const all = [...wholeSelection()].filter((x) => x instanceof kit.WfNode || x instanceof kit.WfGroup);
      commands.copy();
      graphCanvas.selectItems(all); // what is in a group was copied with it, so it goes too
      commands.delete();
    },
    paste: (e, at) => pasteAt(false, at),
    pasteWired: (e, at) => pasteAt(true, at),
    delete() {
      const n = graphCanvas.selectedItems.size;
      if (!n) return;
      graphCanvas.deleteSelected();
      changed();
      announce(`${n} deleted. Control Z brings it back`);
    },
    group() {
      const nodes = selectedNodes();
      const wid = freshId('g', new Set(graph._groups.map((g) => g.wid)));
      if (graph._groups.length >= catalogue.limits.groups) return;
      const [x, y] = freePlace(400);
      const group = new kit.WfGroup({ id: wid, title: 'Group', color: 'blue', x, y, w: 400, h: 260 });
      graph.add(group);
      if (nodes.length) wrapGroup(group, nodes);
      select([wid]);
      changed();
    },
    collapse() {
      const nodes = selectedNodes();
      const fold = nodes.some((n) => !n.flags.collapsed);
      for (const n of nodes) if (Boolean(n.flags.collapsed) !== fold) n.collapse();
    },
    next: () => walk(1),
    previous: () => walk(-1),
    selectAll: () => graphCanvas.selectItems([...graph._nodes, ...graph._groups]),
    escape() {
      if (linkConnector.isConnecting) linkConnector.reset(true);
      else graphCanvas.deselectAll();
      graphCanvas.setDirty(true, true);
    },
    left: (e) => move(-1, 0, e?.shiftKey),
    right: (e) => move(1, 0, e?.shiftKey),
    up: (e) => move(0, -1, e?.shiftKey),
    down: (e) => move(0, 1, e?.shiftKey),
    fit() {
      const some = [...selectedNodes(), ...selectedGroups()];
      if (some.length) fitTo(some);
      else fitAll();
    },
    zoomReset: () => zoomTo(1),
    zoomIn: () => zoomTo(zoom() * 1.2),
    zoomOut: () => zoomTo(zoom() / 1.2),
    minimap() {
      setMinimap(!view.minimap);
      on.looked();
    },
    snap() {
      setSnap(!view.snap);
      announce(view.snap ? 'Snap to the grid on' : 'Snap to the grid off');
      on.looked();
    },
    undo() {
      finishTyping();
      step(history.undo(), 'Undone');
    },
    redo() {
      finishTyping();
      step(history.redo(), 'Redone');
    },
  };

  /** Runs a command; the ones not known here go to the page. True: it was one. */
  function command(id, e = null, at = null) {
    if (commands[id]) commands[id](e, at);
    else on.command(id, selectedNodes()[0]?.id ?? null);
    return true;
  }

  // ---- open and close -----------------------------------------------------------------------------------------------------

  new ResizeObserver(() => graphCanvas.setDirty(true, true)).observe(stage);

  function open(next) {
    const { boxes, wires, points, groups, view: kept, format, version, ...rest } = next;
    head = rest;
    view = { ...DEFAULT_VIEW, ...kept };
    history = null;
    told = '';
    textScale = scaleOfText();
    setSnap(view.snap);
    setMinimap(view.minimap);
    graphCanvas.fit();
    ds.scale = view.zoom * textScale;
    ds.offset = [-view.x, -view.y];
    const lost = show(next, []);
    before = doc();
    history = createUndo({ doc: before, selected: [] }, { key: contentKey });
    // Never looked at: all of it at once.
    if (view.x === 0 && view.y === 0 && view.zoom === 1) firstLook();
    if (lost) toast(`${lost === 1 ? 'A wire' : `${lost} wires`} of this workflow had nowhere to go and ${lost === 1 ? 'was' : 'were'} left out.`);
  }

  function close() {
    inline.finish();
    clearTimeout(looked);
    history = null;
    hideCard();
    loading = true;
    graph.clear();
    loading = false;
  }

  return {
    element,
    open,
    close,
    command,
    openAdd,
    select,
    setTitle: (id, title) => setTitle(graph.getNodeById(id) ?? graph._groups.find((g) => g.wid === id), title),
    setValue: (id, setting, value, options) => {
      const node = graph.getNodeById(id);
      if (node) setValue(node, setting, value, options);
    },
    connect,
    sourcesFor,
    setColour: (ids, colour) => setColour([...graph._nodes.filter((n) => ids.includes(n.id)), ...graph._groups.filter((g) => ids.includes(g.wid))], colour),
    wireInto(id, input) {
      const link = graph._links.get(graph.getNodeById(id)?.inputs.find((s) => s.name === input)?.link);
      const from = link && graph.getNodeById(link.origin_id);
      const out = from?.outputs[link.origin_slot];
      return out ? { box: from.id, title: from.title, socket: out.name, label: out.label } : null;
    },
    description: () => head.description ?? '',
    describe(text) {
      head.description = text;
      changed('description');
    },
    setHead: (more) => { head = { ...head, ...more }; },
    finish: finishTyping,
    /** The document as it is now, the view included. */
    doc() {
      readView();
      return doc();
    },
    /** The selection: { boxes: [box of the document and its sockets], groups }. */
    selection: () => ({
      boxes: selectedNodes().map((n) => ({
        id: n.id, title: n.title, kind: n.kind, type: n.box.type, color: n.box.color, settings: n.box.settings, own: n.box.title,
        inputs: n.inputs.map((s) => ({ id: s.name, label: s.label, kind: String(s.type).slice(1), required: s.need })),
        outputs: n.outputs.map((s) => ({ id: s.name, label: s.label, kind: String(s.type) })),
      })),
      groups: selectedGroups().map((g) => ({ id: g.wid, title: g.title, color: g.tone })),
    }),
    titleOf: (id) => graph.getNodeById(id)?.title ?? 'A box that is gone',
    variables: () => readingOrder(graph._nodes.map((n) => ({ id: n.id, x: n.pos[0], y: n.pos[1], type: n.box.type, settings: n.box.settings }))).filter((b) => b.type === 'variable'),
    count: () => graph._nodes.length,
    canUndo: () => history?.canUndo ?? false,
    canRedo: () => history?.canRedo ?? false,
    /** Draws only while the page is shown. */
    wake: (onNow) => graphCanvas.wake(onNow),
    redraw: () => graphCanvas.setDirty(true, true),
    focus: () => element.focus(),
  };
}
