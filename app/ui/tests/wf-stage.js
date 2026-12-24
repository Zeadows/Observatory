// The real workflow editor on the real canvas library, with just enough of a page around it to
// run under `node --test`. Nothing is drawn; letters are 6.5 wide.
import { readFileSync } from 'node:fs';

class Node_ extends EventTarget {
  constructor(tag) {
    super();
    Object.assign(this, { localName: tag, nodeName: tag.toUpperCase(), className: '', textContent: '', value: '', hidden: false, children: [], dataset: {}, attributes_: {} });
    this.style = { setProperty() {}, removeProperty() {} };
    this.classList = { add() {}, remove() {}, toggle() {}, contains: () => false };
    this.ownerDocument = globalThis.document;
    this.parentElement = null;
  }

  append(...list) {
    for (const x of list) {
      if (!(x instanceof Node_)) continue;
      x.parentElement = this;
      this.children.push(x);
    }
  }

  appendChild(x) { this.append(x); return x; }
  prepend(...list) { this.append(...list); }
  before() {}
  after() {}
  remove() {
    if (this.parentElement) this.parentElement.children = this.parentElement.children.filter((x) => x !== this);
    this.parentElement = null;
  }

  replaceChildren(...list) { this.children = []; this.append(...list); }
  setAttribute(k, v) { this.attributes_[k] = String(v); }
  getAttribute(k) { return this.attributes_[k] ?? null; }
  removeAttribute(k) { delete this.attributes_[k]; }
  hasAttribute(k) { return k in this.attributes_; }
  querySelector() { return null; }
  querySelectorAll() { return []; }
  closest() { return null; }
  matches() { return false; }
  contains(x) { return x === this || this.children.some((c) => c.contains(x)); }
  focus() { globalThis.document.activeElement = this; }
  blur() { this.dispatchEvent(new Event('blur')); }
  select() {}
  setSelectionRange() {}
  scrollIntoView() {}
  setPointerCapture() {}
  releasePointerCapture() {}
  hasPointerCapture() { return false; }
  showModal() { this.open = true; }
  close() { this.open = false; }
  getBoundingClientRect() { return { left: 0, top: 0, x: 0, y: 0, width: this.clientWidth, height: this.clientHeight, right: this.clientWidth, bottom: this.clientHeight }; }
  get clientWidth() { return SIZE.w; }
  get clientHeight() { return SIZE.h; }
  get isConnected() { return true; }
  get firstChild() { return this.children[0] ?? null; }
  getContext() {
    this.pen ??= new Proxy({ font: '', measureText: (s) => ({ width: s.length * 6.5 }), written: [], fillText(s) { this.written.push(s); }, isPointInStroke: () => false }, {
      get: (o, k) => (k in o ? o[k] : () => {}),
    });
    return this.pen;
  }
}

const SIZE = { w: 700, h: 640 };

function page() {
  const g = globalThis;
  const doc = new Node_('#document');
  Object.assign(doc, {
    createElement: (tag) => new Node_(tag), createElementNS: (_, tag) => new Node_(tag), createTextNode: () => null, createDocumentFragment: () => new Node_('#fragment'),
    getElementById: () => null, documentElement: new Node_('html'), head: new Node_('head'), body: new Node_('body'), activeElement: null,
  });
  doc.activeElement = doc.body;
  const win = new EventTarget();
  Object.assign(win, { document: doc, devicePixelRatio: 1, innerWidth: SIZE.w, innerHeight: SIZE.h, requestAnimationFrame: (f) => setTimeout(f, 0), setTimeout, clearTimeout });
  doc.defaultView = win;
  const more = {
    document: doc, window: win, devicePixelRatio: 1, innerWidth: SIZE.w, innerHeight: SIZE.h,
    requestAnimationFrame: win.requestAnimationFrame, cancelAnimationFrame: clearTimeout,
    getComputedStyle: () => ({ getPropertyValue: () => '' }),
    matchMedia: () => Object.assign(new EventTarget(), { matches: true }),
    ResizeObserver: class { observe() {} disconnect() {} },
    MutationObserver: class { observe() {} disconnect() {} },
    HTMLCanvasElement: Node_, HTMLElement: Node_, HTMLInputElement: class {}, Element: Node_, Node: Node_,
    Path2D: class { constructor() { return new Proxy(this, { get: () => () => {} }); } },
    addEventListener: win.addEventListener.bind(win), removeEventListener: win.removeEventListener.bind(win),
  };
  for (const [k, v] of Object.entries(more)) Object.defineProperty(g, k, { value: v, configurable: true, writable: true });
  for (const n of [doc.documentElement, doc.head, doc.body]) n.ownerDocument = doc;
  return doc;
}

export const fixture = (name) => JSON.parse(readFileSync(new URL(`./fixtures/${name}`, import.meta.url), 'utf8'));
export const starter = (name) => JSON.parse(readFileSync(new URL(`../../src-tauri/src/workflows/templates/${name}.json`, import.meta.url), 'utf8'));
/** Lets everything that waits for the end of the event happen. */
export const settle = () => new Promise((r) => { setTimeout(r, 5); });

/** An editor: { editor, canvas, graph, told, node(id), group(id), open(doc) }. */
export async function stageEditor() {
  const doc = page();
  const lg = await import('../vendor/litegraph/litegraph.es.js');
  const { createEditor } = await import('../js/workflows/wfeditor.js');
  const { indexCatalogue } = await import('../js/workflows/wfdoc.js');
  const catalogue = indexCatalogue(fixture('workflow-catalogue.json'));
  const host = doc.createElement('div');
  const told = { changed: [], again: [], commands: [] };
  const run = new Map();
  const editor = createEditor({
    lg, host, catalogue,
    sources: { known: { picks: {} }, describe: (_, value) => ({ text: String(value) }), openList() {}, pickPath: async () => null },
    runOf: (id) => run.get(id) ?? null,
    problemOf: () => null,
    on: {
      changed: (touched) => told.changed.push(touched), chooseAgain: (ids) => told.again.push(...ids), looked() {}, selection() {}, shown() {},
      command: (id, box) => told.commands.push([id, box]),
    },
  });
  const canvas = editor.element.data;
  const { graph } = canvas;
  const setting = (id, name) => catalogue.byId.get(graph.getNodeById(id).box.type).settings.find((s) => s.id === name);
  return {
    page: doc, editor, canvas, graph, told, run, catalogue,
    node: (id) => graph.getNodeById(id),
    group: (id) => graph._groups.find((g) => g.wid === id),
    /** Types into a setting: each text is what the field holds then; `done` ends the typing. */
    type: (id, name, text, done = false) => editor.setValue(id, setting(id, name), text, { live: !done }),
    /** The boxes and wires as a document has them. */
    facts() {
      const { boxes, wires, description } = editor.doc();
      return JSON.stringify([boxes, wires, description ?? '']);
    },
    async open(next) {
      editor.open(structuredClone(next));
      await settle();
    },
    /** A press of the mouse at a point of the canvas (CSS pixels). */
    async click(x, y) {
      // What drawing would have done: each box measured, and known to be on screen.
      for (const n of graph._nodes) n.updateArea(canvas.ctx);
      canvas.visible_nodes = [...graph._nodes];
      const send = (type, buttons) => editor.element.dispatchEvent(Object.assign(new Event(type, { cancelable: true }), {
        isPrimary: true, pointerId: 1, pointerType: 'mouse', button: type === 'pointermove' ? -1 : 0, buttons, clientX: x, clientY: y, offsetX: x, offsetY: y, pageX: x, pageY: y,
      }));
      send('pointermove', 0);
      send('pointerdown', 1);
      send('pointerup', 0);
      await settle();
    },
  };
}
