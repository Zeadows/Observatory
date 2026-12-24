// Labs › Workflows: the list of workflows, and the editor for one of them. This is the page's
// own work: opening, saving by itself, running and what a run says. The canvas is
// workflows/wfeditor.js, and the canvas library is loaded only when a workflow is opened.

import { $, el, setHidden, setText } from '../dom.js';
import { svgIcon } from '../icons.js';
import { announce } from '../announce.js';
import { openPopover } from '../popover.js';
import { button } from '../settings/ui.js';
import { confirmDialog, promptDialog, toast, unsavedDialog } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';
import { setLeaveGuard, unsavedChanged } from '../leaveguard.js';
import { indexCatalogue, saveDelay } from '../workflows/wfdoc.js';
import { wfCommand, wfKeyOf } from '../workflows/wfkeys.js';
import { applyRunEvent, isRunning, runFrom, runProgress, tookText } from '../workflows/wfrun.js';
import { createSources } from '../workflows/wfsources.js';
import { createEditor } from '../workflows/wfeditor.js';
import { createPanel } from '../workflows/wfpanel.js';
import { createHome } from '../workflows/wfhome.js';
import { reviewDialog, sentDialog, variablesDialog, wfShortcutsDialog, wfTextDialog } from '../workflows/wfdialogs.js';

const LITEGRAPH_SRC = '/vendor/litegraph/litegraph.es.js';
const WIDE = 900;

const ICONS = {
  back: ['M15 5l-7 7 7 7'],
  undo: ['M9 7l-5 5 5 5', 'M4 12h10a5 5 0 0 1 5 5v2'],
  redo: ['M15 7l5 5-5 5', 'M20 12H10a5 5 0 0 0-5 5v2'],
  add: ['M12 5v14M5 12h14'],
  run: ['M8 5l11 7-11 7z'],
  stop: ['M7 7h10v10H7z'],
  panel: ['M4 5h16v14H4z', 'M15 5v14'],
  more: ['M6 12h.01M12 12h.01M18 12h.01'],
};

export function startWorkflows(tauri, settings) {
  const page = $('.page[data-page="workflows"]');
  const invoke = (cmd, args = {}) => tauri.core.invoke(cmd, args);
  const failed = (what, err) => toast(`Could not ${what}. ${errorText(err)}`, { kind: 'error', timeout: 7000 });

  let active = false;
  let list = { workflows: [], templates: [], running: null };
  let catalogue = null;
  let sources = null;
  let editor = null;
  let panel = null;
  let doc = null; // { id, name, updatedAt } of the open workflow
  let runs = []; // its kept runs
  let live = null; // the core's last run, of whichever workflow
  let viewed = null; // an older run I chose to look at
  let problems = new Map();
  const given = new Map(); // workflow id → the values its last run started with

  // ---- the list ------------------------------------------------------------------------------

  const home = createHome({
    on: {
      open: (id) => openWorkflow(id),
      create,
      importFile,
      act,
      deleteAll,
      stop,
    },
  });
  page.append(home.el);

  async function loadHome() {
    try {
      list = await invoke('workflow_list');
      live = runFrom(list.running);
      home.draw(list);
    } catch (err) {
      home.fail(`Your workflows could not be read. ${errorText(err)}`);
    }
  }

  async function create(template) {
    home.busy(true);
    try {
      const made = await invoke('workflow_create', { name: template ? template.name : 'New workflow', template: template?.id ?? null });
      await showEditor(made);
      if (!template) editor.openAdd();
    } catch (err) {
      failed('make the workflow', err);
    } finally {
      home.busy(false);
    }
  }

  async function importFile() {
    home.busy(true);
    try {
      const made = await invoke('workflow_import');
      if (!made) return;
      await openWorkflow(made.id);
      const notes = [];
      if (made.choices) notes.push(`${made.choices === 1 ? 'One file, folder, chat or collection has' : `${made.choices} files, folders, chats or collections have`} to be chosen here again.`);
      if (made.unknown) notes.push(`${made.unknown === 1 ? 'One box is' : `${made.unknown} boxes are`} not known to this version and can’t run.`);
      toast(`“${made.name}” imported. Nothing in it has run. ${notes.join(' ')}`.trim(), { timeout: notes.length ? 9000 : 5000 });
    } catch (err) {
      failed('import that file', err);
    } finally {
      home.busy(false);
    }
  }

  async function act(what, w) {
    try {
      if (what === 'rename') {
        const name = await askName(w.name);
        if (name === null) return;
        await invoke('workflow_rename', { id: w.id, name });
      } else if (what === 'duplicate') {
        const made = await invoke('workflow_duplicate', { id: w.id });
        await loadHome();
        home.focus(made.id);
        return;
      } else if (what === 'export') {
        const made = await invoke('workflow_export', { id: w.id });
        if (made) toast(`Saved as ${made.name}. Paths, chats and collections are left out of the file.`);
        return;
      } else if (what === 'delete') {
        if (!(await confirmDelete(w.name))) return;
        await invoke('workflow_delete', { id: w.id });
      }
      await loadHome();
      home.focus(w.id);
    } catch (err) {
      failed(`${what} “${w.name}”`, err);
    }
  }

  const askName = (value) => promptDialog({ title: 'Rename this workflow', label: 'Name', value, confirmLabel: 'Rename', maxLength: 80 });
  const confirmDelete = (name) => confirmDialog({
    title: `Delete “${name}”?`, message: 'Its boxes and its kept runs are deleted. Files it saved stay. This can’t be undone.', confirmLabel: 'Delete', danger: true,
  });

  async function deleteAll() {
    const n = list.workflows.length;
    const sure = await confirmDialog({
      title: `Delete all ${n} workflows?`, message: 'Every workflow and its kept runs are deleted. Files they saved stay. This can’t be undone.', confirmLabel: 'Delete all', danger: true,
    });
    if (!sure) return;
    try {
      await invoke('workflow_delete_all');
      await loadHome();
      home.focus();
      toast('All workflows are deleted.');
    } catch (err) {
      failed('delete them', err);
    }
  }

  // ---- the editor's frame -----------------------------------------------------------------------

  const root = el('div', 'wf-editor');
  root.hidden = true;
  const bar = el('div', 'wf-top');
  bar.setAttribute('role', 'toolbar');
  bar.setAttribute('aria-label', 'Workflow');
  const iconButton = (label, icon, run, command) => {
    const b = button('', 'icon-btn');
    const keys = command ? wfKeyOf(command) : '';
    b.title = keys ? `${label} (${keys})` : label;
    b.setAttribute('aria-label', label);
    b.append(svgIcon(icon));
    b.addEventListener('click', run);
    return b;
  };
  const back = iconButton('All workflows', ICONS.back, () => goHome());
  const name = button('', 'wf-name');
  name.title = 'Rename';
  name.addEventListener('click', rename);
  const saved = el('span', 'wf-saved');
  const again = button('Try again', 'btn btn-small wf-saved-again');
  again.hidden = true;
  again.addEventListener('click', () => save());
  const undo = iconButton('Undo', ICONS.undo, () => editor.command('undo'), 'undo');
  const redo = iconButton('Redo', ICONS.redo, () => editor.command('redo'), 'redo');
  const addBox = button('', 'btn');
  addBox.append(svgIcon(ICONS.add), el('span', 'wf-btn-text', 'Add a box'));
  addBox.title = `Add a box (${wfKeyOf('add')})`;
  addBox.setAttribute('aria-label', 'Add a box');
  addBox.addEventListener('click', () => editor.openAdd({ anchor: addBox }));
  const status = el('div', 'wf-status');
  const statusText = el('span', 'wf-status-text');
  const statusShow = button('Show', 'btn btn-small');
  statusShow.addEventListener('click', () => {
    if (viewed) showRun(null);
    else if (live) openWorkflow(live.workflow);
  });
  status.append(statusText, statusShow);
  const runButton = button('', 'btn btn-primary');
  runButton.append(svgIcon(ICONS.run), el('span', '', 'Run'));
  runButton.title = `Run (${wfKeyOf('run')})`;
  runButton.addEventListener('click', () => run());
  const stopButton = button('', 'btn');
  stopButton.append(svgIcon(ICONS.stop), el('span', '', 'Stop'));
  stopButton.title = `Stop (${wfKeyOf('stop')})`;
  stopButton.addEventListener('click', stop);
  const panelButton = iconButton('Side panel', ICONS.panel, () => togglePanel(), 'panel');
  const more = iconButton('More', ICONS.more, () => openMore());
  more.classList.add('wf-dots');
  more.setAttribute('aria-haspopup', 'listbox');
  const gap = el('span', 'wf-top-gap');
  bar.append(back, name, saved, again, gap, status, undo, redo, addBox, runButton, stopButton, panelButton, more);
  const body = el('div', 'wf-body');
  const canvasHost = el('div', 'wf-canvas-host');
  const askCard = el('section', 'wf-ask');
  askCard.hidden = true;
  askCard.setAttribute('aria-label', 'The workflow asks you');
  canvasHost.append(askCard);
  body.append(canvasHost);
  root.append(bar, body);
  page.append(root);

  // Run, Save and Stop work from anywhere in the editor, undo from anything that isn't typed in.
  root.addEventListener('keydown', (e) => {
    if (e.defaultPrevented || !editor || !doc) return;
    const command = wfCommand(e);
    const typing = e.target.closest?.('input, textarea, select');
    if (['run', 'stop', 'save'].includes(command) || (['undo', 'redo'].includes(command) && !typing)) {
      e.preventDefault();
      editor.command(command);
    } else if (command === 'escape' && panel?.el.contains(e.target)) {
      e.preventDefault();
      editor.focus();
    }
  });

  function togglePanel(show = panel.el.hidden) {
    setHidden(panel.el, !show);
    panelButton.setAttribute('aria-pressed', String(show));
    if (show) panel.sync();
    editor.redraw();
  }

  function openMore() {
    const items = [
      ['rename', 'Rename'], ['duplicate', 'Duplicate'], ['export', 'Export to a file…'], ['abilities', 'What it can do'], ['help', 'Keyboard shortcuts', wfKeyOf('help')], ['delete', 'Delete…', null, 'danger'],
    ];
    openPopover({
      anchor: more,
      label: 'More',
      className: 'wf-menu',
      groups: [{ options: items.map(([id, main, tail, tone]) => ({ id, main, tail: tail ?? undefined, tone })) }],
      async onPick(id, picker) {
        picker.close();
        if (id === 'rename') await rename();
        else if (id === 'help') wfShortcutsDialog(() => editor.focus());
        else if (id === 'delete') await remove();
        else if (await save()) await withDoc(id);
      },
    });
  }

  async function withDoc(what) {
    try {
      if (what === 'abilities') {
        const { abilities } = await invoke('workflow_review', { id: doc.id });
        await reviewDialog({ name: doc.name, abilities, look: true });
      } else if (what === 'export') {
        await act('export', doc);
      } else {
        const made = await invoke('workflow_duplicate', { id: doc.id });
        await openWorkflow(made.id);
        toast(`This is “${made.name}” now.`);
      }
    } catch (err) {
      failed(what === 'abilities' ? 'read that' : 'copy it', err);
    }
  }

  async function rename() {
    const next = await askName(doc.name);
    if (next === null) return;
    try {
      const done = await invoke('workflow_rename', { id: doc.id, name: next });
      doc.name = done.name;
      doc.updatedAt = done.updatedAt;
      editor.setHead({ name: done.name });
      setText(name, doc.name);
    } catch (err) {
      failed('rename it', err);
    }
  }

  async function remove() {
    if (!(await confirmDelete(doc.name))) return;
    try {
      await saving;
      await invoke('workflow_delete', { id: doc.id });
      dirty = false;
      viewDirty = false;
      await goHome();
    } catch (err) {
      failed('delete it', err);
    }
  }

  // ---- open and close ------------------------------------------------------------------------------

  let starting = null;
  /** The editor, made once: the library, the catalogue and the canvas. */
  function ready() {
    starting ??= (async () => {
      const [lg, raw] = await Promise.all([import(LITEGRAPH_SRC), invoke('workflow_catalogue')]);
      catalogue = indexCatalogue(raw);
      sources = createSources({ invoke, settings, onChange: () => { editor?.redraw(); panel?.sync(); } });
      editor = createEditor({
        lg,
        host: canvasHost,
        catalogue,
        sources,
        runOf: (id) => shownRun()?.boxes.get(id) ?? null,
        problemOf: (id) => problems.get(id) ?? null,
        on: {
          changed: contentChanged,
          chooseAgain,
          looked: () => {
            viewDirty = true;
            later();
          },
          selection: () => panel.sync(),
          command: pageCommand,
          shown: showText,
        },
      });
      panel = createPanel({
        editor: () => editor,
        sources,
        shownRun,
        on: {
          runFrom: (id) => run(id),
          sent: showSent,
          shown: showText,
          history: () => runs,
          showRun,
          failed,
          close: () => {
            togglePanel(false);
            editor.focus();
          },
        },
      });
      body.append(panel.el);
      togglePanel(page.clientWidth > WIDE);
    })().catch((err) => {
      starting = null;
      throw err;
    });
    return starting;
  }

  async function openWorkflow(id) {
    try {
      if (doc?.id === id && !root.hidden) return;
      if (doc && !(await leaveDoc())) return;
      await showEditor(await invoke('workflow_get', { id }));
    } catch (err) {
      failed('open that workflow', err);
      if (!doc) await loadHome();
    }
  }

  async function showEditor(got) {
    setHidden(home.el, true);
    setHidden(root, false);
    try {
      await ready();
    } catch (err) {
      setHidden(root, true);
      setHidden(home.el, false);
      throw err;
    }
    doc = { id: got.workflow.id, name: got.workflow.name, updatedAt: got.workflow.updatedAt };
    runs = got.runs;
    viewed = null;
    problems = new Map();
    dirty = false;
    viewDirty = false;
    sources.setPicks(got.picks);
    panel.clear();
    editor.wake(active);
    editor.open(got.workflow);
    setText(name, doc.name);
    showSaved('saved');
    showButtons();
    panel.sync();
    editor.focus();
    sources.refresh();
    await catchUp();
  }

  /** Saves what is open. False: it could not be saved and I want to stay. */
  async function leaveDoc() {
    if (!doc) return true;
    editor.finish();
    if (await save()) return true;
    const answer = await unsavedDialog({ title: `“${doc.name}” is not saved`, message: `The last changes could not be saved. ${saveError}` });
    if (answer === 'save') return leaveDoc();
    if (answer !== 'discard') return false;
    dirty = false;
    viewDirty = false;
    unsavedChanged();
    showSaved('saved');
    return true;
  }

  async function goHome() {
    if (!(await leaveDoc())) return;
    const from = doc?.id ?? null;
    closeDoc();
    await loadHome();
    home.focus(from);
  }

  function closeDoc() {
    doc = null;
    viewed = null;
    editor?.wake(false);
    editor?.close();
    setHidden(askCard, true);
    askShown = null;
    setHidden(root, true);
    setHidden(home.el, false);
  }

  // ---- saving by itself --------------------------------------------------------------------------------

  let dirty = false; // something of the workflow
  let viewDirty = false; // only where I am looking
  let saving = null;
  let saveError = '';
  let timer = 0;
  let waitsSince = null; // the first change the next save is for

  function later() {
    clearTimeout(timer);
    waitsSince ??= Date.now();
    timer = setTimeout(save, saveDelay(waitsSince, Date.now()));
  }

  /** An edit takes the red words off the boxes it touched. The others are still wrong. */
  function contentChanged(touched) {
    dirty = true;
    if ([...touched].filter((id) => problems.delete(id)).length) editor.redraw();
    showSaved('unsaved');
    unsavedChanged();
    showButtons();
    panel.sync();
    later();
  }

  /** Pasted from another workflow: what was chosen there does not count here. */
  function chooseAgain(ids) {
    // After the edit itself is told, which is at the end of this event.
    setTimeout(() => {
      for (const id of ids) problems.set(id, 'Choose its file or folder again for this workflow.');
      editor.redraw();
    });
    toast(`${ids.length === 1 ? 'A pasted box needs its file or folder' : `${ids.length} pasted boxes need their files or folders`} chosen again. A choice counts only in the workflow it was made for.`, { timeout: 9000 });
  }

  /** Writes the workflow now if anything is not written. Resolves whether all of it is. */
  function save() {
    clearTimeout(timer);
    waitsSince = null;
    if (saving) return saving.then((ok) => (ok && (dirty || viewDirty) ? save() : ok));
    if (!doc || !(dirty || viewDirty)) return Promise.resolve(true);
    const about = doc;
    const loud = dirty;
    dirty = false;
    viewDirty = false;
    if (loud) showSaved('saving');
    saving = invoke('workflow_save', { workflow: editor.doc() }).then(({ updatedAt }) => {
      about.updatedAt = updatedAt;
      return true;
    }, (err) => {
      dirty ||= loud;
      saveError = errorText(err);
      return !loud; // where I was looking is not worth a word
    }).then((ok) => {
      saving = null;
      if (doc === about) showSaved(!ok ? 'failed' : dirty ? 'unsaved' : 'saved');
      unsavedChanged();
      return ok;
    });
    return saving;
  }

  function showSaved(state) {
    const text = { saved: 'Saved', unsaved: 'Unsaved changes', saving: 'Saving…', failed: 'Not saved' }[state];
    setText(saved, text);
    saved.dataset.state = state;
    saved.title = state === 'failed' ? saveError : '';
    setHidden(again, state !== 'failed');
    if (state === 'failed') announce(`The workflow could not be saved. ${saveError}`, { priority: 'assertive', key: 'wf-save' });
  }

  setLeaveGuard('workflows', { dirty: () => Boolean(doc) && (dirty || saving !== null), ask: leaveDoc });

  // ---- running ---------------------------------------------------------------------------------------------

  /** The run drawn on the canvas: an older one I chose, or the last one of this workflow. */
  function shownRun() {
    return viewed ?? (live && live.workflow === doc?.id ? live : null);
  }

  function showButtons() {
    if (!editor || !doc) return;
    undo.disabled = !editor.canUndo();
    redo.disabled = !editor.canRedo();
    const running = isRunning(live);
    const here = running && live.workflow === doc.id;
    setHidden(runButton, running);
    setHidden(stopButton, !running);
    runButton.disabled = editor.count() === 0;
    let text = '';
    let tone = '';
    if (viewed) {
      text = 'An earlier run';
    } else if (running && !here) {
      text = `“${live.name}” is running`;
    } else if (here && live.paused) {
      [text, tone] = ['Paused while a game runs', 'warn'];
    } else if (here && live.ask) {
      [text, tone] = ['Waiting for you', 'warn'];
    } else if (here) {
      const { done, of } = runProgress(live);
      [text, tone] = [`Running, ${done} of ${of}`, 'info'];
    } else if (live?.workflow === doc.id && live.outcome) {
      [text, tone] = {
        done: [`Finished in ${tookText(live.ms)}`, 'ok'], failed: ['Failed', 'bad'], stopped: ['Stopped', ''],
      }[live.outcome] ?? ['', ''];
    }
    setText(statusText, text);
    statusText.dataset.tone = tone;
    statusText.title = live?.outcome === 'failed' && !viewed && live.workflow === doc.id ? live.error ?? '' : '';
    setText(statusShow, viewed ? 'Back to now' : 'Show');
    setHidden(statusShow, !(viewed || (running && !here)));
    setHidden(status, !text);
  }

  let queued = false;
  /** Draws what a run says, at most once a frame. */
  function runChanged() {
    if (queued || !active) return;
    queued = true;
    requestAnimationFrame(() => {
      queued = false;
      if (!doc) {
        home.showRun(live);
        return;
      }
      showButtons();
      showAsk();
      editor.redraw();
      panel.sync();
    });
  }

  /** The run as the core has it now. */
  let catching = null;
  function catchUp() {
    catching ??= invoke('workflow_status').then((s) => { live = runFrom(s); }, () => {}).then(() => {
      catching = null;
      runChanged();
    });
    return catching;
  }

  async function run(from = null) {
    if (isRunning(live)) {
      toast(live.workflow === doc.id ? 'It is running already.' : `“${live.name}” is running. One runs at a time.`);
      return;
    }
    editor.finish();
    if (!editor.count()) return;
    problems = new Map();
    if (!(await save())) {
      toast('It could not be saved, so it did not run.', { kind: 'error' });
      return;
    }
    const about = doc;
    const boxes = editor.variables();
    let variables = {};
    if (boxes.length) {
      variables = await variablesDialog({ boxes, type: catalogue.byId.get('variable'), before: given.get(about.id) });
      if (!variables) return;
      given.set(about.id, variables);
    }
    try {
      let agreed = null;
      for (;;) {
        const answer = await invoke('workflow_run', { id: about.id, from, variables, agreed });
        if (doc !== about) return;
        if (answer.review) {
          agreed = await reviewDialog({ name: about.name, ...answer.review });
          if (!agreed) return;
          continue;
        }
        if (answer.problems) {
          showProblems(answer.problems);
          return;
        }
        viewed = null;
        announce('Running', { key: 'wf-run' });
        await catchUp();
        return;
      }
    } catch (err) {
      failed('run it', err);
      catchUp();
    }
  }

  function showProblems(found) {
    problems = new Map(found.filter((p) => p.box).map((p) => [p.box, p.message]));
    viewed = null;
    const first = found[0];
    if (first?.box) editor.select([first.box], { reveal: true });
    const where = first?.box ? `${editor.titleOf(first.box)}: ` : '';
    toast(`It can’t run yet. ${where}${first?.message ?? ''}${found.length > 1 ? ` (and ${found.length - 1} more, marked in red)` : ''}`, { kind: 'error', timeout: 8000 });
    editor.redraw();
    showButtons();
  }

  async function stop() {
    if (!isRunning(live)) return;
    stopButton.disabled = true;
    try {
      await invoke('workflow_stop');
    } catch (err) {
      failed('stop it', err);
    } finally {
      stopButton.disabled = false;
    }
  }

  async function onEvent(event) {
    const next = applyRunEvent(live, event);
    if (next.run) live = next.run;
    else if (active) {
      await catchUp();
      // What was on its way may be older than this event.
      if (live?.run === event.run && live.seq < event.seq) await catchUp();
    }
    if (!active) tellAway(event);
    if (event.type === 'done') {
      const mine = doc?.id === event.workflow;
      if (active && mine) {
        announce({ done: 'The workflow finished', failed: `The workflow failed. ${event.error ?? ''}`, stopped: 'The workflow stopped' }[event.outcome] ?? '', { key: 'wf-run' });
        if (event.outcome === 'failed' && event.error) toast(event.error, { kind: 'error', timeout: 7000 });
      }
      // The run is written a moment after it ends.
      if (mine) setTimeout(readRuns, 400);
    }
    runChanged();
  }

  /** On another page: only what needs me, or that it is over. */
  function tellAway(event) {
    const what = live?.run === event.run && live.name ? `“${live.name}”` : 'Your workflow';
    if (event.type === 'ask' && event.ask) toast(`${what} is waiting for your answer in Labs › Workflows.`, { timeout: 8000 });
    else if (event.type === 'done' && event.outcome === 'done') toast(`${what} finished.`);
    else if (event.type === 'done' && event.outcome === 'failed') toast(`${what} failed. ${event.error ?? ''}`, { kind: 'error', timeout: 8000 });
  }

  Promise.resolve(tauri.event?.listen?.('workflow-run', ({ payload }) => onEvent(payload))).catch(() => {});

  async function readRuns() {
    if (!doc) return;
    const about = doc;
    try {
      const got = await invoke('workflow_get', { id: about.id });
      if (doc !== about) return;
      runs = got.runs;
      panel.sync();
    } catch { /* the list stays as it was */ }
  }

  // -- looking at a run

  async function showRun(id) {
    if (!id || id === live?.run) {
      viewed = null;
    } else {
      try {
        viewed = runFrom(await invoke('workflow_record', { workflow: doc.id, run: id }));
      } catch (err) {
        failed('read that run', err);
        return;
      }
    }
    runChanged();
  }

  async function showSent(id) {
    try {
      const record = await invoke('workflow_record', { workflow: doc.id, run: shownRun().run });
      sentDialog(editor.titleOf(id), (record.requests ?? []).filter((r) => r.box === id));
    } catch (err) {
      failed('read what was sent', err);
    }
  }

  function showText(id) {
    const box = shownRun()?.boxes.get(id);
    if (typeof box?.shown === 'string') wfTextDialog(editor.titleOf(id), { text: box.shown, as: box.as, cut: box.cut === true });
  }

  // -- a box that asks me

  let askShown = null;
  function showAsk() {
    const ask = !viewed && live?.workflow === doc?.id ? live?.ask ?? null : null;
    if ((ask?.id ?? null) === askShown) return;
    const hadFocus = askCard.contains(document.activeElement);
    askShown = ask?.id ?? null;
    setHidden(askCard, !ask);
    askCard.replaceChildren();
    if (!ask) {
      if (hadFocus) editor.focus();
      return;
    }
    const approve = ask.kind === 'approve';
    askCard.append(el('h3', 'wf-ask-title', ask.title), el('p', 'wf-ask-question', ask.question || (approve ? 'Go on with this?' : 'What should it use?')));
    if (typeof ask.value === 'string' && !(ask.edit && !approve)) {
      const pre = el('pre', 'wf-ask-value', ask.value || '(empty)');
      pre.tabIndex = 0;
      pre.setAttribute('aria-label', 'What came in');
      askCard.append(pre);
      if (ask.cut) askCard.append(el('p', 'wf-small', 'Only the start is shown: it is very long.'));
    }
    let input = null;
    if (!approve) {
      input = el('textarea', 'set-textarea wf-text');
      input.rows = 4;
      input.value = ask.edit ? ask.value ?? '' : '';
      input.setAttribute('aria-label', ask.question || 'Your text');
      input.addEventListener('keydown', (e) => {
        if (e.key !== 'Enter' || !(e.ctrlKey || e.metaKey)) return;
        e.preventDefault();
        e.stopPropagation();
        answer(true);
      });
      askCard.append(input);
    }
    const buttons = el('div', 'wf-bar');
    const show = button('Show the box', 'btn btn-small btn-ghost');
    show.addEventListener('click', () => editor.select([ask.box], { reveal: true }));
    const no = button('No', 'btn');
    const yes = button(approve ? 'Yes' : 'Go on', 'btn btn-primary');
    async function answer(ok) {
      for (const b of [yes, no]) b.disabled = true;
      try {
        await invoke('workflow_answer', { ask: ask.id, yes: ok, text: input?.value ?? '' });
      } catch (err) {
        failed('answer', err);
        for (const b of [yes, no]) b.disabled = false;
      }
    }
    no.addEventListener('click', () => answer(false));
    yes.addEventListener('click', () => answer(true));
    buttons.append(show, el('span', 'wf-top-gap'), ...(approve ? [no] : []), yes);
    askCard.append(buttons);
    announce(`${ask.title} asks: ${ask.question}`, { priority: 'assertive', key: 'wf-ask' });
    // Never takes the focus from something being typed.
    if (!document.activeElement?.closest?.('input, textarea, dialog, .popover')) (input ?? yes).focus();
  }

  // ---- commands ------------------------------------------------------------------------------------------------

  function pageCommand(command, id) {
    switch (command) {
      case 'run': run(); break;
      case 'runFrom': run(id); break;
      case 'stop': stop(); break;
      case 'save': save().then((ok) => { if (ok) announce('Saved', { key: 'wf-save' }); }); break;
      case 'help': wfShortcutsDialog(() => editor.focus()); break;
      case 'panel': togglePanel(); break;
      case 'edit':
        togglePanel(true);
        panel.focus();
        break;
      case 'sent': showSent(id); break;
      default:
    }
  }

  return {
    async setActive(on) {
      active = on;
      if (!on) {
        editor?.finish();
        editor?.wake(false);
        if (doc) save();
        return;
      }
      if (!doc) {
        await loadHome();
        return;
      }
      editor.wake(true);
      sources.refresh();
      catchUp();
      // A backup, or deleting everything, may have changed it while I was away.
      const about = doc;
      try {
        const got = await invoke('workflow_get', { id: about.id });
        if (doc !== about || dirty || saving) return;
        if (got.workflow.updatedAt !== about.updatedAt) await showEditor(got);
        else {
          runs = got.runs;
          panel.sync();
        }
      } catch (err) {
        if (doc !== about) return;
        toast(`“${about.name}” can’t be opened any more. ${errorText(err)}`, { kind: 'error' });
        dirty = false;
        viewDirty = false;
        closeDoc();
        await loadHome();
      }
    },
    actions: [
      { id: 'workflows:new', label: 'Workflows: new workflow', hint: 'An empty canvas for boxes and wires', route: 'workflows',
        run: () => (doc ? goHome() : Promise.resolve()).then(() => { if (!doc) create(null); }) },
      { id: 'workflows:import', label: 'Workflows: import a file', hint: 'Nothing in it runs until you say so', route: 'workflows',
        run: () => importFile() },
    ],
  };
}
