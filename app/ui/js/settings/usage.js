// Settings > Usage: disk space of what Observatory keeps and of the models, and tokens and time
// per model from the statistics saved with every reply. Ported in spirit from LOCAL
// (public/js/settings/usage.js); the differences are in app/src-tauri/src/data/usage.rs
// (CPU, memory and GPU are on the Monitor page; totals cover every saved chat, not just this
// session; the models folder is Ollama's default unless the owner names another).
// The chosen models folder is kept in settings.json (`modelsFolder`) since S1b, so backup and
// reset reach it; it used to live only in localStorage (moved over once by migrate.js).
//
// Every number says where it came from: the folder it measured, how many chat files were read.
// The core measures off the UI thread and keeps the result for a minute ("Measure again" reads
// the folders now). Built once; each refresh only rewrites text.

import { formatBytes, formatInt } from './prefs.js';
import { durationText, folderText, measuredText, modelRows, repliesSourceText, sinceText, parentFolder, cellText, isIncomplete, unansweredText, evalUnmeasured, speedCell } from './datafmt.js';
import { pathButtons } from './paths.js';
import { chatIcon } from '../chat/view.js';
import { errorText, modelDisplayName } from '../chat/chatfmt.js';
import { toast } from '../chat/dialog.js';
import { el, setText, setHidden } from '../dom.js';
import { card, row, button, note, showNote } from './ui.js';

/**
 * Builds the Usage tab in `panel`. `api` is settings/store.js's, `settings` the shared settings
 * (the chosen models folder is its `modelsFolder`). Returns { refresh(fresh) } (called when
 * the tab is shown).
 */
export function startUsageTab(panel, api, settings) {
  let loading = false;
  /** The saved models folder, '' for Ollama's default. */
  const modelsDir = () => settings?.current?.modelsFolder ?? '';

  // ---- disk space -------------------------------------------------------------------------
  const disk = card(panel, 'Disk space',
    'What each folder holds on this PC, measured when you open this tab.');
  const diskNote = note(disk);
  // Each row: its size, and under the label the path (with Open folder and Copy path) and
  // what it holds. Built once; show() only rewrites the text.
  const folderRow = (label) => {
    const r = row(disk, label, '');
    r.row.classList.add('usage-row');
    const size = el('span', 'usage-size num', '–');
    r.control.append(size);
    const line = el('span', 'path-line');
    const code = el('code', 'usage-path', '');
    const extra = el('span', 'usage-extra', '');
    const buttons = pathButtons(api);
    line.append(code, buttons.el);
    r.help.replaceChildren(line, extra);
    return { r, size, code, extra, buttons };
  };
  const rows = {
    chats: folderRow('Chats'),
    uploads: folderRow('Attached files'),
    knowledge: folderRow('Knowledge collections'),
    workflows: folderRow('Workflows'),
    memory: folderRow('Memory'),
    settings: folderRow('Settings'),
    checkpoints: folderRow('Undo records'),
    vectors: folderRow('Search vectors'),
    caches: folderRow('Command caches'),
    logs: folderRow('Log files'),
    models: folderRow('Models (Ollama)'),
  };
  const clearCaches = button('Clear', 'btn btn-small');
  clearCaches.setAttribute('aria-label', 'Clear command caches');
  rows.caches.r.control.append(clearCaches);
  clearCaches.addEventListener('click', async () => {
    clearCaches.disabled = true;
    try {
      const { cleared } = await api.commandCachesClear();
      toast(cleared ? 'Command caches cleared.' : 'A command is running. Its caches will be cleared when it ends.');
      await refresh(true);
    } catch (err) {
      showNote(diskNote, errorText(err), 'error');
    }
    clearCaches.disabled = false;
  });
  const diskBar = el('div', 'set-bar');
  const measured = el('span', 'set-help usage-measured');
  const again = button('', 'btn btn-small');
  again.append(chatIcon('refresh'), el('span', '', 'Measure again'));
  again.addEventListener('click', () => refresh(true));
  diskBar.append(measured, again);
  disk.append(diskBar);

  // ---- models folder (customisable, with its default and a reset) -------------------------
  const mf = card(panel, 'Models folder',
    'Where Ollama keeps its models, for the size above. Observatory never reads Windows settings or environment variables to find it, so name it here if you moved it.');
  const mfRow = row(mf, 'Folder', '');
  mfRow.row.classList.add('set-row-wide');
  const mfInput = el('input', 'set-input');
  mfInput.type = 'text';
  mfInput.spellcheck = false;
  mfInput.setAttribute('aria-label', 'Models folder');
  mfInput.value = modelsDir();
  let editing = false;
  mfRow.control.append(mfInput);
  const mfBar = el('div', 'set-bar');
  const mfState = el('span', 'set-help');
  const mfReset = button('Use the default');
  const mfSave = button('Save', 'btn btn-primary');
  mfBar.append(mfState, mfReset, mfSave);
  mf.append(mfBar);
  const mfNote = note(mf);

  function syncModelsDir(usage) {
    const def = usage?.models_dir_default ?? null;
    mfInput.placeholder = def ?? 'For example D:\\Ollama\\models';
    setText(mfRow.help, def ? `Default: ${def}` : 'Default: not known (no user folder)');
    if (!editing && document.activeElement !== mfInput) mfInput.value = modelsDir();
    const typed = mfInput.value.trim();
    setText(mfState, modelsDir() ? 'Using the folder you chose' : 'Using the default');
    mfSave.disabled = typed === modelsDir();
    setHidden(mfReset, !modelsDir() && !typed);
  }
  mfInput.addEventListener('input', () => { editing = true; showNote(mfNote, ''); syncModelsDir(last); });
  mfInput.addEventListener('keydown', (e) => { if (e.key === 'Enter') saveModelsDir(mfInput.value.trim()); });
  mfSave.addEventListener('click', () => saveModelsDir(mfInput.value.trim()));
  mfReset.addEventListener('click', () => {
    mfInput.value = '';
    saveModelsDir('');
  });

  async function saveModelsDir(value) {
    try {
      // Checked by the core (a full folder path) before it is saved in settings.json.
      await settings.save({ modelsFolder: value });
      editing = false;
      mfInput.value = modelsDir();
      showNote(mfNote, '');
      show(await api.usage(true));
    } catch (err) {
      showNote(mfNote, errorText(err), 'error');
    }
    syncModelsDir(last);
  }

  // ---- tokens and time per model ------------------------------------------------------------
  const tk = card(panel, 'Tokens and time per model');
  const tkSource = el('p', 'set-desc');
  tk.append(tkSource);
  // M2: when some chat files (or the whole folder) could not be read, say so above the totals.
  const tkNote = note(tk);
  const tkBody = el('div', 'usage-models');
  tk.append(tkBody);

  const side = card(panel, 'Side chat',
    'Side replies are never saved, so they are counted here in memory, using the counts the model’s server gave, and reset when Observatory closes.');
  const sideDesc = side.querySelector('.set-desc');
  const SIDE_DESC = sideDesc.textContent;
  const sideBody = el('div', 'usage-models');
  side.append(sideBody);

  function table(head, bodyRows, footRow) {
    const t = el('table', 'usage-table');
    const thead = el('thead');
    const tr = el('tr');
    for (const [i, text] of head.entries()) tr.append(el('th', i ? 'num' : '', text));
    thead.append(tr);
    const tbody = el('tbody');
    const addRow = (cells, parent, cls) => {
      const r = el('tr', cls);
      for (const [i, cell] of cells.entries()) {
        const td = el('td', i ? 'num' : 'usage-model');
        if (cell && typeof cell === 'object') td.append(cell);
        else td.textContent = cell;
        r.append(td);
      }
      parent.append(r);
    };
    for (const cells of bodyRows) addRow(cells, tbody);
    t.append(thead, tbody);
    if (footRow) {
      const tfoot = el('tfoot');
      addRow(footRow, tfoot, 'usage-total');
      t.append(tfoot);
    }
    const wrap = el('div', 'usage-table-wrap');
    wrap.append(t);
    return wrap;
  }

  // A total that leaves out requests that came back without a count says so (never shown as complete).
  const modelCells = (m, label = modelDisplayName(m.model)) => [
    label,
    formatInt(m.replies),
    cellText(formatInt(m.prompt_tokens), m.input_unmeasured),
    cellText(formatInt(m.output_tokens), m.output_unmeasured),
    cellText(durationText(m.eval_ms), evalUnmeasured(m)),
    speedCell(m),
  ];
  const HEAD = ['Model', 'Replies', 'Tokens read', 'Tokens written', 'Time writing', 'Tokens/s'];

  let last = null;
  function show(u) {
    last = u;
    const f = u.folders;
    // `folder`: what Open folder shows (null when it isn't there yet); `path` is what Copy copies.
    const line = (r, text, path, extra, folder) => {
      setText(r.size, text);
      setText(r.code, path);
      setText(r.extra, extra ?? '');
      r.buttons.set(path, folder);
    };
    const opens = (folder) => (folder.exists ? folder.path : null);
    line(rows.chats, folderText(f.chats), f.chats.path, 'one file per chat', opens(f.chats));
    line(rows.uploads, folderText(f.uploads), f.uploads.path, 'files attached to messages', opens(f.uploads));
    if (f.knowledge) line(rows.knowledge, folderText(f.knowledge), f.knowledge.path, 'text and search data of your collections; in backups', opens(f.knowledge));
    setHidden(rows.knowledge.r.row, !f.knowledge);
    if (f.workflows) line(rows.workflows, folderText(f.workflows), f.workflows.path, 'your workflows and what their last runs did; in backups', opens(f.workflows));
    setHidden(rows.workflows.r.row, !f.workflows);
    if (f.memory) line(rows.memory, folderText(f.memory), f.memory.path, 'your saved notes; in backups', opens(f.memory));
    setHidden(rows.memory.r.row, !f.memory);
    line(rows.settings, u.settings_file.exists ? formatBytes(u.settings_file.bytes) : 'Not saved yet',
      u.settings_file.path, 'the settings file', parentFolder(u.settings_file.path));
    // M3: older builds' answers have no such folders.
    if (f.checkpoints) line(rows.checkpoints, folderText(f.checkpoints), f.checkpoints.path, 'copies of files from before the model changed them; not in backups', opens(f.checkpoints));
    if (f.vectors) line(rows.vectors, folderText(f.vectors), f.vectors.path, 'workspace search data, rebuilt when needed; not in backups', opens(f.vectors));
    setHidden(rows.checkpoints.r.row, !f.checkpoints);
    setHidden(rows.vectors.r.row, !f.vectors);
    // Only Linux keeps any.
    if (f.commandCaches) line(rows.caches, folderText(f.commandCaches), f.commandCaches.path, 'what programs that Coding ran keep to be faster next time; not in backups', null);
    setHidden(rows.caches.r.row, !f.commandCaches);
    line(rows.logs, folderText(f.logs), f.logs.path, null, opens(f.logs));
    line(rows.models, f.models.path ? folderText(f.models) : 'unknown', f.models.path || '(no folder)',
      u.models_dir_source === 'chosen' ? 'the folder you chose' : 'Ollama’s default folder', f.models.path ? opens(f.models) : null);
    setText(measured, measuredText(u));

    const r = u.replies;
    setText(tkSource, repliesSourceText(r));
    // A reply Ollama never answered is not a gap in the totals: a plain note, not a warning.
    const gap = r.complete === false
      ? (r.problem ?? 'Some chat files could not be read, so these totals are incomplete.')
      : isIncomplete(r.totals) ? 'Some requests came back without token counts (often a stopped reply). Those are marked “not measured”, so the totals are incomplete, not zero.' : '';
    showNote(tkNote, gap || unansweredText(r.totals), gap ? 'warn' : 'info');
    if (!r.models.length) {
      tkBody.replaceChildren(el('p', 'set-help', r.complete === false
        ? 'No totals to show, because the chat files could not be read.'
        : 'No saved replies yet. Totals appear here after your first chat.'));
    } else {
      const totals = r.models.length > 1 ? modelCells(r.totals, 'All models') : null;
      const detail = el('details', 'usage-more');
      detail.append(el('summary', '', 'More about each model'));
      for (const m of r.models) {
        const box = el('div', 'usage-kv');
        box.append(el('h4', 'usage-kv-title', modelDisplayName(m.model)));
        for (const [k, v] of modelRows(m)) {
          const item = el('div', 'usage-kv-row');
          item.append(el('span', 'usage-kv-key', k), el('span', 'usage-kv-value num', v));
          box.append(item);
        }
        if (m.first_at && m.last_at) {
          box.append(el('p', 'set-help', `First reply ${new Date(m.first_at).toLocaleDateString('en-GB')}, last ${new Date(m.last_at).toLocaleDateString('en-GB')}.`));
        }
        detail.append(box);
      }
      tkBody.replaceChildren(table(HEAD, r.models.map((m) => modelCells(m)), totals), detail);
    }

    const s = u.side;
    setText(sideDesc, s ? `${SIDE_DESC} Counting ${sinceText(s.since)}.` : SIDE_DESC);
    if (!s || !s.models.length) {
      sideBody.replaceChildren(el('p', 'set-help', `No side replies ${s ? sinceText(s.since) : 'yet'}.`));
    } else {
      const cells = s.models.map((m) => [
        modelDisplayName(m.model),
        formatInt(m.replies),
        formatInt(m.prompt_tokens),
        formatInt(m.output_tokens),
        durationText(m.eval_ms),
        m.eval_ms ? `${Math.round((m.output_tokens / (m.eval_ms / 1000)) * 10) / 10}` : '–',
      ]);
      sideBody.replaceChildren(table(HEAD, cells));
    }
    syncModelsDir(u);
  }

  async function refresh(fresh = false) {
    if (loading) return;
    loading = true;
    again.disabled = true;
    setText(again.lastChild, 'Measuring…');
    if (!last) setText(measured, 'Measuring folders…');
    try {
      show(await api.usage(fresh));
      showNote(diskNote, '');
    } catch (err) {
      showNote(diskNote, `Couldn't measure: ${errorText(err)}`, 'error');
      if (!last) setText(measured, '');
    }
    loading = false;
    again.disabled = false;
    setText(again.lastChild, 'Measure again');
  }

  syncModelsDir(null);
  return { refresh };
}
