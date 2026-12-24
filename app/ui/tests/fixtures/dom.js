// A small stand-in for the page, for tests of modules that build elements: a tree with classes,
// attributes, events that bubble, focus and simple selectors (tag, .class, [attr], [attr="v"],
// :not(…), descendants and commas). No layout and no HTML parsing.

class Classes {
  constructor(node) { this.node = node; }

  get #list() { return this.node.className.split(/\s+/).filter(Boolean); }

  contains(name) { return this.#list.includes(name); }

  add(...names) { this.node.className = [...new Set([...this.#list, ...names])].join(' '); }

  remove(...names) { this.node.className = this.#list.filter((n) => !names.includes(n)).join(' '); }

  toggle(name, on = !this.contains(name)) {
    if (on) this.add(name); else this.remove(name);
    return on;
  }
}

function matchesOne(node, simple) {
  const parts = simple.match(/:not\([^)]*\)|\[[^\]]+\]|[.#:]?[\w-]+/g) ?? [];
  return parts.every((part) => {
    if (part.startsWith(':not(')) return !matchesOne(node, part.slice(5, -1));
    if (part === ':disabled') return Boolean(node.disabled);
    if (part.startsWith('.')) return node.classList.contains(part.slice(1));
    if (part.startsWith('#')) return node.id === part.slice(1);
    if (part.startsWith('[')) {
      const [, name, value] = part.match(/^\[([\w-]+)(?:="([^"]*)")?\]$/);
      const own = name.startsWith('data-')
        ? node.dataset[name.slice(5).replace(/-(\w)/g, (_, c) => c.toUpperCase())]
        : name === 'open' ? (node.open ? '' : undefined) : node.attributes[name];
      return own !== undefined && (value === undefined || own === value);
    }
    return node.tagName === part.toUpperCase();
  });
}

export class FakeElement extends EventTarget {
  constructor(tag) {
    super();
    this.tagName = tag.toUpperCase();
    this.className = '';
    this.attributes = {};
    this.dataset = {};
    this.style = {};
    this.children = [];
    this.parentNode = null;
    this.hidden = false;
    this.disabled = false;
    this.value = '';
    this.classList = new Classes(this);
    this.offsetWidth = 100;
    this.scrollHeight = 100;
    this.text = '';
  }

  get textContent() { return this.text + this.children.map((c) => c.textContent).join(''); }

  set textContent(value) {
    this.replaceChildren();
    this.text = String(value);
  }

  get isConnected() { return document.body.contains(this); }

  get firstElementChild() { return this.children[0] ?? null; }

  setAttribute(name, value) { this.attributes[name] = String(value); }

  getAttribute(name) { return this.attributes[name] ?? null; }

  removeAttribute(name) {
    delete this.attributes[name];
    if (name === 'value') this.value = '';
  }

  insertBefore(node, before) {
    node.remove?.();
    const at = before ? this.children.indexOf(before) : this.children.length;
    this.children.splice(at, 0, node);
    node.parentNode = this;
    return node;
  }

  append(...nodes) {
    for (const node of nodes) this.insertBefore(typeof node === 'string' ? Object.assign(new FakeElement('#text'), { text: node }) : node, null);
  }

  prepend(...nodes) { for (const node of nodes.reverse()) this.insertBefore(node, this.children[0] ?? null); }

  replaceChildren(...nodes) {
    for (const child of [...this.children]) child.remove();
    this.text = '';
    this.append(...nodes);
  }

  remove() {
    const list = this.parentNode?.children;
    if (list) list.splice(list.indexOf(this), 1);
    this.parentNode = null;
  }

  contains(node) { return node === this || this.children.some((c) => c.contains(node)); }

  matches(selector) {
    return selector.split(',').some((one) => {
      const steps = one.trim().split(/\s+/);
      if (!matchesOne(this, steps.pop())) return false;
      let up = this.parentNode;
      while (steps.length && up) {
        if (matchesOne(up, steps.at(-1))) steps.pop();
        up = up.parentNode;
      }
      return !steps.length;
    });
  }

  querySelectorAll(selector) {
    return this.children.flatMap((c) => [...(c.matches(selector) ? [c] : []), ...c.querySelectorAll(selector)]);
  }

  querySelector(selector) { return this.querySelectorAll(selector)[0] ?? null; }

  closest(selector) { return this.matches(selector) ? this : this.parentNode?.closest?.(selector) ?? null; }

  click() { if (!this.disabled) this.dispatchEvent(new Event('click')); }

  focus() { document.activeElement = this; }

  select() {}

  reportValidity() { return !(Number(this.value) < Number(this.min) || Number(this.value) > Number(this.max)); }

  getBoundingClientRect() { return { left: 0, right: 100, top: 300, bottom: 330, width: 100, height: 30 }; }

  scrollIntoView() {}

  showModal() { this.open = true; }

  close() {
    this.open = false;
    this.dispatchEvent(new Event('close'));
  }
}

/** Puts a fake `document` and `window` in place; returns a function that puts the old ones back. */
export function installDom() {
  const before = { document: globalThis.document, window: globalThis.window, Node: globalThis.Node };
  const document = new EventTarget();
  globalThis.document = document;
  globalThis.window = Object.assign(new EventTarget(), { innerWidth: 1000, innerHeight: 800 });
  globalThis.Node = FakeElement;
  document.createElement = (tag) => new FakeElement(tag);
  document.createElementNS = (_, tag) => new FakeElement(tag);
  document.createTextNode = (text) => Object.assign(new FakeElement('#text'), { text });
  document.body = new FakeElement('body');
  document.activeElement = document.body;
  document.getElementById = (id) => document.body.querySelector(`#${id}`);
  document.querySelector = (selector) => document.body.querySelector(selector);
  document.getElementById = (id) => document.body.querySelector(`#${id}`);
  document.querySelectorAll = (selector) => document.body.querySelectorAll(selector);
  return () => Object.assign(globalThis, before);
}

/** Lets waiting promises and zero timers run. */
export const settle = async (times = 6) => {
  for (let i = 0; i < times; i += 1) await new Promise((resolve) => setTimeout(resolve, 0));
};

/** The button whose text is `text`, inside `root`. */
export const buttonNamed = (root, text) => root.querySelectorAll('button').find((b) => b.textContent === text);
