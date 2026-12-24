// The first view of the Workflows page: the saved workflows, and the starters to begin from. It
// draws what the core lists and says what was clicked; the page (pages/workflows.js) does it.

import { el, setHidden, setText } from '../dom.js';
import { svgIcon } from '../icons.js';
import { button } from '../settings/ui.js';
import { openPopover } from '../popover.js';
import { shortTime } from '../chat/historynote.js';
import { runFrom, isRunning } from './wfrun.js';

const ICONS = {
  add: ['M12 5v14M5 12h14'],
  import: ['M12 3v12M8 11l4 4 4-4', 'M5 20h14'],
  more: ['M6 12h.01M12 12h.01M18 12h.01'],
};

const count = (n, word, words = `${word}s`) => `${n} ${n === 1 ? word : words}`;

/** The line under a workflow's name. Pure. */
export function workflowFacts(w, now = new Date()) {
  if (w.state !== 'ok') return w.reason ?? 'It can’t be opened.';
  const parts = [count(w.boxes, 'box', 'boxes'), `changed ${shortTime(w.updatedAt, now)}`];
  if (w.lastRun) {
    const word = { done: 'ran', failed: 'failed', stopped: 'stopped' }[w.lastRun.outcome] ?? 'ran';
    parts.push(`${word} ${shortTime(w.lastRun.startedAt, now)}`);
  }
  return parts.join(' · ');
}

/** `on`: open(id), create(template or null), importFile(), act(what, workflow), deleteAll(), stop(). */
export function createHome({ on }) {
  const root = el('div', 'wf-home');
  const top = el('header', 'wf-home-top');
  const words = el('div', 'wf-home-words');
  words.append(
    el('h2', 'wf-home-title', 'Workflows'),
    el('p', 'wf-home-sub', 'Connect boxes with wires to build a job once and run it as often as you like. It all runs on this PC unless you pick a model on another one.'),
  );
  const add = button('', 'btn btn-primary');
  add.append(svgIcon(ICONS.add), 'New workflow');
  add.addEventListener('click', () => on.create(null));
  const bring = button('', 'btn');
  bring.append(svgIcon(ICONS.import), 'Import…');
  bring.title = 'Open a workflow file. Nothing in it runs until you say so.';
  bring.addEventListener('click', on.importFile);
  const bar = el('div', 'wf-home-actions');
  bar.append(bring, add);
  top.append(words, bar);

  const running = el('div', 'wf-home-running');
  running.setAttribute('role', 'status');
  running.hidden = true;

  const mine = el('section', 'wf-home-sec');
  mine.setAttribute('aria-label', 'Your workflows');
  const list = el('ul', 'wf-list');
  const none = el('p', 'wf-home-none', 'Nothing saved yet. Start with one of these, or with an empty canvas.');
  mine.append(el('h3', 'wf-home-h', 'Yours'), none, list);

  const starters = el('section', 'wf-home-sec');
  starters.setAttribute('aria-label', 'Starters');
  const cards = el('div', 'wf-cards');
  starters.append(el('h3', 'wf-home-h', 'Starters'), el('p', 'wf-home-sub', 'Each one opens as your own copy, ready to change.'), cards);

  const foot = el('div', 'wf-home-foot');
  const wipe = button('Delete all workflows…', 'btn btn-small btn-ghost');
  wipe.addEventListener('click', on.deleteAll);
  foot.append(wipe);
  root.append(top, running, mine, starters, foot);

  function menu(w, anchor) {
    const ok = w.state === 'ok';
    const items = [
      ok && ['rename', 'Rename'], ok && ['duplicate', 'Duplicate'], ok && ['export', 'Export to a file…'], ['delete', 'Delete…', 'danger'],
    ].filter(Boolean);
    openPopover({
      anchor,
      label: `Actions for ${w.name}`,
      className: 'wf-menu',
      groups: [{ options: items.map(([id, main, tone]) => ({ id, main, tone })) }],
      onPick(id, picker) {
        picker.close();
        on.act(id, w);
      },
    });
  }

  function row(w) {
    const li = el('li', 'wf-item');
    li.dataset.id = w.id;
    const open = button('', 'wf-item-open');
    open.append(el('span', 'wf-item-name', w.name));
    if (w.description) open.append(el('span', 'wf-item-about', w.description));
    open.append(el('span', w.state === 'ok' ? 'wf-item-facts' : 'wf-item-facts is-bad', workflowFacts(w)));
    open.disabled = w.state !== 'ok';
    open.addEventListener('click', () => on.open(w.id));
    const more = button('', 'icon-btn small wf-dots');
    more.append(svgIcon(ICONS.more));
    more.setAttribute('aria-label', `More for ${w.name}`);
    more.setAttribute('aria-haspopup', 'listbox');
    more.title = 'More';
    more.addEventListener('click', () => menu(w, more));
    li.append(open, more);
    return li;
  }

  function card(t) {
    const b = button('', 'wf-card-btn');
    b.append(el('span', 'wf-item-name', t.name), el('span', 'wf-item-about', t.description));
    const facts = el('span', 'wf-card-facts');
    facts.append(...(t.kinds ?? []).slice(0, 4).map((k) => el('span', 'tag', k)));
    b.append(facts);
    b.addEventListener('click', () => on.create(t));
    return b;
  }

  return {
    el: root,
    draw({ workflows, templates, running: snapshot }) {
      list.replaceChildren(...workflows.map(row));
      setHidden(none, workflows.length > 0);
      setHidden(foot, workflows.length < 2);
      cards.replaceChildren(...templates.map(card));
      this.showRun(runFrom(snapshot));
    },
    /** The run going on, whichever workflow it is of. */
    showRun(run) {
      const on_ = isRunning(run);
      setHidden(running, !on_);
      if (!on_) return;
      const text = el('span', null, `“${run.name}” is running${run.ask ? ' and waits for your answer' : run.paused ? ', paused while a game runs' : ''}.`);
      const show = button('Show', 'btn btn-small');
      show.addEventListener('click', () => on.open(run.workflow));
      const stop = button('Stop', 'btn btn-small');
      stop.addEventListener('click', on.stop);
      const key = text.textContent;
      if (running.dataset.key === key) return;
      running.dataset.key = key;
      running.replaceChildren(text, show, stop);
    },
    focus(id = null) {
      const items = [...list.querySelectorAll('.wf-item')];
      (items.find((li) => li.dataset.id === id)?.querySelector('.wf-item-open') ?? add).focus();
    },
    busy(state) {
      root.classList.toggle('is-busy', state);
      for (const b of [add, bring, ...cards.children]) b.disabled = state;
    },
    fail(text) {
      list.replaceChildren();
      setHidden(none, false);
      setText(none, text);
    },
  };
}
