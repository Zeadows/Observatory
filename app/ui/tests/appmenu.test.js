import { test } from 'node:test';
import assert from 'node:assert/strict';
import { startAppMenu } from '../js/appmenu.js';

function menuDocument() {
  const document = new EventTarget();
  class Element extends EventTarget {
    children = [];
    style = {};
    attributes = {};
    isConnected = true;
    offsetLeft = 0;

    setAttribute(key, value) { this.attributes[key] = value; }
    append(...children) { this.children.push(...children); }
    replaceChildren(...children) { this.children = children; }
    contains(node) { return node === this || this.children.some((child) => child.contains(node)); }
    focus() { if (this.isConnected) document.activeElement = this; }
    get firstElementChild() { return this.children[0]; }
    set hidden(value) {
      if (value && this.contains(document.activeElement)) document.activeElement = document.body;
    }
  }
  const root = new Element();
  document.createElement = () => new Element();
  document.querySelector = (selector) => selector === '#app-menu' ? root : null;
  document.body = new Element();
  return { document, root, Element };
}

function key(target, name) {
  const event = new Event('keydown', { cancelable: true });
  Object.assign(event, { key: name });
  target.dispatchEvent(event);
}

test('F10 restores mouse-opened menu focus and drops stale keyboard-session focus', (t) => {
  const { document, root, Element } = menuDocument();
  globalThis.document = document;
  t.after(() => { delete globalThis.document; });
  startAppMenu({ current: null });
  const [file, edit, , , , popup] = root.children;
  const input = new Element();
  input.focus();
  key(document, 'F10');
  assert.equal(document.activeElement, file);
  key(root, 'Tab');
  input.focus();

  edit.dispatchEvent(new Event('click'));
  assert.equal(document.activeElement, popup.firstElementChild);
  key(document, 'F10');
  assert.equal(document.activeElement, edit);
  assert.equal(edit.attributes['aria-expanded'], 'false');

  input.focus();
  key(document, 'F10');
  key(root, 'ArrowDown');
  input.isConnected = false;
  key(document, 'F10');
  assert.equal(document.activeElement, file);
});
