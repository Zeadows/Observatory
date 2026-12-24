// The graph on the canvas: boxes, groups, bends and wires as objects of the vendored canvas
// library (vendor/litegraph, MIT), drawn in the app's own look, and the way between them and a
// workflow's document.
//
// The library does the moving, connecting, selecting and hit testing. Its own menus, search box,
// dialogs, clipboard, keyboard shortcuts and widgets are switched off here (they build HTML from
// strings, evaluate numbers as code or use browser storage) and replaced by the page's.
//
// `env` is what the graph asks of the editor (wfeditor.js): the catalogue, the colours, what a
// run said about a box, and what to do when something was clicked, changed or refused.

import { DEFAULT_VIEW, WF_FORMAT, WF_VERSION, followSockets, kindFits, makesCircle, socketsOf } from './wfdoc.js';
import { wfCommand } from './wfkeys.js';
import { stateLine } from './wfrun.js';
import { clipLine, steadyTail, wrapLines } from './wftext.js';
import { fadeColour, mixColour } from './wftheme.js';
import { WfField } from './wffield.js';

export const TITLE_H = 30;
const SLOT_H = 22;
const RADIUS = 9;
export const GRID = 20;
const LEAST_W = 180;
const STREAM_LINES = 4;
const MOST_ZOOM = 0.2; // of one turn of the wheel, as a power of e: about a fifth

// The library asks "do these types fit" without saying which side is which, so an input's type
// says that it is one.
const IN = '>';
const kindOfSlot = (slot) => String(slot.type).replace(IN, '');

export const defaultWidth = (type) => (type?.settings.some((s) => s.field === 'text') || type?.id === 'show' ? 300 : 240);

/** The classes and functions of the graph, on the library `lg`, for one editor. */
export function createGraphKit(lg, env) {
  const { LiteGraph } = lg;
  LiteGraph.NODE_TITLE_HEIGHT = TITLE_H;
  LiteGraph.NODE_SLOT_HEIGHT = SLOT_H;
  LiteGraph.CANVAS_GRID_SIZE = GRID;
  LiteGraph.release_link_on_empty_shows_menu = false;
  LiteGraph.snap_highlights_node = false;
  LiteGraph.canvasNavigationMode = 'legacy';
  LiteGraph.ctrl_alt_click_do_break_link = true;
  LiteGraph.MAX_NUMBER_OF_NODES = 5000;
  LiteGraph.isValidConnection = (a, b) => {
    const x = String(a);
    const y = String(b);
    if (x.startsWith(IN) === y.startsWith(IN)) return false;
    return x.startsWith(IN) ? kindFits(y, x.slice(1)) : kindFits(x, y.slice(1));
  };

  // ---- a box ---------------------------------------------------------------------------------

  class WfNode extends lg.LGraphNode {
    constructor(box, sockets) {
      super(box.title || env.catalogue.byId.get(box.type)?.title || box.type, box.type);
      this.env = env;
      this.id = box.id;
      this.kind = env.catalogue.byId.get(box.type) ?? null;
      this.box = { type: box.type, title: box.title || '', color: box.color || '', settings: box.settings ?? {} };
      this.flags = box.collapsed ? { collapsed: true } : {};
      this.asked = box.h > 0 ? box.h : 0; // the height I gave it; 0: as high as its words need
      this.onMouseDown = (e, pos, canvas) => this.pressed(e, pos, canvas);
      const settings = (this.kind?.settings ?? []).filter((s) => !s.more);
      this.slotted = this.kind?.dynamic.rule === 'slots';
      this.widgets = settings.map((s) => new WfField(this, s, { caption: settings.length > 1 }));
      if (this.kind?.id === 'show') this.widgets.push(new WfField(this, { id: 'shown', field: 'shown', label: '' }, { caption: false }));
      this.size = [Math.max(LEAST_W, box.w || defaultWidth(this.kind)), 40];
      this.pos = [box.x, box.y];
      this.setSockets(sockets ?? { inputs: [], outputs: [] }, true);
      this.layout();
    }

    retitle() {
      this.title = this.box.title || this.kind?.title || this.box.type;
    }

    /**
     * Gives the box these sockets. A wire stays with its socket, also when that was renamed;
     * wires whose socket is gone are taken off. With `keep` (while typing) such a socket stays
     * until typing ends. Returns how many wires went.
     */
    setSockets(next, keep = false) {
      const side = (input) => {
        const list = input ? this.inputs : this.outputs;
        const wanted = input ? next.inputs : next.outputs;
        const wired = (slot) => (input ? slot.link != null : slot.links?.length > 0);
        const before = (this.settled?.[input ? 'inputs' : 'outputs'] ?? list.map((s) => ({ id: s.name })));
        const follow = keep ? new Map(list.map((s) => [s.name, s.name])) : followSockets(before, wanted);
        let lost = 0;
        const held = new Map();
        for (let i = list.length - 1; i >= 0; i--) {
          const slot = list[i];
          const id = follow.get(slot.name) ?? (wanted.some((s) => s.id === slot.name) ? slot.name : null);
          const goes = wanted.find((s) => s.id === id);
          if (goes && (!held.has(id) || (wired(slot) && !wired(held.get(id))))) {
            held.set(id, slot);
          } else if (keep && wired(slot)) {
            held.set(slot.name, slot);
          } else if (wired(slot)) {
            lost += input ? 1 : slot.links.length;
            if (input) this.disconnectInput(i);
            else this.disconnectOutput(i);
          }
        }
        // Kept only while I type: its name is gone from the box, so no document has its wire.
        const made = wanted.map((s) => {
          const slot = held.get(s.id) ?? (input ? this.addInput(s.id, IN + s.kind) : this.addOutput(s.id, s.kind));
          held.delete(s.id);
          Object.assign(slot, { name: s.id, label: s.label, type: input ? IN + s.kind : s.kind, need: s.required === true, stale: false });
          return slot;
        });
        for (const slot of held.values()) made.push(Object.assign(slot, { stale: true }));
        list.length = 0;
        list.push(...made);
        list.forEach((slot, i) => {
          const links = input ? [slot.link] : slot.links ?? [];
          for (const id of links) {
            const link = id == null ? null : this.graph?._links.get(id);
            if (link) link[input ? 'target_slot' : 'origin_slot'] = i;
          }
        });
        return lost;
      };
      const lost = side(true) + side(false);
      if (!keep || !this.settled) this.settled = { inputs: this.inputs.map((s) => ({ id: s.name })), outputs: this.outputs.map((s) => ({ id: s.name })) };
      return lost + (keep ? 0 : this.dropUnfit());
    }

    /** Takes off wires that no longer fit, after a socket became another kind. */
    dropUnfit() {
      if (!this.graph) return 0;
      let lost = 0;
      const check = (link) => {
        const from = this.graph.getNodeById(link.origin_id)?.outputs[link.origin_slot];
        const to = this.graph.getNodeById(link.target_id);
        const slot = to?.inputs[link.target_slot];
        if (from && slot && !LiteGraph.isValidConnection(from.type, slot.type)) {
          to.disconnectInput(link.target_slot);
          lost += 1;
        }
      };
      for (const slot of this.outputs) for (const id of [...slot.links ?? []]) check(this.graph._links.get(id));
      for (const slot of this.inputs) if (slot.link != null) check(this.graph._links.get(slot.link));
      return lost;
    }

    // -- size and places

    slotsHeight() {
      const rows = Math.max(this.inputs.length, this.outputs.length);
      return rows ? rows * SLOT_H + 8 : 8;
    }

    fieldsHeight(which) {
      return this.widgets.reduce((n, f) => n + f.heights(this.size[0])[which], 0);
    }

    leastHeight() { return this.slotsHeight() + this.fieldsHeight('min') + (this.widgets.length ? 6 : 2); }

    computeSize() { return [LEAST_W, this.leastHeight()]; }

    expandToFitContent() {}

    /** The height it has: the one I gave it, or as much as its words need. */
    layout() {
      const natural = this.slotsHeight() + this.fieldsHeight('natural') + (this.widgets.length ? 6 : 2);
      this.size[1] = this.asked ? Math.max(this.asked, this.leastHeight()) : natural;
    }

    arrange() {
      const measureSlot = (slot, pos) => {
        slot.boundingRect[0] = pos[0] - SLOT_H / 2;
        slot.boundingRect[1] = pos[1] - SLOT_H / 2;
        slot.boundingRect[2] = SLOT_H;
        slot.boundingRect[3] = SLOT_H;
      };
      this.inputs.forEach((slot, i) => measureSlot(slot, this.getInputPos(i)));
      this.outputs.forEach((slot, i) => measureSlot(slot, this.getOutputPos(i)));
      if (env.canvas?.resizing_node !== this) {
        this.layout();
        this.lastHeight = this.size[1];
      }
      const heights = this.widgets.map((f) => f.heights(this.size[0]));
      const start = this.slotsHeight();
      let free = this.size[1] - start - (this.widgets.length ? 6 : 2) - heights.reduce((n, h) => n + h.min, 0);
      const tall = this.widgets.filter((f) => f.tall).length;
      let y = start;
      // Room beyond the least goes to the fields with words: first what they need, then in shares.
      const wants = heights.map((h) => h.natural - h.min);
      const wanted = wants.reduce((a, b) => a + b, 0);
      const share = wanted > 0 ? Math.min(1, Math.max(0, free) / wanted) : 0;
      free = Math.max(0, free - wanted);
      this.widgets.forEach((field, i) => {
        field.y = field.last_y = y;
        field.computedHeight = Math.floor(heights[i].min + wants[i] * share + (field.tall ? free / tall : 0));
        y += field.computedHeight;
      });
    }

    /** The field there. Folded or from afar none is drawn, so there is none to press. */
    fieldAt(pos) {
      if (this.flags.collapsed || env.canvas?.low_quality) return null;
      return this.widgets.find((f) => {
        const r = f.rect();
        return pos[0] >= r.x && pos[0] <= r.x + r.w && pos[1] >= r.y && pos[1] <= r.y + r.h;
      }) ?? null;
    }

    /** Only numbers take a drag for themselves; from anything else a drag moves the box. */
    getWidgetOnPos(x, y) {
      const field = this.fieldAt([x - this.pos[0], y - this.pos[1]]);
      return field?.dragged && !this.findResizeDirection(x, y) ? field : undefined;
    }

    pressed(e, pos, canvas) {
      const field = this.fieldAt(pos);
      if (!field || e.shiftKey || this.findResizeDirection(e.canvasX, e.canvasY)) return false;
      const { pointer } = canvas;
      const select = pointer.onClick;
      pointer.onClick = (up) => {
        select?.(up);
        env.openField(this, field);
      };
      pointer.onDoubleClick = undefined;
      return false;
    }

    /** After a drag at its corner: the height is mine now, unless only the width changed. */
    resized() {
      if (Math.abs(this.size[1] - this.lastHeight) < 2) return;
      this.asked = this.size[1];
    }

    collapse() {
      super.collapse();
      env.changed();
    }

    onNodeTitleDblClick() { env.rename(this); }

    // -- wires

    canConnectTo(node, toSlot, fromSlot) {
      return this.id !== node.id && LiteGraph.isValidConnection(fromSlot.type, toSlot.type)
        && !env.circle(this.id, node.id, toSlot.name);
    }

    findInputByType(type) {
      const from = kindOfSlot({ type });
      const rank = (s) => (s.link != null ? 4 : 0) + (kindOfSlot(s) === from ? 0 : 2) + (s.need ? 0 : 1);
      return best(this.inputs, (s) => LiteGraph.isValidConnection(type, s.type), rank);
    }

    findOutputByType(type) {
      const to = kindOfSlot({ type });
      return best(this.outputs, (s) => LiteGraph.isValidConnection(s.type, type), (s) => (kindOfSlot(s) === to ? 0 : 1));
    }

    /** Taking a box out never joins what was wired to it: that would guess. */
    connectInputToOutput() { return false; }

    // -- drawing

    paint(ctx, canvas) {
      const P = env.palette;
      const { low_quality: low } = canvas;
      const folded = this.flags.collapsed;
      const w = folded ? this._collapsed_width ?? this.size[0] : this.size[0];
      const top = -TITLE_H;
      const h = folded ? TITLE_H : this.size[1] + TITLE_H;
      const tint = P.tint.get(this.box.color);
      const run = env.runOf(this.id);
      const line = STATE_COLOUR[run?.state] ? P[STATE_COLOUR[run.state]] : null;
      const shape = (grow, r) => {
        ctx.beginPath();
        if (low) ctx.rect(-grow, top - grow, w + 2 * grow, h + 2 * grow);
        else ctx.roundRect(-grow, top - grow, w + 2 * grow, h + 2 * grow, r);
      };
      ctx.globalAlpha = run?.state === 'skipped' ? 0.55 : 1;
      if (this.selected) {
        shape(3.5, RADIUS + 3.5);
        ctx.lineWidth = Math.max(2, 1.5 / canvas.ds.scale);
        ctx.strokeStyle = P.ring;
        ctx.stroke();
      }
      shape(0, RADIUS);
      // From afar a box is a small plain shape, so it needs more contrast than its words did.
      const far = (colour, share) => (low ? mixColour(colour, P.text, share) : colour);
      ctx.fillStyle = far(tint ? mixColour(P.box, tint, 0.1) : P.box, 0.1);
      ctx.fill();
      ctx.beginPath();
      if (low) ctx.rect(0, top, w, TITLE_H);
      else ctx.roundRect(0, top, w, TITLE_H, folded ? RADIUS : [RADIUS, RADIUS, 0, 0]);
      // The title strip says how a run went, readable where its words no longer are.
      ctx.fillStyle = low && line ? mixColour(P.boxTitle, line, 0.75) : far(tint ? mixColour(P.boxTitle, tint, low ? 0.6 : 0.28) : P.boxTitle, 0.22);
      ctx.fill();
      if (run?.progress && run.state === 'running') {
        ctx.fillStyle = P.info;
        ctx.fillRect(0, -3, w * Math.min(1, run.progress.done / (run.progress.of || 1)), 3);
      }
      shape(0, RADIUS);
      const calm = run?.state === 'done'; // the usual end: a quiet frame, so the rest stands out
      ctx.lineWidth = line && !calm ? Math.max(2, 1.5 / canvas.ds.scale) : 1;
      ctx.strokeStyle = calm ? mixColour(P.boxLine, line, 0.6) : line ?? P.boxLine;
      ctx.stroke();
      if (low) this.paintFar(ctx, canvas, w, h, P);
      else this.paintTitle(ctx, w, P, run);
    }

    paintTitle(ctx, w, P, run) {
      const mid = -TITLE_H / 2;
      ctx.fillStyle = P.muted;
      ctx.beginPath(); // the fold: a small arrow, down when open
      if (this.flags.collapsed) {
        ctx.moveTo(13, mid - 4.5);
        ctx.lineTo(18, mid);
        ctx.lineTo(13, mid + 4.5);
      } else {
        ctx.moveTo(10.5, mid - 2.5);
        ctx.lineTo(19.5, mid - 2.5);
        ctx.lineTo(15, mid + 3);
      }
      ctx.fill();
      const mark = STATE_MARK[run?.state];
      const font = `600 13.5px ${P.font}`;
      ctx.font = font;
      ctx.textAlign = 'left';
      ctx.fillStyle = this.kind ? P.text : P.warn;
      ctx.fillText(clipLine(this.title, w - TITLE_H - (mark ? 28 : 12), env.measure(font)), TITLE_H - 3, mid + 4.5);
      if (mark) {
        ctx.fillStyle = P[STATE_COLOUR[run.state]] ?? P.muted;
        ctx.textAlign = 'right';
        ctx.fillText(mark, w - 10, mid + 5);
        ctx.textAlign = 'left';
      }
    }

    /** From far away: only what it is, as large as fits. */
    paintFar(ctx, canvas, w, h, P) {
      const px = Math.min(11 / canvas.ds.scale, this.flags.collapsed ? 22 : 64);
      if (px * canvas.ds.scale < 6) return;
      const font = `600 ${px}px ${P.font}`;
      const { lines } = wrapLines(this.title, w - 16, env.measure(font), Math.max(1, Math.floor((h - 10) / (px * 1.2))));
      ctx.font = font;
      ctx.textAlign = 'center';
      ctx.fillStyle = P.text;
      let y = -TITLE_H + h / 2 - ((lines.length - 1) * px * 1.2) / 2 + px * 0.35;
      for (const text of lines) {
        ctx.fillText(text, w / 2, y);
        y += px * 1.2;
      }
      ctx.textAlign = 'left';
    }

    drawSlots(ctx, { fromSlot, lowQuality }) {
      const P = env.palette;
      const over = this.mouseOver ?? {};
      const dragging = env.canvas.linkConnector.renderLinks[0];
      const row = (slot, i, input) => {
        const [px, py] = input ? this.getInputPos(i) : this.getOutputPos(i);
        const x = px - this.pos[0];
        const y = py - this.pos[1];
        const target = Boolean(fromSlot) && slot !== fromSlot && dragging?.node !== this && LiteGraph.isValidConnection(fromSlot.type, slot.type);
        const hot = (input ? over.inputId : over.outputId) === i;
        ctx.globalAlpha = !fromSlot || target || slot === fromSlot ? 1 : 0.35;
        const kind = kindOfSlot(slot);
        const colour = P.kinds[kind] ?? P.muted;
        const wired = input ? slot.link != null : slot.links?.length > 0;
        if (target || hot) {
          ctx.beginPath();
          ctx.arc(x, y, hot ? 9 : 7.5, 0, Math.PI * 2);
          ctx.fillStyle = fadeColour(colour, hot ? 0.45 : 0.25);
          ctx.fill();
        }
        socketMark(ctx, x, y, kind === 'list', colour, wired || !input || slot.need, lowQuality, P.box);
        if (lowQuality) return;
        ctx.font = `12px ${P.font}`;
        ctx.fillStyle = hot || target ? P.text : P.text2;
        ctx.textAlign = input ? 'left' : 'right';
        const both = this.inputs.length > i && this.outputs.length > i;
        const room = this.size[0] * (both ? 0.5 : 1) - 32;
        ctx.fillText(clipLine(slot.label || slot.name, room, env.measure(ctx.font)), x + (input ? 11 : -11), y + 4);
      };
      this.inputs.forEach((s, i) => row(s, i, true));
      this.outputs.forEach((s, i) => row(s, i, false));
      ctx.globalAlpha = 1;
      ctx.textAlign = 'left';
    }

    drawWidgets(ctx, { lowQuality }) {
      if (lowQuality) return;
      ctx.globalAlpha = env.runOf(this.id)?.state === 'skipped' ? 0.55 : 1;
      for (const field of this.widgets) if (!env.isEditing(this, field)) field.draw(ctx);
      ctx.globalAlpha = 1;
    }

    drawCollapsedSlots(ctx) {
      const P = env.palette;
      const dot = (slot, x) => {
        ctx.beginPath();
        ctx.arc(x, -TITLE_H / 2, 4, 0, Math.PI * 2);
        ctx.fillStyle = P.kinds[kindOfSlot(slot)] ?? P.muted;
        ctx.fill();
      };
      const input = this.inputs.find((s) => s.link != null);
      const output = this.outputs.find((s) => s.links?.length);
      if (input) dot(input, 0);
      if (output) dot(output, this._collapsed_width);
    }

    /** Under the box: how it is doing, and the end of what a model is writing. */
    paintUnder(ctx, canvas) {
      const run = env.runOf(this.id);
      const problem = env.problemOf(this.id);
      if ((!run && !problem) || canvas.low_quality) return; // its strip has the colour
      const P = env.palette;
      const w = this.flags.collapsed ? Math.max(200, this._collapsed_width) : this.size[0];
      const x = this.pos[0];
      let y = this.pos[1] + (this.flags.collapsed ? 0 : this.size[1]) + 5;
      if (run?.state === 'running' && run.text) {
        const font = `12px ${P.font}`;
        const all = wrapLines(steadyTail(run.text, 600), w - 16, env.measure(font)).lines.filter((l, i, a) => l || i < a.length - 1);
        const lines = all.slice(-STREAM_LINES);
        const h = lines.length * 16 + 12;
        ctx.beginPath();
        ctx.roundRect(x, y, w, h, 6);
        ctx.fillStyle = fadeColour(P.box, 0.94);
        ctx.fill();
        ctx.lineWidth = 1;
        ctx.strokeStyle = P.info;
        ctx.stroke();
        ctx.font = font;
        ctx.fillStyle = P.text2;
        lines.forEach((l, i) => ctx.fillText(l, x + 8, y + 18 + i * 16));
        y += h + 3;
      }
      const text = problem ?? stateLine(run);
      if (!text || run?.state === 'waiting') return;
      const font = `11.5px ${P.font}`;
      ctx.font = font;
      const bad = problem || run.state === 'failed';
      ctx.fillStyle = bad ? P.bad : P[STATE_COLOUR[run.state]] ?? P.muted;
      const { lines } = wrapLines(text, w - 4, env.measure(font), bad ? 3 : 1);
      lines.forEach((l, i) => ctx.fillText(l, x + 2, y + 11 + i * 15));
    }
  }

  // ---- a group -------------------------------------------------------------------------------

  class WfGroup extends lg.LGraphGroup {
    constructor(group) {
      super(group.title || ' ');
      this.wid = group.id;
      this.title = group.title ?? '';
      this.tone = group.color || 'blue';
      this.font_size = 18;
      this.pos = [group.x, group.y];
      this.size = [group.w, group.h];
    }

    draw(canvas, ctx) {
      const P = env.palette;
      const tone = P.tint.get(this.tone) ?? P.muted;
      const [x, y] = this._pos;
      const [w, h] = this._size;
      ctx.save();
      ctx.beginPath();
      ctx.roundRect(x, y, w, h, 10);
      ctx.fillStyle = fadeColour(tone, 0.1);
      ctx.fill();
      ctx.globalAlpha = 1;
      ctx.lineWidth = this.selected ? Math.max(2.5, 2 / canvas.ds.scale) : 1;
      ctx.strokeStyle = this.selected ? P.ring : fadeColour(tone, 0.55);
      ctx.stroke();
      ctx.beginPath();
      ctx.moveTo(x + w - 5, y + h - 15);
      ctx.lineTo(x + w - 5, y + h - 5);
      ctx.lineTo(x + w - 15, y + h - 5);
      ctx.strokeStyle = tone;
      ctx.lineWidth = 1.5;
      ctx.stroke();
      const px = Math.max(this.font_size, Math.min(60, 11 / canvas.ds.scale));
      ctx.font = `600 ${px === this.font_size ? 16 : px}px ${P.font}`;
      ctx.fillStyle = mixColour(P.text, tone, 0.45);
      ctx.textAlign = 'left';
      // Seen from afar the title grows; it then stands above the frame, clear of the boxes.
      ctx.fillText(clipLine(this.title, w - 20, env.measure(ctx.font)), x + 10, px === this.font_size ? y + 19 : y - px * 0.4);
      ctx.restore();
    }
  }

  // ---- a bend in a wire ------------------------------------------------------------------------

  const { Reroute } = lg;
  Reroute.radius = 7;
  Reroute.slotRadius = 4;
  Reroute.prototype.draw = function drawBend(ctx) {
    const P = env.palette;
    ctx.beginPath();
    ctx.arc(this.pos[0], this.pos[1], 6, 0, Math.PI * 2);
    ctx.fillStyle = this.colour;
    ctx.fill();
    ctx.lineWidth = this.selected ? 2.5 : 1.5;
    ctx.strokeStyle = this.selected ? P.ring : P.canvas;
    ctx.stroke();
  };

  // ---- the canvas ------------------------------------------------------------------------------

  const NOTHING_LIT = {};

  class WfCanvas extends lg.LGraphCanvas {
    constructor(element, graph) {
      super(element, graph, { skip_render: true });
      // The library declares these as empty fields of each canvas, which would hide the methods.
      this.onRenderBackground = this.paintBackground;
      this.onDrawForeground = this.paintForeground;
      this.show_info = false;
      this.background_image = null;
      this.render_canvas_border = false;
      this.render_connections_border = false;
      this.render_shadows = false;
      this.render_link_tooltip = false;
      this.set_canvas_dirty_on_mouse_event = false;
      this.low_quality_zoom_threshold = 0.4;
      this.connections_width = 2.5;
      this.ds.min_scale = 0.08;
      this.ds.max_scale = 4;
      this.state.shouldSetCursor = false;
      this.ready = true;
      this.awake = false;
      const dirty = { front: true, back: true };
      let queued = false;
      const draw = () => {
        queued = true; // what a drawing itself marks is part of it
        if (this.awake) {
          env.beforeDraw?.();
          this.draw();
          env.afterDraw?.();
        }
        queued = false;
        if (this.awake && (dirty.front || dirty.back)) later();
      };
      // Nothing is drawn until something changed, and then once in the next frame.
      const later = () => {
        if (queued || !this.awake) return;
        queued = true;
        requestAnimationFrame(draw);
      };
      const flag = (name, key) => Object.defineProperty(this, name, {
        configurable: true,
        get: () => dirty[key],
        set: (on) => {
          dirty[key] = on;
          if (on) later();
        },
      });
      flag('dirty_canvas', 'front');
      flag('dirty_bgcanvas', 'back');
      this.wake = (on) => {
        this.awake = on;
        if (on) this.setDirty(true, true);
      };
    }

    /** The canvas as large as its place, sharp on every screen. */
    fit() {
      const { clientWidth: w, clientHeight: h } = this.canvas.parentElement;
      const dpr = window.devicePixelRatio || 1;
      const [pw, ph] = [Math.round(w * dpr), Math.round(h * dpr)];
      if (this.canvas.width === pw && this.canvas.height === ph) return false;
      this.canvas.width = pw;
      this.canvas.height = ph;
      this.canvas.style.width = `${w}px`;
      this.canvas.style.height = `${h}px`;
      this.ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      this.setDirty(true, true);
      return true;
    }

    // -- off: what the page does itself

    showSearchBox(e) { env.openAdd({ x: e.clientX, y: e.clientY }); }

    showLinkMenu(segment, e) { env.wireMenu(segment, e); }

    processContextMenu(node, e) { env.menu(node, e); }

    prompt() { return null; }

    copyToClipboard() {}

    pasteFromClipboard() {}

    checkPanels() {}

    processNodeDblClicked() {}

    drawLinkTooltip() {}

    // -- keys

    processKey(e) {
      if (!this.ready) return;
      // The library keeps its own note of Shift (to snap while dragging); it hears nothing else.
      super.processKey({ shiftKey: e.shiftKey, target: { localName: 'input' } });
      if (e.key === ' ') {
        // Space held: drag from anywhere moves the view.
        if (e.type === 'keyup' || (e.target === this.canvas && !e.ctrlKey && !e.altKey && !e.metaKey)) super.processKey(e);
        env.cursor();
        return;
      }
      if (e.type !== 'keydown' || e.target !== this.canvas) return;
      const command = wfCommand(e);
      if (command && env.command(command, e)) {
        e.preventDefault();
        e.stopPropagation();
      }
    }

    // -- the wheel: zoom in proportion, so a trackpad's pinch is as smooth as a wheel's notch

    processMouseWheel(e) {
      e.preventDefault();
      const unit = e.deltaMode === 1 ? 33 : e.deltaMode === 2 ? 400 : 1;
      if (e.shiftKey && !e.ctrlKey) {
        this.ds.offset[0] -= ((e.deltaY || e.deltaX) * unit) / this.ds.scale;
      } else {
        const by = Math.max(-300, Math.min(300, e.deltaY * unit));
        // A pinch sends many small steps with Ctrl; a wheel's notch with Ctrl is one large one.
        const step = Math.max(-MOST_ZOOM, Math.min(MOST_ZOOM, by * (e.ctrlKey ? 0.008 : 0.0013)));
        this.ds.changeScale(this.ds.scale * Math.exp(-step), [e.clientX, e.clientY], false);
      }
      this.setDirty(true, true);
    }

    // -- drawing

    paintBackground(canvas, ctx) {
      if (!this.ready) return true;
      const P = env.palette;
      const dpr = window.devicePixelRatio || 1;
      ctx.setTransform(1, 0, 0, 1, 0, 0);
      ctx.fillStyle = P.canvas;
      ctx.fillRect(0, 0, canvas.width, canvas.height);
      let step = GRID * this.ds.scale;
      while (step < 16) step *= 4;
      step *= dpr;
      const size = Math.max(1, Math.round((step > 30 * dpr ? 1.6 : 1.2) * dpr));
      const start = (offset) => {
        const at = (offset * this.ds.scale * dpr) % step;
        return at < 0 ? at + step : at;
      };
      ctx.fillStyle = P.dots;
      const y0 = start(this.ds.offset[1]);
      for (let x = start(this.ds.offset[0]); x < canvas.width; x += step) {
        for (let y = y0; y < canvas.height; y += step) ctx.fillRect(Math.round(x), Math.round(y), size, size);
      }
      return true;
    }

    drawNodeShape(node, ctx) {
      ctx.shadowColor = 'transparent';
      if (!node.flags.collapsed) node.arrange(); // its height first: its words may have changed
      node.paint(ctx, this);
    }

    drawSnapGuide(ctx, item) {
      const P = env.palette;
      const b = item.boundingRect;
      const x = Math.round(item.pos[0] / GRID) * GRID + b[0] - item.pos[0];
      const y = Math.round(item.pos[1] / GRID) * GRID + b[1] - item.pos[1];
      ctx.save();
      ctx.beginPath();
      ctx.roundRect(x, y, b[2], b[3], RADIUS);
      ctx.fillStyle = fadeColour(P.accent, 0.12);
      ctx.fill();
      ctx.lineWidth = 1;
      ctx.strokeStyle = fadeColour(P.accent, 0.6);
      ctx.stroke();
      ctx.restore();
    }

    paintForeground(ctx) {
      if (!this.ready) return;
      for (const node of this.visible_nodes) node.paintUnder(ctx, this);
      if (!this.graph._nodes.length) this.paintHint(ctx);
      const [from] = this.linkConnector.renderLinks;
      const spot = this.linkConnector.state.snapLinksPos ?? this._highlight_pos;
      if (from && spot) { // where the wire would go, in the wire's own colour
        ctx.beginPath();
        ctx.arc(spot[0], spot[1], 7, 0, Math.PI * 2);
        ctx.fillStyle = env.palette.kinds[kindOfSlot(from.fromSlot)] ?? env.palette.muted;
        ctx.fill();
      }
      const { eDown, eMove } = this.pointer;
      if (this.dragging_rectangle && eDown && eMove) {
        const P = env.palette;
        const x = eDown.safeOffsetX / this.ds.scale - this.ds.offset[0];
        const y = eDown.safeOffsetY / this.ds.scale - this.ds.offset[1];
        const w = (eMove.safeOffsetX - eDown.safeOffsetX) / this.ds.scale;
        const h = (eMove.safeOffsetY - eDown.safeOffsetY) / this.ds.scale;
        ctx.fillStyle = fadeColour(P.accent, 0.12);
        ctx.fillRect(x, y, w, h);
        ctx.lineWidth = 2 / this.ds.scale;
        ctx.strokeStyle = P.accent;
        ctx.strokeRect(x, y, w, h);
      }
    }

    /** On an empty canvas: what to do, in the middle and as large at every zoom. */
    paintHint(ctx) {
      const dpr = window.devicePixelRatio || 1;
      const { width, height } = this.canvas;
      ctx.save();
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.font = `${15 * env.textScale()}px ${env.palette.font}`;
      ctx.textAlign = 'center';
      ctx.fillStyle = env.palette.muted;
      const { lines } = wrapLines(EMPTY_HINT, width / dpr - 48, env.measure(ctx.font), 4);
      lines.forEach((line, i) => ctx.fillText(line, width / dpr / 2, height / dpr / 2 + i * 22 * env.textScale()));
      ctx.restore();
    }

    renderLink(ctx, a, b, link, skipBorder, flow, colour, startDir, endDir, more) {
      const origin = link ? this.graph.getNodeById(link.origin_id) : null;
      const slot = origin?.outputs[link.origin_slot] ?? this.linkConnector.renderLinks[0]?.fromSlot;
      const P = env.palette;
      const lit = link && (this.highlighted_links[link.id] || env.hoverWire === link.id);
      const quiet = link && !lit && env.runOf(link.origin_id)?.state === 'skipped';
      const [width, all] = [this.connections_width, this.highlighted_links];
      this.highlighted_links = NOTHING_LIT;
      this.connections_width = lit ? width + 1.5 : width;
      const alpha = ctx.globalAlpha;
      if (quiet) ctx.globalAlpha = alpha * 0.35;
      const round = link && link.parentId === undefined && !more?.startControl && a[0] > b[0] ? this.wayBack(a, b, link) : null;
      super.renderLink(ctx, a, b, link, skipBorder, flow, P.kinds[slot ? kindOfSlot(slot) : 'any'] ?? P.muted, startDir, endDir, round ? { ...more, ...round } : more);
      ctx.globalAlpha = alpha;
      this.connections_width = width;
      this.highlighted_links = all;
    }

    /** A wire that goes back to the left passes under its two boxes, so it can be seen. */
    wayBack(a, b, link) {
      const low = [link.origin_id, link.target_id].map((id) => {
        const n = this.graph.getNodeById(id);
        return n ? n.pos[1] + (n.flags.collapsed ? 0 : n.size[1]) : 0;
      });
      const dip = (Math.max(...low) + 50 - Math.max(a[1], b[1])) / 0.75;
      const wide = Math.min(260, 80 + (a[0] - b[0]) * 0.25);
      return { startControl: [wide, dip], endControl: [-wide, dip] };
    }

    /** The piece of wire under a point of the canvas (CSS pixels from its corner): the link, or
     *  the bend it leads to. */
    segmentAt(x, y) {
      const { ctx } = this;
      const dpr = window.devicePixelRatio || 1;
      ctx.save();
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      this.ds.toCanvasContext(ctx);
      ctx.lineWidth = Math.max(this.connections_width, 10 / this.ds.scale);
      const found = [...this.renderedPaths].find((part) => part.path && ctx.isPointInStroke(part.path, x * dpr, y * dpr));
      ctx.restore();
      return found ?? null;
    }

    /** The wire there: a link, or null. */
    wireAt(x, y) {
      const part = this.segmentAt(x, y);
      return (part?.linkIds ? this.graph._links.get([...part.linkIds][0]) : part) ?? null;
    }
  }

  // ---- document ↔ graph -------------------------------------------------------------------------

  /** Fills `graph` from a document. Returns how many wires had nowhere to go. */
  function load(graph, doc) {
    const snap = LiteGraph.alwaysSnapToGrid;
    LiteGraph.alwaysSnapToGrid = false; // everything stays where it was put
    let lost = 0;
    try {
      graph.clear();
      for (const g of doc.groups) graph.add(new WfGroup(g));
      for (const box of doc.boxes) {
        const sockets = socketsOf(env.catalogue, box) ?? guessSockets(doc, box.id);
        graph.add(new WfNode(structuredClone(box), sockets), true);
      }
      // The library numbers bends. A number it gave comes back, so nothing changes by loading.
      const ids = new Map();
      const taken = new Set();
      for (const p of doc.points) {
        let n = Number(/^p(\d{1,9})$/.exec(p.id)?.[1] ?? 0);
        while (!n || taken.has(n)) n += 1;
        taken.add(n);
        ids.set(p.id, n);
      }
      const used = new Set(doc.wires.map((w) => w.point).filter(Boolean));
      const byId = new Map(doc.points.map((p) => [p.id, p]));
      for (const id of [...used]) for (let p = byId.get(id); p && !used.has(p.parent); p = byId.get(p.parent)) if (p.parent) used.add(p.parent);
      const points = doc.points.filter((p) => used.has(p.id));
      for (const p of points) graph.setReroute({ id: ids.get(p.id), pos: [p.x, p.y], linkIds: [] });
      for (const p of points) if (ids.has(p.parent)) graph.getReroute(ids.get(p.id)).parentId = ids.get(p.parent);
      for (const w of doc.wires) {
        const from = graph.getNodeById(w.from[0]);
        const to = graph.getNodeById(w.to[0]);
        const out = from?.outputs.findIndex((s) => s.name === w.from[1]) ?? -1;
        const into = to?.inputs.findIndex((s) => s.name === w.to[1]) ?? -1;
        const made = out >= 0 && into >= 0 && to.inputs[into].link == null ? from.connect(out, to, into, ids.get(w.point)) : null;
        if (!made) lost += 1;
      }
      prune(graph);
    } finally {
      LiteGraph.alwaysSnapToGrid = snap;
    }
    return lost;
  }

  /** A wire that only stays while I type: its socket's name is gone, or takes something else now. */
  const isLoose = (out, into) => Boolean(out.stale || into.stale) || !LiteGraph.isValidConnection(out.type, into.type);

  /** The boxes with such wires. */
  function loose(graph) {
    const found = new Set();
    for (const link of graph._links.values()) {
      const ends = [graph.getNodeById(link.origin_id), graph.getNodeById(link.target_id)];
      const [out, into] = [ends[0]?.outputs[link.origin_slot], ends[1]?.inputs[link.target_slot]];
      if (out && into && isLoose(out, into)) for (const n of ends) found.add(n);
    }
    return [...found];
  }

  /** The document of what is on the canvas. `head`: its id, name and dates. */
  function toDoc(graph, head, view = DEFAULT_VIEW) {
    const boxes = graph._nodes.map((n) => {
      const box = { id: n.id, type: n.box.type, x: Math.round(n.pos[0]), y: Math.round(n.pos[1]), w: Math.round(n.size[0]), h: Math.round(n.asked) };
      if (n.box.title) box.title = n.box.title;
      if (n.flags.collapsed) box.collapsed = true;
      if (n.box.color) box.color = n.box.color;
      box.settings = structuredClone(n.box.settings);
      return box;
    });
    const wires = [];
    for (const link of graph._links.values()) {
      const from = graph.getNodeById(link.origin_id);
      const to = graph.getNodeById(link.target_id);
      const out = from?.outputs[link.origin_slot];
      const into = to?.inputs[link.target_slot];
      if (!out || !into || isLoose(out, into)) continue;
      const wire = { id: '', from: [from.id, out.name], to: [to.id, into.name] };
      if (graph.reroutes.has(link.parentId)) wire.point = `p${link.parentId}`;
      wires.push(wire);
    }
    wires.sort((a, b) => (`${a.to[0]}\n${a.to[1]}` < `${b.to[0]}\n${b.to[1]}` ? -1 : 1));
    wires.forEach((w, i) => { w.id = `w${i + 1}`; });
    const bends = new Set();
    for (const w of wires) {
      for (let r = graph.reroutes.get(Number(w.point?.slice(1))); r && !bends.has(r); r = graph.reroutes.get(r.parentId)) bends.add(r);
    }
    const points = [...bends].map((r) => {
      const p = { id: `p${r.id}`, x: Math.round(r.pos[0]), y: Math.round(r.pos[1]) };
      if (r.parentId !== undefined) p.parent = `p${r.parentId}`;
      return p;
    }).sort((a, b) => Number(a.id.slice(1)) - Number(b.id.slice(1)));
    const groups = graph._groups.map((g) => ({
      id: g.wid, title: g.title, color: g.tone, x: Math.round(g.pos[0]), y: Math.round(g.pos[1]), w: Math.round(g.size[0]), h: Math.round(g.size[1]),
    })).sort((a, b) => (a.id < b.id ? -1 : 1));
    return { format: WF_FORMAT, version: WF_VERSION, ...head, boxes, wires, points, groups, view: { ...view } };
  }

  /** Takes out bends no wire goes through any more. */
  function prune(graph) {
    for (const link of [...graph.floatingLinks.values()]) graph.removeFloatingLink(link);
    for (const bend of [...graph.reroutes.values()]) {
      if (!bend.linkIds.size) graph.removeReroute(bend.id);
    }
  }

  return { WfNode, WfGroup, WfCanvas, load, toDoc, loose, prune, LiteGraph };
}

const EMPTY_HINT = 'Double-click to add a box, or pick a starter.';
const STATE_COLOUR = { running: 'info', asking: 'warn', done: 'ok', failed: 'bad' };
const STATE_MARK = { running: '●', asking: '?', done: '✓', failed: '!', reused: '=', skipped: '–', stopped: '■' };

function best(slots, fits, rank) {
  let found;
  slots.forEach((slot, index) => {
    if (fits(slot) && (!found || rank(slot) < rank(found.slot))) found = { index, slot };
  });
  return found;
}

/** A socket: a dot, a small grid for a list, a ring for an input that may stay empty. */
function socketMark(ctx, x, y, list, colour, full, low, hollow) {
  ctx.fillStyle = colour;
  if (list && !low) {
    for (let i = -1; i <= 1; i++) for (let j = -1; j <= 1; j++) ctx.fillRect(x + i * 3.6 - 1.4, y + j * 3.6 - 1.4, 2.8, 2.8);
    return;
  }
  ctx.beginPath();
  ctx.arc(x, y, 4.8, 0, Math.PI * 2);
  ctx.fill();
  if (full) return;
  ctx.beginPath();
  ctx.arc(x, y, 2.6, 0, Math.PI * 2);
  ctx.fillStyle = hollow;
  ctx.fill();
}

/** A box of a type this version doesn't know keeps the sockets its wires name. */
function guessSockets(doc, id) {
  const names = (list) => [...new Set(list)].map((name) => ({ id: name, label: name.replace(/^\w+\./, ''), kind: 'any' }));
  return {
    inputs: names(doc.wires.filter((w) => w.to[0] === id).map((w) => w.to[1])),
    outputs: names(doc.wires.filter((w) => w.from[0] === id).map((w) => w.from[1])),
  };
}

/** Whether a wire from one box into another would go round, asked of the live graph. */
export function circleIn(graph, from, to, socket) {
  const doc = {
    boxes: graph._nodes.map((n) => ({ id: n.id, type: n.box.type })),
    wires: [...graph._links.values()].flatMap((l) => {
      const into = graph.getNodeById(l.target_id)?.inputs[l.target_slot];
      return into ? [{ from: [l.origin_id, ''], to: [l.target_id, into.name] }] : [];
    }),
  };
  return makesCircle(doc, from, to, socket);
}
