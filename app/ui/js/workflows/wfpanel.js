// The editor's side panel. "Settings" shows what is selected as ordinary controls: every setting
// of a box (also the ones its box leaves out), where its inputs come from, and how its last run
// went. With nothing selected it is about the workflow: its description and its runs. "Run log"
// is what a run did, line by line. Everything the canvas can wire can be wired here with the
// keyboard alone.

import { el, setHidden, setText } from '../dom.js';
import { button, resetButton, toggle } from '../settings/ui.js';
import { shortTime } from '../chat/historynote.js';
import { numberText } from './wffield.js';
import { defaultOf, isDefault, settingValue } from './wfdoc.js';
import { isListed, isPicked } from './wfsources.js';
import { WF_COLOURS } from './wftheme.js';
import { WF_OUTCOMES, kindName, stateLine, tookText, wireCard } from './wfrun.js';

let serial = 0;
const nextId = () => `wf-field-${serial += 1}`;
const NOTHING = '\n';

/** `h:mm:ss` of a log line. */
const clock = (iso) => {
  const at = new Date(iso ?? '');
  return Number.isNaN(at.getTime()) ? '' : at.toLocaleTimeString('en-GB');
};

/**
 * `editor()` is the open editor, `sources` what settings can be chosen from, `shownRun()` the run
 * on the canvas, `on` what the page does: runFrom(id), sent(id), history() → [runs], showRun(run),
 * shown(id), failed(what, err), close().
 */
export function createPanel({ editor, sources, shownRun, on }) {
  const root = el('aside', 'wf-panel');
  root.setAttribute('aria-label', 'Details');
  const head = el('div', 'wf-panel-head');
  const tabs = el('div', 'wf-tabs');
  tabs.setAttribute('role', 'tablist');
  tabs.setAttribute('aria-label', 'Side panel');
  const pages = {};
  let open = 'box';
  const uid = nextId();
  for (const [id, label] of [['box', 'Settings'], ['log', 'Run log']]) {
    const tab = button(label, 'wf-tab');
    tab.id = `${uid}-${id}-tab`;
    tab.setAttribute('role', 'tab');
    tab.setAttribute('aria-controls', `${uid}-${id}`);
    const page = el('div', 'wf-panel-page');
    page.id = `${uid}-${id}`;
    page.setAttribute('role', 'tabpanel');
    page.setAttribute('aria-labelledby', tab.id);
    tab.addEventListener('click', () => showTab(id));
    tab.addEventListener('keydown', (e) => {
      if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return;
      e.preventDefault();
      showTab(open === 'box' ? 'log' : 'box');
      pages[open].tab.focus();
    });
    tabs.append(tab);
    pages[id] = { tab, page };
  }
  const shut = button('', 'icon-btn small wf-panel-close');
  shut.textContent = '×';
  shut.setAttribute('aria-label', 'Hide the side panel');
  shut.title = 'Hide the side panel (P)';
  shut.addEventListener('click', on.close);
  head.append(tabs, shut);
  root.append(head, pages.box.page, pages.log.page);

  function showTab(id) {
    open = id;
    for (const [key, { tab, page }] of Object.entries(pages)) {
      tab.setAttribute('aria-selected', String(key === id));
      tab.tabIndex = key === id ? 0 : -1;
      setHidden(page, key !== id);
    }
    if (id === 'log') drawLog(true);
  }

  const section = (parent, title) => {
    const s = el('section', 'wf-sec');
    if (title) s.append(el('h3', 'wf-sec-title', title));
    parent.append(s);
    return s;
  };

  // ---- settings of one box ---------------------------------------------------------------------

  let shown = null; // what the page is about: `box b1`, `group g1`, `many`, `none`
  let live = []; // functions that bring what is shown up to date

  /** A named control with its help and its reset. Returns the place for the control. */
  function field(parent, label, { help = '', id = null, reset = null } = {}) {
    const f = el('div', 'wf-f');
    const top = el('div', 'wf-f-head');
    const name = el(id ? 'label' : 'span', 'wf-f-label', label);
    if (id) name.htmlFor = id;
    top.append(name);
    if (reset) top.append(reset.el);
    const place = el('div', 'wf-f-control');
    f.append(top, place);
    if (help) f.append(el('p', 'wf-f-help', help));
    parent.append(f);
    return place;
  }

  function settingControl(parent, boxId, setting, now) {
    const set = (value, options) => editor().setValue(boxId, setting, value, options);
    const id = nextId();
    const reset = resetButton('Reset', () => {
      set(defaultOf(setting) ?? undefined);
      sync();
      parent.querySelector(`#${id}`)?.focus();
    });
    const first = sources.describe(setting, defaultOf(setting)).text;
    const inline = setting.field === 'toggle';
    const named = !inline && !isPicked(setting) && !isListed(setting);
    const place = field(parent, setting.label, { help: setting.help, id: named || setting.field === 'choice' ? id : null, reset });
    let show;
    if (setting.field === 'text' || setting.field === 'line') {
      const tall = setting.field === 'text';
      const input = el(tall ? 'textarea' : 'input', tall ? 'set-textarea wf-text' : 'set-input');
      if (tall) input.rows = 5; else input.type = 'text';
      input.id = id;
      input.placeholder = setting.hint ?? '';
      input.addEventListener('input', () => set(input.value, { live: true }));
      input.addEventListener('change', () => set(input.value));
      place.append(input);
      show = (value) => { if (document.activeElement !== input && input.value !== value) input.value = value; };
    } else if (setting.field === 'number' || setting.field === 'slider' || setting.field === 'optional') {
      const input = el('input', 'set-number');
      input.type = 'number';
      input.id = id;
      input.min = setting.min;
      input.max = setting.max;
      input.step = setting.step || 1;
      if (setting.field === 'optional') input.placeholder = 'Not set';
      let range = null;
      if (setting.field === 'slider') {
        range = el('input', 'wf-range');
        range.type = 'range';
        range.min = setting.min;
        range.max = setting.max;
        range.step = setting.step || 1;
        range.setAttribute('aria-label', setting.label);
        range.addEventListener('input', () => set(Number(range.value), { live: true }));
        place.append(range);
      }
      input.addEventListener('change', () => {
        const n = Number(input.value);
        if (input.value.trim() === '') set(undefined);
        else if (Number.isFinite(n)) set(n);
        editing = null;
        show(now());
      });
      place.append(input);
      show = (value) => {
        const text = value === null ? '' : numberText(setting, value);
        if (editing !== input && input.value !== text) input.value = text;
        if (range && Number(range.value) !== value) range.value = value;
      };
    } else if (setting.field === 'choice') {
      const select = el('select', 'set-select');
      select.id = id;
      for (const [value, name] of setting.options) {
        const o = el('option', null, name);
        o.value = value;
        select.append(o);
      }
      select.addEventListener('change', () => set(select.value));
      place.append(select);
      show = (value) => { if (select.value !== value) select.value = value; };
    } else if (inline) {
      const t = toggle(setting.label, (value) => set(value));
      t.input.id = id;
      place.append(t.el);
      show = (value) => { if (t.input.checked !== value) t.input.checked = value; };
    } else {
      const b = button('', 'btn wf-pick');
      const text = el('span', 'wf-pick-text');
      b.id = id;
      b.append(text);
      const path = el('p', 'wf-f-help wf-path');
      b.addEventListener('click', async () => {
        if (isPicked(setting)) {
          b.disabled = true;
          try {
            const pick = await sources.pickPath(setting);
            if (pick) set(pick);
          } catch (err) {
            on.failed('choose that', err);
          } finally {
            b.disabled = false;
            b.focus();
          }
        } else {
          sources.openList(setting, now(), b, (value) => set(value), () => {});
        }
      });
      if (isListed(setting)) b.setAttribute('aria-haspopup', 'listbox');
      place.append(b);
      if (isPicked(setting)) place.append(path);
      show = (value) => {
        const about = sources.describe(setting, value);
        setText(text, about.text);
        b.title = about.title ?? '';
        b.classList.toggle('is-missing', about.missing === true);
        b.setAttribute('aria-label', `${setting.label}: ${about.text}`);
        setText(path, isPicked(setting) ? about.title ?? '' : '');
        setHidden(path, !path.textContent);
      };
    }
    live.push(() => {
      const value = now();
      show(value);
      reset.show(!isDefault(setting, value), `Back to ${first || 'empty'}`);
    });
  }

  let editing = null; // the number box being typed in keeps what was typed
  root.addEventListener('input', (e) => { editing = e.target; });
  root.addEventListener('focusout', () => { editing = null; });

  function drawTitle(parent, id, label, value, max = 200) {
    const inputId = nextId();
    const place = field(parent, label, { id: inputId });
    const input = el('input', 'set-input wf-title');
    input.type = 'text';
    input.id = inputId;
    input.maxLength = max;
    input.addEventListener('input', () => editor().setTitle(id, input.value));
    place.append(input);
    live.push(() => { if (document.activeElement !== input) input.value = value(); });
  }

  function drawColours(parent, ids, value, none) {
    const place = field(parent, 'Colour');
    const list = el('div', 'wf-colours');
    list.setAttribute('role', 'group');
    list.setAttribute('aria-label', 'Colour');
    const choices = [...(none ? [['', 'No colour', null]] : []), ...WF_COLOURS].map(([id, name, token]) => {
      const b = button('', 'wf-colour');
      b.title = name;
      b.setAttribute('aria-label', name);
      if (token) b.style.setProperty('--wf-colour', `var(${token})`);
      else b.classList.add('is-none');
      b.addEventListener('click', () => editor().setColour(ids, id));
      list.append(b);
      return [id, b];
    });
    place.append(list);
    live.push(() => { for (const [id, b] of choices) b.setAttribute('aria-pressed', String(value() === id)); });
  }

  // -- where inputs come from

  function drawInputs(parent, boxId, box) {
    const s = section(parent, 'Inputs');
    const place = el('div', 'wf-inputs');
    s.append(place);
    let key = null;
    live.push(() => {
      const { inputs } = box();
      const from = inputs.map((i) => editor().wireInto(boxId, i.id));
      const next = JSON.stringify([inputs, from]);
      if (next === key) return;
      key = next;
      setHidden(s, !inputs.length);
      const held = place.contains(document.activeElement) ? document.activeElement.dataset.socket : null;
      place.replaceChildren(...inputs.map((input, i) => {
        const id = nextId();
        const row = el('div', 'wf-input');
        const label = el('label', 'wf-f-label', input.label);
        label.htmlFor = id;
        const kind = el('span', 'wf-kind', kindName(input.kind));
        kind.dataset.kind = input.kind;
        const select = el('select', 'set-select');
        select.id = id;
        select.dataset.socket = input.id;
        const option = (value, text) => {
          const o = el('option', null, text);
          o.value = value;
          return o;
        };
        const none = option(NOTHING, input.required ? 'Not wired (needed)' : 'Not wired');
        select.append(none);
        if (from[i]) {
          select.append(option(`${from[i].box}\n${from[i].socket}`, `${from[i].title} › ${from[i].label}`));
          select.selectedIndex = 1;
        }
        select.classList.toggle('is-missing', !from[i] && input.required);
        // Every box that could go there is worked out only when the list is about to open.
        let full = false;
        const fill = () => {
          if (full) return;
          full = true;
          const now = select.value;
          select.replaceChildren(none, ...editor().sourcesFor(boxId, input.id).map((o) => option(`${o.box}\n${o.socket}`, `${o.title} › ${o.label}`)));
          select.value = now;
        };
        select.addEventListener('pointerdown', fill);
        select.addEventListener('focus', fill);
        select.addEventListener('change', () => {
          const [fromBox, socket] = select.value.split('\n');
          editor().connect(fromBox || null, socket, boxId, input.id);
        });
        row.append(label, kind, select);
        return row;
      }));
      if (held) [...place.querySelectorAll('select')].find((x) => x.dataset.socket === held)?.focus();
    });
  }

  // -- the last run of a box

  function drawRun(parent, boxId, box) {
    const s = section(parent, 'Last run');
    const line = el('p', 'wf-state');
    const bar = el('div', 'wf-bar');
    const from = button('Run from here', 'btn btn-small');
    from.title = 'Run this box again, and what follows it';
    from.addEventListener('click', () => on.runFrom(boxId));
    const sent = button('What was sent', 'btn btn-small');
    sent.addEventListener('click', () => on.sent(boxId));
    const all = button('Read all of it', 'btn btn-small');
    all.addEventListener('click', () => on.shown(boxId));
    bar.append(from, sent, all);
    const values = el('div', 'wf-values');
    s.append(line, bar, values);
    let key = null;
    live.push(() => {
      const run = shownRun()?.boxes.get(boxId);
      const text = stateLine(run) || 'Not run yet';
      setText(line, text);
      line.dataset.state = run?.state ?? '';
      setHidden(sent, !run?.requests);
      setText(sent, run?.requests > 1 ? `What was sent (${run.requests})` : 'What was sent');
      setHidden(all, typeof run?.shown !== 'string');
      const outputs = run?.outputs ?? {};
      const streamed = run?.state === 'running' ? run.text ?? '' : '';
      const next = JSON.stringify([outputs, streamed.length, box().outputs]);
      if (next === key) return;
      key = next;
      const cards = box().outputs.filter((o) => outputs[o.id]).map((o) => valueCard(o.label, wireCard(o.kind, outputs[o.id])));
      if (streamed) cards.push(valueCard('Writing', { title: '', text: streamed }));
      values.replaceChildren(...cards);
    });
  }

  function valueCard(label, { title, text }) {
    const card = el('div', 'wf-value');
    const top = el('div', 'wf-value-head');
    top.append(el('span', 'wf-value-name', label), el('span', 'wf-value-kind', title));
    const pre = el('pre', 'wf-value-text', text ?? '');
    pre.tabIndex = 0;
    pre.setAttribute('aria-label', `${label}, value`);
    card.append(top, pre);
    return card;
  }

  // ---- what is selected ---------------------------------------------------------------------------

  function draw() {
    const { boxes, groups } = editor().selection();
    const page = pages.box.page;
    live = [];
    page.replaceChildren();
    if (boxes.length === 1 && !groups.length) {
      const [{ id, kind, type }] = boxes;
      const box = () => editor().selection().boxes[0];
      if (kind) page.append(el('p', 'wf-help', kind.help));
      else page.append(el('p', 'set-note set-note-warn', `This version of Observatory has no “${type}” box, so it can't run. Its settings are kept.`));
      const main = section(page);
      drawTitle(main, id, 'Name', () => box().title);
      for (const s of kind?.settings.filter((x) => !x.more) ?? []) settingControl(main, id, s, () => settingValue(s, box().settings));
      drawInputs(page, id, box);
      if (!kind?.still) drawRun(page, id, box);
      const more = kind?.settings.filter((x) => x.more) ?? [];
      if (more.length) {
        const d = el('details', 'wf-more');
        d.open = more.some((s) => !isDefault(s, box().settings[s.id]));
        d.append(el('summary', null, 'More settings'));
        page.append(d);
        const inside = el('section', 'wf-sec');
        d.append(inside);
        for (const s of more) settingControl(inside, id, s, () => settingValue(s, box().settings));
      }
      drawColours(section(page), [id], () => box().color, true);
    } else if (groups.length === 1 && !boxes.length) {
      const [{ id }] = groups;
      const group = () => editor().selection().groups[0];
      page.append(el('p', 'wf-help', 'A frame around boxes. Moving it moves what is inside. It changes nothing about a run.'));
      const main = section(page);
      drawTitle(main, id, 'Title', () => group().title);
      drawColours(main, [id], () => group().color, false);
    } else if (boxes.length + groups.length) {
      const ids = [...boxes, ...groups].map((x) => x.id);
      page.append(el('p', 'wf-help', `${[boxes.length && `${boxes.length} box${boxes.length === 1 ? '' : 'es'}`, groups.length && `${groups.length} group${groups.length === 1 ? '' : 's'}`].filter(Boolean).join(' and ')} selected.`));
      const s = section(page);
      drawColours(s, ids, () => [...boxes, ...groups].map((x) => x.color).find((c, i, all) => all.every((y) => y === c)) ?? null, !groups.length);
      const bar = el('div', 'wf-bar');
      for (const [command, label, cls] of [['duplicate', 'Duplicate', ''], ['group', 'Put a group around', ''], ['delete', 'Delete', '']]) {
        const b = button(label, `btn btn-small ${cls}`.trim());
        b.addEventListener('click', () => {
          editor().command(command);
          editor().focus();
        });
        bar.append(b);
      }
      s.append(bar);
    } else {
      drawWorkflow(page);
    }
    sync();
  }

  function drawWorkflow(page) {
    const main = section(page);
    const id = nextId();
    const place = field(main, 'About this workflow', { id });
    const about = el('textarea', 'set-textarea wf-text');
    about.id = id;
    about.rows = 3;
    about.maxLength = 1000;
    about.placeholder = 'What is it for?';
    about.addEventListener('input', () => editor().describe(about.value));
    place.append(about);
    const counts = el('p', 'wf-f-help');
    main.append(counts);
    live.push(() => {
      if (document.activeElement !== about) about.value = editor().description();
      const n = editor().count();
      setText(counts, n ? `${n} box${n === 1 ? '' : 'es'}. Click one to see its settings.` : 'No boxes yet. Double-click the canvas, or press A on it, to add one.');
    });
    const past = section(page, 'Runs');
    const list = el('ul', 'wf-runs');
    const none = el('p', 'wf-f-help', 'No runs yet. The last ones are kept here, with what was sent to models.');
    past.append(none, list);
    let key = null;
    live.push(() => {
      const runs = on.history();
      const now = shownRun()?.run ?? null;
      const next = JSON.stringify([runs, now]);
      if (next === key) return;
      key = next;
      setHidden(none, runs.length > 0);
      list.replaceChildren(...runs.map((r) => {
        const li = el('li');
        const b = button('', 'wf-run');
        b.setAttribute('aria-pressed', String(r.run === now));
        const ms = new Date(r.finishedAt) - new Date(r.startedAt);
        const top = el('span', 'wf-run-main', `${shortTime(r.startedAt)} · ${WF_OUTCOMES[r.outcome] ?? 'Not finished'}`);
        top.dataset.outcome = r.outcome ?? '';
        const facts = [Number.isFinite(ms) ? tookText(ms) : '', r.requests ? `${r.requests} request${r.requests === 1 ? '' : 's'}` : ''].filter(Boolean).join(' · ');
        b.append(top, el('span', 'wf-run-sub', r.error || facts));
        b.title = 'Show this run on the canvas';
        b.addEventListener('click', () => on.showRun(r.run));
        li.append(b);
        return li;
      }));
    });
  }

  // ---- the log --------------------------------------------------------------------------------------

  const logList = el('ol', 'wf-log');
  logList.tabIndex = 0;
  logList.setAttribute('aria-label', 'Run log');
  const logNone = el('p', 'wf-help', 'Nothing yet. What a run does is written here, line by line.');
  const logHead = el('p', 'wf-f-help');
  pages.log.page.append(logHead, logNone, logList);
  let logOf = null;
  let logSeen = 0; // lines drawn, counted from the run's first

  function drawLog(toEnd = false) {
    const run = shownRun();
    setHidden(logNone, Boolean(run?.log.length));
    if ((run?.run ?? null) !== logOf) {
      logOf = run?.run ?? null;
      logSeen = run?.logDropped ?? 0;
      logList.replaceChildren();
    }
    const text = !run ? '' : `Started ${shortTime(run.startedAt)}${run.outcome ? ` · ${WF_OUTCOMES[run.outcome] ?? run.outcome}${typeof run.ms === 'number' ? ` after ${tookText(run.ms)}` : ''}` : ''}${run.logDropped ? ` · the first ${run.logDropped} lines are not kept` : ''}`;
    setText(logHead, text);
    setHidden(logHead, !text);
    if (!run) return;
    const atEnd = toEnd || logList.scrollHeight - logList.scrollTop - logList.clientHeight < 30;
    const all = run.logDropped + run.log.length;
    const fresh = run.log.slice(Math.max(0, logSeen - run.logDropped));
    if (fresh.length) {
      logSeen = all;
      logList.append(...fresh.map(logLine));
      while (logList.children.length > run.log.length) logList.firstElementChild.remove();
    }
    if (atEnd) logList.scrollTop = logList.scrollHeight;
  }

  function logLine(line) {
    const li = el('li', 'wf-log-line');
    li.dataset.level = line.level;
    li.append(el('span', 'wf-log-time', clock(line.at)));
    const words = el('span', 'wf-log-text');
    if (line.box) {
      const b = button(editor().titleOf(line.box), 'btn-link wf-log-box');
      b.title = 'Show this box';
      b.addEventListener('click', () => editor().select([line.box], { reveal: true }));
      words.append(b, ' ');
    }
    words.append(line.text);
    li.append(words);
    return li;
  }

  // ---- keeping up --------------------------------------------------------------------------------------

  const about = () => {
    const { boxes, groups } = editor().selection();
    if (!boxes.length && !groups.length) return 'none';
    return [...boxes.map((b) => `${b.id} ${b.type}`), ...groups.map((g) => g.id)].join('\n');
  };

  /** Brings everything up to date; draws anew only when it is about something else now. */
  function sync() {
    if (root.hidden || !editor()) return;
    const now = about();
    if (now !== shown) {
      shown = now;
      draw();
      return;
    }
    for (const f of live) f();
    if (open === 'log') drawLog();
  }

  showTab('box');

  return {
    el: root,
    sync,
    showTab,
    /** Another workflow is open: nothing drawn is about it. */
    clear() {
      shown = null;
      logOf = null;
      logSeen = 0;
      logList.replaceChildren();
    },
    /** To the first control of what is selected. */
    focus() {
      showTab('box');
      sync();
      (pages.box.page.querySelector('.wf-sec textarea, .wf-sec .wf-pick, .wf-sec select, .wf-sec input:not(.wf-title)') ?? pages.box.page.querySelector('input, textarea, button'))?.focus();
    },
  };
}
