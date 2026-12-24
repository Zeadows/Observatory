// Library › Knowledge (S16): collections of files and folders on this PC that a chat may search.
// Create, rename, delete; add files or a folder; the state of every file; check for changes and
// index again; what was skipped and why; progress with Stop; the embedding model; the limits.
//
// Paths are never typed or sent from here: the system dialog runs in Rust. PDFs are the one thing
// the page reads for the core (chat/pdftext.js is the app's only PDF reader): the job names one by
// a one-time id, and the page hands its text back.
//
// Live-view rule: the cards are built once. A collection's rows are rebuilt only when its data
// changed, and keep what was open and focused; progress only rewrites its own line.

import { el, setText, setHidden } from '../dom.js';
import { button, card, row, note, showNote, resetButton } from './ui.js';
import { toast, confirmDialog, promptDialog } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';
import { extractPdfText } from '../chat/pdftext.js';
import { formatBytes, formatInt } from './prefs.js';
import {
  LIMITS, EMBEDDING_BYTES, plural, collectionLine, sortedFiles, sourceLine, sourceProblem, progressView,
  summaryText, checkText, embeddingView,
} from '../chat/knowledgefmt.js';

const FILES_SHOWN = 200;
const POLL_MS = 1500;
const PDF_LIMITS = { maxPages: 2000, maxChars: 2_000_000, timeoutMs: 120_000 };
const NAME_MAX = 80; // as the core (knowledge/store.rs)

/** Answers a job's request for a PDF's text. `extract` is the page's PDF reader. */
export async function readPdfFor(api, id, extract = extractPdfText) {
  try {
    const bytes = await api.knowledgePdfBytes(id);
    const { text, pages, truncated } = await extract(new Uint8Array(bytes), PDF_LIMITS);
    await api.knowledgePdfText(id, { text, pages, truncated }, null);
  } catch (err) {
    // The job waits for an answer: say why there is none (it may already have stopped).
    await api.knowledgePdfText(id, null, errorText(err)).catch(() => false);
  }
}

/**
 * Builds the section in `panel`. `settings` is the shared store, `pulls` the shared model download
 * (setup/pulls.js; null in tests without one). Returns { sync(), refresh(), focus(), create(),
 * stopFollowing() } (the last ends the reading of a job this page did not start).
 */
export function buildKnowledgeTab(panel, settings, { pulls = null, extract = extractPdfText } = {}) {
  const api = settings.api;
  let list = null; // knowledge_list's collections
  let loadError = null;
  let running = null; // { id, event, stopping, mine }: mine = this page started it
  let poll = 0;
  let embedding = null;
  const items = new Map(); // id → the collection's elements and state

  // ---- the collections --------------------------------------------------------------------
  const box = card(panel, 'Collections',
    'Files and folders on this PC that a chat may search. Turn a collection on for a chat with the Knowledge button on its message box: the passages that match your question are sent with it, and the reply lists them.');
  const bar = el('div', 'set-bar know-bar');
  bar.append(el('span', 'set-help', 'Observatory keeps the text and search data of what you add, on this PC. Your files are not changed or copied.'));
  const add = button('New collection', 'btn btn-small btn-primary');
  add.addEventListener('click', () => create());
  bar.append(add);
  const status = note(box);
  const empty = el('p', 'set-help know-empty', 'No collections yet. Make one, then add files or a folder to it.');
  const listEl = el('div', 'know-list');
  box.append(bar, empty, listEl);

  // ---- search by meaning ------------------------------------------------------------------
  const embedCard = card(panel, 'Search by meaning', 'An embedding model on this PC finds passages that mean the same in other words. It is never a cloud model. It runs in this PC’s Ollama, also when you chat with your own server; without it, search uses keywords.');
  const embedRow = row(embedCard, 'Embedding model', 'Checking…');
  const embedBtn = button('Install', 'btn btn-small');
  embedRow.control.append(embedBtn);
  embedBtn.hidden = true;
  embedBtn.addEventListener('click', () => {
    if (embeddingView(embedding).action === 'install') install();
    else window.dispatchEvent(new CustomEvent('observatory:local-ai-on'));
  });

  // ---- limits -----------------------------------------------------------------------------
  const limitsCard = card(panel, 'Knowledge limits', 'Lower limits apply the next time a collection is indexed.');
  let saving = false;
  const limits = LIMITS.map(([key, title, help, initial, min, max]) => {
    const field = row(limitsCard, title, `${help} Default ${formatInt(initial)}, from ${formatInt(min)} to ${formatInt(max)}.`);
    const input = el('input', 'set-number');
    input.type = 'number';
    input.min = String(min);
    input.max = String(max);
    input.step = '1';
    input.setAttribute('aria-label', title);
    field.control.append(input);
    input.addEventListener('change', () => {
      if (!input.reportValidity() || !input.value) {
        input.value = String(limitNow(key, initial));
        return;
      }
      saveLimits({ ...settings.current?.knowledgeLimits, [key]: Number(input.value) });
    });
    return { key, input, initial };
  });
  const limitsReset = resetButton('Reset knowledge limits', () => saveLimits(null));
  const limitsBar = el('div', 'set-bar');
  limitsBar.append(limitsReset.el);
  limitsCard.append(limitsBar);
  const limitNow = (key, initial) => settings.current?.knowledgeLimits?.[key] ?? initial;

  async function saveLimits(value) {
    saving = true;
    sync();
    try {
      await settings.save({ knowledgeLimits: value });
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
    saving = false;
    sync();
  }

  // ---- delete all -------------------------------------------------------------------------
  const allCard = card(panel, 'Delete all collections', 'Removes every collection and its search data. Your own files are not touched.');
  const allRow = row(allCard, 'Delete all collections', 'Chats keep the passages their replies already used.');
  const allBtn = button('Delete all…', 'btn btn-danger');
  allRow.control.append(allBtn);
  allBtn.addEventListener('click', async () => {
    const ok = await confirmDialog({
      title: 'Delete all collections?',
      message: `${plural(list?.length ?? 0, 'collection')} and the search data are deleted for good. Your own files are not touched.`,
      confirmLabel: 'Delete all', danger: true,
    });
    if (!ok) return;
    try {
      const n = await api.knowledgeDeleteAll();
      toast(`${plural(Number(n) || 0, 'collection')} deleted.`);
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
    changed();
  });

  // ---- reading ----------------------------------------------------------------------------
  let listToken = 0;
  async function readList() {
    const mine = ++listToken;
    try {
      const answer = await api.knowledgeList();
      if (mine !== listToken) return;
      list = answer?.collections ?? [];
      loadError = null;
      follow(answer?.job ?? null);
    } catch (err) {
      if (mine !== listToken) return;
      loadError = errorText(err);
    }
    render();
  }

  async function refresh() {
    readEmbedding();
    await readList();
    for (const item of items.values()) if (item.open) readDetail(item);
  }

  /** After a change here: read again, and tell the chat's chip. */
  function changed() {
    window.dispatchEvent(new CustomEvent('observatory:knowledge-changed'));
    return refresh();
  }

  let embedToken = 0;
  async function readEmbedding() {
    const mine = ++embedToken;
    const next = await api.knowledgeEmbedding().catch(() => null);
    if (mine !== embedToken || !next) return;
    embedding = next;
    renderEmbedding();
  }

  function renderEmbedding() {
    const v = embeddingView(embedding);
    setText(embedRow.help, v.text);
    setHidden(embedBtn, !v.action || (v.action === 'install' && !pulls));
    setText(embedBtn, v.action === 'localAi' ? 'Turn on Local AI' : `Install ${embedding?.model ?? ''}`);
    embedBtn.disabled = v.action === 'install' && Boolean(pulls?.current);
  }

  async function install() {
    const name = embedding?.model;
    if (!name || !pulls || pulls.current) return;
    const size = EMBEDDING_BYTES[name.replace(/:latest$/, '')] ?? null;
    const ok = await confirmDialog({
      title: 'Install this model?',
      message: `Ollama will contact ollama.com and its download servers to fetch ${name}${size ? ` (about ${formatBytes(size)})` : ''}. Its progress shows at the top of the window.`,
      confirmLabel: 'Install',
    });
    if (!ok || pulls.current) return;
    // The top bar shows progress, Cancel and the end of it.
    await pulls.start(name, size, { requireDiskCheck: Boolean(size) }).catch(() => null);
    readEmbedding();
  }
  pulls?.onChange(renderEmbedding);
  window.addEventListener('observatory:models-changed', () => readEmbedding());

  // ---- one job at a time ------------------------------------------------------------------

  /** Gives a waiting job its PDF's text, once per PDF: an event and a later read may both name it. */
  const answered = new Set();
  function answerPdf(event) {
    if (event?.type !== 'pdf' || answered.has(event.id)) return;
    answered.add(event.id);
    readPdfFor(api, event.id, extract);
  }

  /** Follows a job this page did not start (it was reloaded), until it ends. */
  function follow(job) {
    clearTimeout(poll);
    if (running?.mine) return;
    running = job ? { id: job.collection, event: job.status, stopping: running?.stopping ?? false, mine: false } : null;
    if (job) {
      answerPdf(job.status); // the page that was asked is gone
      poll = setTimeout(async () => {
        await readList();
        if (!running) refresh(); // it ended: read what it did
      }, POLL_MS);
    }
  }

  function onEvent(event) {
    answerPdf(event);
    if (!running?.mine) return;
    running.event = event;
    renderProgress();
  }

  /** Runs `call(onEvent)` as the job of collection `id`; `done(answer)` gives the line to show. */
  async function job(id, call, done, event = null) {
    if (running) {
      toast('Another collection is being indexed. Wait for it to finish, or stop it.', { kind: 'error' });
      return;
    }
    const item = items.get(id);
    clearTimeout(poll);
    running = { id, event, stopping: false, mine: true };
    say(item, null);
    render();
    try {
      const answer = await call(onEvent);
      const text = done(answer);
      if (item && answer) item.changes = false; // indexing answers an earlier check
      if (text) say(item, text.text, text.kind);
    } catch (err) {
      say(item, errorText(err), 'error');
    }
    running = null;
    await changed();
  }

  async function stop() {
    if (!running || running.stopping) return;
    running.stopping = true;
    renderProgress();
    await api.knowledgeCancel().catch(() => false);
  }

  const say = (item, text, kind = 'info') => {
    if (item) showNote(item.note, text, kind);
  };

  // ---- a collection -----------------------------------------------------------------------

  async function create() {
    const name = await promptDialog({ title: 'New collection', label: 'Name', confirmLabel: 'Create', maxLength: NAME_MAX });
    if (!name) return;
    try {
      const made = await api.knowledgeCreate(name);
      await changed();
      const item = items.get(made.id);
      if (item) {
        item.root.open = true;
        item.addFiles.focus();
      }
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
  }

  async function rename(item) {
    const name = await promptDialog({ title: 'Rename this collection', label: 'Name', value: item.data.name, maxLength: NAME_MAX });
    if (!name || name === item.data.name) return;
    try {
      await api.knowledgeRename(item.id, name);
    } catch (err) {
      say(item, errorText(err), 'error');
      return;
    }
    changed();
  }

  async function remove(item) {
    const ok = await confirmDialog({
      title: `Delete “${item.data.name}”?`,
      message: 'The collection and its search data are deleted for good. Your own files are not touched. Chats that use it stop searching it.',
      confirmLabel: 'Delete', danger: true,
    });
    if (!ok) return;
    try {
      await api.knowledgeDelete(item.id);
      toast(`“${item.data.name}” deleted.`);
    } catch (err) {
      say(item, errorText(err), 'error');
      return;
    }
    await changed();
    add.focus();
  }

  const addTo = (item, kind) => job(item.id, (ev) => api.knowledgeAdd(item.id, kind, ev), (answer) => {
    if (!answer) return null; // the dialog was closed
    const refused = (answer.refused ?? []).map((r) => `${r.path}: ${r.reason}`);
    const text = [answer.summary ? summaryText(answer.summary) : '', refused.length ? `Not added: ${refused.join(' ')}` : ''].filter(Boolean).join(' ');
    return { text, kind: refused.length || answer.summary?.failed ? 'warn' : 'info' };
  }, { type: 'choosing' });

  const index = (item, { source = null, all = false } = {}) => job(item.id, (ev) => api.knowledgeIndex(item.id, source, all, ev),
    (s) => ({ text: summaryText(s), kind: s.failed ? 'warn' : 'info' }));

  async function check(item) {
    say(item, 'Checking for changes…');
    item.check.disabled = true;
    try {
      const { text, changes } = checkText(await api.knowledgeCheck(item.id));
      say(item, text);
      item.changes = changes;
    } catch (err) {
      say(item, errorText(err), 'error');
    }
    renderItem(item);
    readDetail(item);
    if (item.changes) item.update.focus();
    else item.check.focus();
  }

  async function removeSource(item, source) {
    const ok = await confirmDialog({
      title: `Remove this ${source.kind === 'folder' ? 'folder' : 'file'}?`,
      message: `${source.path}\n\nIts passages are removed from the collection. The ${source.kind === 'folder' ? 'folder' : 'file'} itself is not touched.`,
      confirmLabel: 'Remove',
    });
    if (!ok) return;
    try {
      await api.knowledgeRemoveSource(item.id, source.id);
      say(item, null);
    } catch (err) {
      say(item, errorText(err), 'error');
    }
    await changed();
    item.addFiles.focus();
  }

  async function readDetail(item) {
    if (item.data.state !== 'ok') return;
    const mine = ++item.token;
    try {
      const detail = await api.knowledgeGet(item.id);
      if (mine !== item.token) return;
      item.detail = detail;
    } catch (err) {
      if (mine !== item.token) return;
      say(item, errorText(err), 'error');
    }
    renderSources(item);
  }

  function makeItem(id) {
    const root = el('details', 'know-item');
    root.dataset.id = id;
    const head = el('summary', 'know-head');
    const name = el('span', 'know-name');
    const line = el('span', 'set-help know-line');
    head.append(name, line);
    const body = el('div', 'know-body');
    const actions = el('div', 'set-buttons know-actions');
    const item = { id, root, name, line, actions, data: null, detail: null, open: false, token: 0, changes: false, sourcesKey: null };
    const act = (label, run, cls = 'btn btn-small') => {
      const b = button(label, cls);
      b.addEventListener('click', () => run(item));
      actions.append(b);
      return b;
    };
    item.addFiles = act('Add files…', (i) => addTo(i, 'file'));
    item.addFolder = act('Add folder…', (i) => addTo(i, 'folder'));
    item.check = act('Check for changes', check);
    item.update = act('Index changes', (i) => index(i), 'btn btn-small btn-primary');
    item.all = act('Index everything again', (i) => index(i, { all: true }));
    item.rename = act('Rename', rename);
    item.remove = act('Delete', remove);
    item.progress = el('div', 'know-progress');
    item.progressText = el('span', 'know-progress-text num');
    item.progressBar = el('progress', 'know-progress-bar');
    item.progressBar.max = 100;
    item.progressBar.setAttribute('aria-label', 'Indexing');
    item.stop = button('Stop', 'btn btn-small');
    item.stop.addEventListener('click', stop);
    item.progress.append(item.progressText, item.progressBar, item.stop);
    item.progress.hidden = true;
    item.note = note(body);
    item.note.setAttribute('role', 'status');
    item.sources = el('div', 'know-sources');
    body.prepend(actions, item.progress);
    body.append(item.sources);
    root.append(head, body);
    root.addEventListener('toggle', () => {
      item.open = root.open;
      if (root.open) readDetail(item); // every time: files may have changed since
    });
    items.set(id, item);
    return item;
  }

  function fileRow({ file, view }) {
    const li = el('li', 'know-file');
    li.dataset.state = view.state;
    const text = el('span', 'know-file-text');
    text.append(el('span', 'know-file-name', file.label), el('span', 'set-help', view.detail));
    li.append(text, el('span', `tag${view.tone === 'ok' ? '' : ' tag-warn'}`, view.label));
    return li;
  }

  function more(summary, nodes, key, opened) {
    const d = el('details', 'know-more');
    d.dataset.key = key;
    d.open = opened.has(key);
    const ul = el('ul', 'know-files');
    ul.append(...nodes);
    d.append(el('summary', null, summary), ul);
    return d;
  }

  function sourceNode(item, source, opened) {
    const node = el('section', 'know-source');
    const head = el('div', 'know-source-head');
    const text = el('div', 'set-row-text');
    text.append(el('div', 'set-path', source.path), el('div', 'set-help', sourceLine(source)));
    const buttons = el('div', 'set-buttons');
    const again = button('Index again', 'btn btn-small');
    again.dataset.key = `again:${source.id}`;
    again.setAttribute('aria-label', `Index ${source.path} again`);
    again.addEventListener('click', () => index(item, { source: source.id, all: true }));
    const gone = button('Remove', 'btn btn-small');
    gone.dataset.key = `remove:${source.id}`;
    gone.setAttribute('aria-label', `Remove ${source.path}`);
    gone.addEventListener('click', () => removeSource(item, source));
    buttons.append(again, gone);
    again.disabled = gone.disabled = Boolean(running);
    head.append(text, buttons);
    node.append(head);
    const problem = sourceProblem(source);
    if (problem) {
      const p = note(node);
      showNote(p, problem, 'warn');
    }
    const files = sortedFiles(source.files);
    if (files.length) {
      const rows = files.slice(0, FILES_SHOWN).map(fileRow);
      if (files.length > FILES_SHOWN) rows.push(el('li', 'set-help', `And ${formatInt(files.length - FILES_SHOWN)} more.`));
      node.append(more(plural(files.length, 'file'), rows, `files:${source.id}`, opened));
    }
    if (source.skippedTotal) {
      const rows = (source.skipped ?? []).map((s) => {
        const li = el('li', 'know-file');
        const t = el('span', 'know-file-text');
        t.append(el('span', 'know-file-name', s.path), el('span', 'set-help', s.reason));
        li.append(t);
        return li;
      });
      const left = source.skippedTotal - rows.length;
      if (left > 0) rows.push(el('li', 'set-help', `And ${formatInt(left)} more.`));
      node.append(more(`${formatInt(source.skippedTotal)} skipped, and why`, rows, `skipped:${source.id}`, opened));
    }
    return node;
  }

  function renderSources(item) {
    const sources = item.detail?.sources ?? [];
    const key = JSON.stringify([sources, Boolean(running)]);
    if (key === item.sourcesKey) return;
    item.sourcesKey = key;
    const opened = new Set([...item.sources.querySelectorAll('details[open]')].map((d) => d.dataset.key));
    const focused = item.sources.contains(document.activeElement) ? document.activeElement.dataset?.key : null;
    item.sources.replaceChildren(...(sources.length
      ? sources.map((s) => sourceNode(item, s, opened))
      : [el('p', 'set-help', 'Nothing here yet. Add files, or a folder: the text, Markdown, code and PDF files in it are indexed now.')]));
    if (focused) [...item.sources.querySelectorAll('button')].find((b) => b.dataset.key === focused)?.focus();
  }

  function renderItem(item) {
    const { data } = item;
    const ok = data.state === 'ok';
    setText(item.name, data.name);
    setText(item.line, collectionLine(data));
    item.root.dataset.state = data.state;
    const busy = Boolean(running);
    for (const b of [item.addFiles, item.addFolder, item.check, item.update, item.all, item.rename]) {
      b.disabled = busy;
      setHidden(b, !ok);
    }
    for (const b of [item.check, item.all]) setHidden(b, !ok || !data.sources);
    setHidden(item.update, !ok || !item.changes);
    item.remove.disabled = busy;
    if (ok) renderSources(item);
  }

  function renderProgress() {
    for (const item of items.values()) {
      const mine = running?.id === item.id;
      setHidden(item.progress, !mine);
      if (!mine) continue;
      const v = progressView(running.event);
      setText(item.progressText, running.stopping ? 'Stopping…' : v.text);
      if (v.pct === null) item.progressBar.removeAttribute('value');
      else item.progressBar.value = v.pct;
      item.stop.disabled = running.stopping;
    }
  }

  function render() {
    showNote(status, loadError ? `The collections could not be read. ${loadError}` : null, 'error');
    const rows = list ?? [];
    const ids = new Set(rows.map((c) => c.id));
    for (const [id, item] of items) {
      if (ids.has(id)) continue;
      item.root.remove();
      items.delete(id);
    }
    rows.forEach((data, i) => {
      const item = items.get(data.id) ?? makeItem(data.id);
      // Anything indexed since a check answers that check.
      if (item.data && item.data.updatedAt !== data.updatedAt) item.changes = false;
      item.data = data;
      renderItem(item);
      if (listEl.children[i] !== item.root) listEl.insertBefore(item.root, listEl.children[i] ?? null);
    });
    setHidden(empty, list === null || rows.length > 0);
    add.disabled = false;
    allBtn.disabled = !rows.length || Boolean(running);
    renderProgress();
  }

  function sync() {
    const disabled = !settings.current || saving;
    for (const { key, input, initial } of limits) {
      if (document.activeElement !== input) input.value = String(limitNow(key, initial));
      input.disabled = disabled;
    }
    limitsReset.show(limits.some(({ key, initial }) => limitNow(key, initial) !== initial));
    limitsReset.el.disabled = disabled;
  }

  render();
  sync();
  return { sync, refresh, create, focus: () => add.focus(), stopFollowing: () => clearTimeout(poll) };
}
