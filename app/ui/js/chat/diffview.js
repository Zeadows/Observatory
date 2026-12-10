// H2: a change's diff on the page (the ask card and the change dialog). One text node per
// line, coloured by kind through CSS classes; never HTML from the diff's text.

import { diffRows } from './difffmt.js';
import { el } from '../dom.js';

/** The diff of `change` (`{ kind, diff: { text } }`) as a scrolling, focusable block. */
export function diffView(change) {
  const pre = el('pre', 'preview-text diff-view');
  pre.tabIndex = 0;
  pre.setAttribute('aria-label', 'The change, line by line: lines starting with + are added, with - removed');
  const rows = diffRows(change?.diff?.text);
  if (!rows.length) {
    pre.append(el('span', 'diff-line diff-note', change?.kind === 'move' || change?.kind === 'mkdir'
      ? 'No file content changes.' : 'No lines change.'));
  }
  for (const r of rows) {
    pre.append(el('span', `diff-line diff-${r.kind}`, r.text), document.createTextNode('\n'));
  }
  return pre;
}
