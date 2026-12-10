// S10: the facts box on Settings › Generation, right under the context control: what the model
// is (the Model tab's facts), how much context fits on the graphics card by Observatory's
// estimate, and a "How is this estimated?" disclosure. The wording is genfactsfmt.js; the
// warning for the chosen value goes in the context row's own note (pages/settings.js).
// Built once; `sync` only rewrites what changed. Text only, never HTML.

import { el, setText, setHidden } from '../dom.js';
import { factRows, estimateExplanation } from './genfactsfmt.js';

/**
 * Returns { el, sync(view) }. `view` is { status, name, details, size, est, estReason }: with
 * `status` set ("Reading model details…", a problem) the box shows only that line.
 */
export function buildGenFacts() {
  const box = el('div', 'gen-facts');
  box.setAttribute('aria-label', 'About this model');
  box.setAttribute('role', 'group');
  const head = el('div', 'gen-facts-head', 'About this model');
  const status = el('p', 'gen-facts-status');
  const list = el('dl', 'kv gen-facts-list');
  const rows = [];
  const how = el('details', 'gen-facts-how');
  const summary = el('summary', '', 'How is this estimated?');
  const howBody = el('div', 'gen-facts-how-body');
  how.append(summary, howBody);
  box.append(head, status, list, how);

  function rowAt(i) {
    while (rows.length <= i) {
      const dt = el('dt');
      const dd = el('dd');
      list.append(dt, dd);
      rows.push({ dt, dd });
    }
    return rows[i];
  }

  let howKey = '';
  function writeHow(paragraphs) {
    const key = paragraphs.join('\n');
    if (key === howKey) return;
    howKey = key;
    howBody.replaceChildren(...paragraphs.map((p) => el('p', '', p)));
  }

  return {
    el: box,
    sync({ status: line = null, name = null, details = null, size = null, est = null, estReason = null } = {}) {
      setText(head, name ? `About ${name}` : 'About this model');
      setHidden(status, !line);
      if (line) setText(status, line);
      setHidden(list, Boolean(line));
      setHidden(how, Boolean(line));
      if (line) return;
      const facts = factRows(name, details, size, est, { estReason });
      facts.forEach(([label, text, muted], i) => {
        const r = rowAt(i);
        setText(r.dt, label);
        setText(r.dd, text);
        r.dd.classList.toggle('muted', Boolean(muted));
        setHidden(r.dt, false);
        setHidden(r.dd, false);
      });
      for (let i = facts.length; i < rows.length; i += 1) {
        setHidden(rows[i].dt, true);
        setHidden(rows[i].dd, true);
      }
      writeHow(estimateExplanation(est, { size }));
    },
  };
}
