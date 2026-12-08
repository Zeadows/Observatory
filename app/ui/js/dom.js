// Small DOM helpers shared by every page. Text only ever goes in through textContent, never as
// HTML. setText and setHidden write only when something changed, so an idle page does no
// layout work (the live-view rule).

/** The first element matching `sel` (inside `root`, the document by default). */
export const $ = (sel, root = document) => root.querySelector(sel);

/** A new element with an optional class and text. */
export function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined && text !== null) node.textContent = text;
  return node;
}

/** Writes text only when it changed. */
export function setText(node, text) {
  if (node.textContent !== text) node.textContent = text;
}

/** Shows or hides a node only when that changes (a missing node is ignored). */
export function setHidden(node, hidden) {
  if (node && node.hidden !== hidden) node.hidden = hidden;
}
