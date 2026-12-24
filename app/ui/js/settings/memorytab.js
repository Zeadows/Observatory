// Library › Memory (H7): short notes a chat is given when they fit the message. What uses them
// (each switch with its default and Reset), the notes of each scope with search, edit, pin and
// delete, export and import as a readable file, and "Forget everything".
//
// Live-view rule: the cards are built once. A scope's notes are rebuilt only when the list or the
// search changed, and keep which scopes are open and where the focus was.

import { el, setText, setHidden } from '../dom.js';
import { button, card, row, note, showNote, toggle } from './ui.js';
import { resetLine } from './resetrow.js';
import { noteForm, importPreview } from './noteform.js';
import { toast, confirmDialog } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';
import { formatInt } from './prefs.js';
import {
  MEMORY_DEFAULTS, SWITCHES, TOKENS_MIN, TOKENS_MAX, NOTE_LIMITS, memorySettings, scopeLine, sourceText, usedText,
  shownNotes, importText, dayText, readable, scopeLabel,
} from '../chat/memoryfmt.js';

const count = (n, one, more = `${one}s`) => `${formatInt(n)} ${n === 1 ? one : more}`;

/** Builds the section in `panel`. Returns { sync(), refresh(), focus(), create() }. */
export function buildMemoryTab(panel, settings) {
  const api = settings.api;
  let data = null; // memory_list's answer
  let loadError = null;
  const items = new Map(); // scope id → its elements

  // ---- what uses it -----------------------------------------------------------------------
  const useCard = card(panel, 'Use memory in chats',
    'Notes that fit your message go with it, so a new chat doesn’t start from nothing. Each reply lists the notes it used. They are never sent to a model on another computer.');
  let saving = false;
  async function save(changes) {
    saving = true;
    sync();
    try {
      await settings.save({ memory: { ...memorySettings(settings.current), ...changes } });
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
    saving = false;
    sync();
  }
  const switches = SWITCHES.map(([key, title, help]) => {
    const r = row(useCard, title, help);
    const control = toggle(title, (on) => save({ [key]: on }));
    const reset = resetLine(title, 'Off', () => save({ [key]: MEMORY_DEFAULTS[key] }));
    // Proposals are for a project's memory, so that has to be on.
    const needs = el('div', 'set-help', 'Turn on “Use project notes” first.');
    needs.hidden = true;
    r.text.append(needs, reset.el);
    r.control.append(control.el);
    return { key, control, reset, needs };
  });
  const tokensRow = row(useCard, 'Tokens for each message',
    `The most tokens of notes sent with one message, from ${formatInt(TOKENS_MIN)} to ${formatInt(TOKENS_MAX)}. Pinned notes go first, then the ones that match. Less is sent when the chat is nearly full.`);
  const tokens = el('input', 'set-number');
  tokens.type = 'number';
  tokens.min = String(TOKENS_MIN);
  tokens.max = String(TOKENS_MAX);
  tokens.step = '1';
  tokens.setAttribute('aria-label', 'Tokens for each message');
  tokens.addEventListener('change', () => {
    if (!tokens.reportValidity() || !tokens.value) {
      tokens.value = String(memorySettings(settings.current).answerTokens);
      return;
    }
    save({ answerTokens: Number(tokens.value) });
  });
  tokensRow.control.append(tokens);
  const tokensReset = resetLine('Tokens for each message', formatInt(MEMORY_DEFAULTS.answerTokens),
    () => save({ answerTokens: MEMORY_DEFAULTS.answerTokens }));
  tokensRow.text.append(tokensReset.el);

  // ---- the notes --------------------------------------------------------------------------
  const box = card(panel, 'Notes', 'Short notes in plain language. You write or approve every one: here, with “Remember this” under a reply, on a card when the model proposes one, or when you have read what a file you import holds.');
  const bar = el('div', 'set-bar know-bar');
  const search = el('input', 'set-search mem-search');
  search.type = 'search';
  search.placeholder = 'Search notes';
  search.setAttribute('aria-label', 'Search notes');
  search.addEventListener('input', () => render());
  const add = button('New note', 'btn btn-small btn-primary');
  add.addEventListener('click', () => create());
  bar.append(search, add);
  const status = note(box);
  const damaged = note(box);
  const nothing = el('p', 'set-help know-empty');
  nothing.setAttribute('role', 'status');
  const listEl = el('div', 'know-list');
  box.append(bar, nothing, listEl);

  // ---- delete all -------------------------------------------------------------------------
  const allCard = card(panel, 'Forget everything', 'Deletes the notes about you and of every project, with any damaged files that were put aside.');
  const allRow = row(allCard, 'Delete all notes', 'Chats keep the text of the notes their replies already used.');
  const allBtn = button('Delete all…', 'btn btn-danger');
  allRow.control.append(allBtn);
  allBtn.addEventListener('click', () => forget(null));

  // ---- reading ----------------------------------------------------------------------------
  let token = 0;
  async function refresh() {
    const mine = ++token;
    try {
      const next = await api.memoryList();
      if (mine !== token) return;
      data = next;
      loadError = null;
    } catch (err) {
      if (mine !== token) return;
      loadError = errorText(err);
    }
    render();
  }

  const limits = () => ({ title: data?.maxTitle ?? NOTE_LIMITS.title, body: data?.maxBody ?? NOTE_LIMITS.body });
  const label = (scope) => scopeLabel(scope, data?.scopes);
  const scopesOk = () => (data?.scopes ?? []).filter((s) => s.state === 'ok');

  // ---- actions ----------------------------------------------------------------------------
  const afterSave = (saved, text) => {
    toast(saved.flagged ? `${text} It reads like instructions to a model, so it is marked in the list.` : text);
  };

  async function create(scope = null) {
    if (!data) await refresh();
    // A project that is open now, or me: an old project's notes stay as they are.
    const targets = scope ? [scope] : scopesOk().filter((s) => s.current || s.kind === 'about');
    if (!targets.length) {
      toast(loadError ?? 'The notes can’t be read, so nothing can be added.', { kind: 'error' });
      return;
    }
    const saved = await noteForm({
      title: scope ? `New note: ${label(scope)}` : 'New note', scopes: targets, limits: limits(),
      save: async (value) => ({ ...(await api.memorySave(value)), scope: value.scope }),
    });
    if (!saved) return;
    afterSave(saved, 'Note saved.');
    await refresh();
    const item = items.get(saved.scope);
    if (item) item.root.open = true;
  }

  async function edit(scope, m) {
    const saved = await noteForm({
      title: 'Edit note', note: m, scopes: [scope], limits: limits(),
      save: (value) => api.memorySave({ ...value, id: m.id }),
    });
    if (!saved) return;
    afterSave(saved, 'Note saved.');
    await refresh();
  }

  async function pin(scope, m) {
    try {
      await api.memoryPin(scope.id, m.id, !m.pinned);
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
    await refresh();
  }

  async function remove(scope, m) {
    const ok = await confirmDialog({
      title: 'Delete this note?', message: `“${readable(m.title)}” is deleted for good. Chats that used it keep the text they were sent.`,
      confirmLabel: 'Delete', danger: true,
    });
    if (!ok) return;
    try {
      await api.memoryDelete(scope.id, m.id);
      toast('Note deleted.');
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
    await refresh();
    (items.get(scope.id)?.add ?? add).focus();
  }

  async function forget(scope) {
    const n = scope ? scope.memories.length : (data?.scopes ?? []).reduce((sum, s) => sum + s.memories.length, 0);
    const what = scope ? (scope.kind === 'about' ? 'everything about you' : `everything for ${label(scope)}`) : 'everything';
    const ok = await confirmDialog({
      title: `Forget ${what}?`,
      message: `${count(n, 'note')} ${n === 1 ? 'is' : 'are'} deleted for good. ${scope ? 'Export them first if you may want them back.' : 'Export the ones you may want back first.'}`,
      confirmLabel: 'Forget', danger: true,
    });
    if (!ok) return;
    try {
      toast(`${count(Number(await api.memoryForget(scope?.id ?? null)) || 0, 'note')} deleted.`);
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
    await refresh();
    add.focus();
  }

  /** Runs one of the file actions with its buttons off, and shows what it did on the scope. */
  async function withFile(item, call, done) {
    item.exportBtn.disabled = true;
    item.importBtn.disabled = true;
    try {
      const answer = await call();
      if (!answer?.cancelled) {
        const { text, kind } = done(answer);
        showNote(item.note, text, kind);
      }
    } catch (err) {
      showNote(item.note, errorText(err), 'error');
    }
    item.importBtn.disabled = false;
    await refresh();
  }

  // ---- a scope ----------------------------------------------------------------------------

  function makeItem(id) {
    const root = el('details', 'know-item');
    const head = el('summary', 'know-head');
    const name = el('span', 'know-name');
    const line = el('span', 'set-help know-line');
    head.append(name, line);
    const bodyEl = el('div', 'know-body');
    const folder = el('div', 'set-help mem-folder');
    const actions = el('div', 'set-bar know-bar know-actions');
    const item = { id, root, name, line, folder, scope: null, key: '' };
    item.add = button('Add a note', 'btn btn-small');
    item.exportBtn = button('Export…', 'btn btn-small');
    item.importBtn = button('Import…', 'btn btn-small');
    item.forgetBtn = button('Forget everything…', 'btn btn-small btn-danger');
    item.exportBtn.title = 'Writes these notes to a Markdown file in a folder you choose';
    item.importBtn.title = 'Shows the notes of an exported Markdown file, and saves them when you say so';
    actions.append(item.add, item.exportBtn, item.importBtn, item.forgetBtn);
    item.add.addEventListener('click', () => create(item.scope));
    item.exportBtn.addEventListener('click', () => withFile(item, () => api.memoryExport(id),
      (a) => ({ text: `Exported to ${a.path}`, kind: 'info' })));
    item.importBtn.addEventListener('click', () => withFile(item, async () => {
      const preview = await api.memoryImport(id);
      if (preview.cancelled || !await importPreview(preview, label(item.scope))) return { cancelled: true };
      return api.memoryImport(id, preview.id);
    }, importText));
    item.forgetBtn.addEventListener('click', () => forget(item.scope));
    item.list = el('ul', 'mem-notes');
    bodyEl.append(folder, actions);
    item.note = note(bodyEl);
    bodyEl.append(item.list);
    root.append(head, bodyEl);
    return item;
  }

  function noteRow(scope, m) {
    const li = el('li', 'mem-note');
    li.dataset.id = m.id;
    const head = el('div', 'mem-note-head');
    head.append(el('strong', 'mem-note-title', readable(m.title)));
    if (m.pinned) head.append(el('span', 'tag', 'Pinned'));
    if (m.flagged) {
      const tag = el('span', 'tag tag-warn', 'Reads like instructions');
      tag.title = 'Notes are given to the model as data, but this one is worded like an order to it. Check that you want it.';
      head.append(tag);
    }
    const facts = el('div', 'set-help', [sourceText(m.source), dayText(m.createdAt), usedText(m)].filter(Boolean).join(' · '));
    const actions = el('div', 'set-bar mem-note-actions');
    const act = (key, text, run, className = 'btn btn-small') => {
      const b = button(text, className);
      b.dataset.act = key;
      b.setAttribute('aria-label', `${text}: ${readable(m.title)}`);
      b.addEventListener('click', run);
      actions.append(b);
    };
    act('edit', 'Edit', () => edit(scope, m));
    act('pin', m.pinned ? 'Unpin' : 'Pin', () => pin(scope, m));
    act('delete', 'Delete', () => remove(scope, m), 'btn btn-small btn-danger');
    li.append(head, el('p', 'mem-note-body', readable(m.body)), facts);
    const chats = [];
    if (m.source?.open) chats.push({ id: m.source.chatId, title: m.source.chat, label: 'Came from' });
    for (const c of m.usedIn ?? []) chats.push({ ...c, label: 'Used in' });
    if (chats.length) {
      const more = el('details', 'know-more');
      more.append(el('summary', null, 'Chats'));
      const ul = el('ul', 'mem-chats');
      for (const c of chats) {
        const item = el('li', null, `${c.label} `);
        if (c.title) {
          const open = button(readable(c.title), 'btn-link');
          open.addEventListener('click', () => window.dispatchEvent(new CustomEvent('observatory:open-chat', { detail: { id: c.id } })));
          item.append(open);
        } else item.append(el('span', null, 'a chat that was deleted'));
        if (c.at) item.append(el('span', 'set-help', ` ${dayText(c.at)}`));
        ul.append(item);
      }
      more.append(ul);
      li.append(more);
    }
    li.append(actions);
    return li;
  }

  function renderScope(item, scope, query) {
    item.scope = scope;
    const ok = scope.state === 'ok';
    item.root.dataset.state = scope.state;
    setText(item.name, scopeLabel(scope));
    setText(item.line, scopeLine(scope));
    setText(item.folder, readable(scope.folder));
    setHidden(item.folder, !scope.folder);
    const empty = !scope.memories.length;
    item.add.disabled = !ok;
    item.importBtn.disabled = !ok;
    item.exportBtn.disabled = !ok || empty;
    item.forgetBtn.disabled = ok && empty;
    const shown = shownNotes(scope.memories, query);
    const key = JSON.stringify([shown, ok]);
    if (key === item.key) return shown.length;
    item.key = key;
    // The same button of the same note keeps the focus.
    const at = document.activeElement;
    const had = item.list.contains(at) ? { id: at.closest('.mem-note')?.dataset.id, act: at.dataset.act } : null;
    item.list.replaceChildren(...shown.map((m) => noteRow(scope, m)));
    if (had?.act) item.list.querySelector(`.mem-note[data-id="${had.id}"] [data-act="${had.act}"]`)?.focus();
    return shown.length;
  }

  function render() {
    showNote(status, loadError, 'error');
    const scopes = data?.scopes ?? [];
    const query = search.value.trim();
    const aside = data?.damaged ?? [];
    showNote(damaged, aside.length
      ? `${count(aside.length, 'damaged file')} put aside in the memory folder: ${aside.join(', ')}. A backup may have a good copy.` : null, 'warn');
    let found = 0;
    for (const [id, item] of items) {
      if (scopes.some((s) => s.id === id)) continue;
      item.root.remove();
      items.delete(id);
    }
    for (const scope of scopes) {
      let item = items.get(scope.id);
      if (!item) {
        item = makeItem(scope.id);
        items.set(scope.id, item);
      }
      const n = renderScope(item, scope, query);
      found += n;
      // Searching opens the scopes that have a match and leaves the others out.
      setHidden(item.root, Boolean(query) && !n);
      if (query && n) item.root.open = true;
      listEl.append(item.root);
    }
    const total = scopes.reduce((n, s) => n + s.memories.length, 0);
    const projects = scopes.some((s) => s.kind === 'project');
    setText(nothing, !data ? '' : query && !found ? 'No note has all of those words.'
      : !total ? `Nothing is remembered yet. ${projects ? 'Write the first note, or use “Remember this” under a reply.' : 'Write a note about yourself here. To keep notes for a project, add its folder in Settings › Developer.'}` : '');
    setHidden(nothing, !nothing.textContent);
    add.disabled = !data;
    allBtn.disabled = !total && !aside.length && scopes.every((s) => s.state === 'ok');
  }

  function sync() {
    const now = memorySettings(settings.current);
    const off = !settings.current || saving;
    for (const { key, control, reset, needs } of switches) {
      control.input.checked = now[key] && (key !== 'propose' || now.project);
      control.input.disabled = off || (key === 'propose' && !now.project);
      reset.sync(now[key] === MEMORY_DEFAULTS[key]);
      setHidden(needs, key !== 'propose' || now.project);
    }
    if (document.activeElement !== tokens) tokens.value = String(now.answerTokens);
    tokens.disabled = off;
    tokensReset.sync(now.answerTokens === MEMORY_DEFAULTS.answerTokens);
  }

  sync();
  render();
  return { sync, refresh, create: () => create(), focus: () => switches[0].control.input.focus() };
}
