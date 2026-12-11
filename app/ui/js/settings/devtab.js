// Settings › Developer, ported from LOCAL's public/js/settings/developer.js: the default
// profile for new chats (S2b; default Chat Only, stored as LOCAL's `mode`), the folders the
// model may read (add by typed path, remove one or all), and how many
// lookups one reply may make (with a reset). The model can list, read, search and find files
// in these folders, approve edits, and configure command limits and approvals.
//
// Live-view rule: built once; `sync()` rewrites only what changed.

import { el, setText, setHidden } from '../dom.js';
import { button, card, row, note, showNote, resetButton } from './ui.js';
import { DEFAULT_MAX_LOOKUPS, MAX_FOLDERS, lookupsValue, devState, refusedFoldersText } from '../chat/toolfmt.js';
import { addFolder, removeFolder } from '../chat/devbar.js';
import { profileList, isRaise, profileById, confirmNote } from '../chat/permfmt.js';
import { toast, confirmDialog } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';
import { buildCommandSettings } from './commandcard.js';

/**
 * Builds the tab in `panel`. `details()` gives the default model's details (or null).
 * Returns { sync(), refresh(), focusFolders(), focusMode() }.
 */
export function buildDevTab(panel, settings, { details }) {
  let saving = false;

  // ---- the default profile (S2b) -------------------------------------------------------------
  // What a new chat may do. Each chat can change its own in the chat header. A broader default
  // asks you to confirm in a window Rust shows; a narrower one applies at once.
  const modeCard = card(panel, 'Profile for new chats',
    'Coding lets the model look things up in the folders below while it answers, change files, and run approved commands. Each lookup and change shows on the reply, and “What was sent” shows why it was allowed.');
  const modeRow = row(modeCard, 'New chats start as', 'Default: Chat Only. Each chat can change its own in the chat header.');
  const seg = el('div', 'segmented');
  seg.setAttribute('role', 'radiogroup');
  seg.setAttribute('aria-label', 'Profile for new chats');
  let perm = null;
  let permToken = 0;
  const modeButtons = profileList(null).map((p) => {
    const b = el('button', null, p.label);
    b.type = 'button';
    b.setAttribute('role', 'radio');
    b.dataset.profile = p.id;
    b.addEventListener('click', () => setDefault(p.id));
    seg.append(b);
    return b;
  });
  modeRow.control.append(seg);
  const modeNote = note(modeCard);
  const profileNote = note(modeCard);
  const permissionsCard = card(panel, 'Permission mode', 'Applies to new Coding chats. Each chat can choose its own mode.');
  const mode = el('select', 'set-select');
  mode.setAttribute('aria-label', 'Default permission mode');
  for (const [id, label] of [['manual', 'Manual'], ['accept-edits', 'Accept edits'], ['plan', 'Plan'], ['auto', 'Auto']]) {
    mode.append(new Option(label, id));
  }
  async function savePermissionMode() {
    try {
      const next = await settings.api.permissionSetMode(null, mode.value, true);
      settings.adopt(next.settings);
    } catch (err) { toast(errorText(err), { kind: 'error' }); }
    sync();
  }
  const permissionReset = resetButton('Reset', () => {
    mode.value = 'manual';
    return savePermissionMode();
  });
  row(permissionsCard, 'Default mode', 'Manual asks before changes and commands unless an approval applies.')
    .control.append(mode, permissionReset.el);
  mode.addEventListener('change', savePermissionMode);
  const manual = el('select', 'set-select');
  manual.setAttribute('aria-label', 'Manual edit approval');
  manual.append(new Option('Ask each time', 'askEach'), new Option('Ask once per reply', 'oncePerTask'));
  row(permissionsCard, 'Manual edit approval', 'Moves, deletes and whole-file replacements still ask each time.').control.append(manual);
  manual.addEventListener('change', async () => {
    try {
      const next = await settings.api.permissionSetEditApproval(manual.value, null);
      settings.adopt(next.settings);
    } catch (err) { toast(errorText(err), { kind: 'error' }); }
    sync();
  });
  const trust = card(panel, 'Trusted tests and builds', 'Auto runs recognised tests and builds in trusted projects. Project code can access files and the network.');
  const trustList = el('ul', 'folder-list');
  trust.append(trustList);
  let trustKey = null;

  async function loadPerm() {
    const mine = ++permToken;
    try {
      const next = await settings.api.permissions(null);
      if (mine === permToken) {
        perm = next;
        sync();
      }
    } catch {
      // The buttons stay as they were; Rust decides every call either way.
    }
  }

  async function setDefault(id) {
    const from = profileById(perm, perm?.defaultProfile ?? 'chatOnly');
    const to = profileById(perm, id);
    if (saving || !perm || to.available !== true || from.id === to.id) return;
    saving = true;
    sync();
    showNote(profileNote, isRaise(from, to) ? 'Waiting for your confirmation…' : null);
    try {
      const next = await settings.api.permissionSetProfile(null, id, 'default');
      perm = next ?? perm;
      showNote(profileNote, null);
      settings.adopt(next?.settings);
    } catch (err) {
      showNote(profileNote, errorText(err), 'warn');
      toast(errorText(err), { kind: 'error' });
    }
    saving = false;
    sync();
  }

  // ---- folders -----------------------------------------------------------------------------
  const folderCard = card(panel, 'Folders the model can read',
    `The model reads here, and changes files according to the chat’s permission mode. Up to ${MAX_FOLDERS} folders; never a whole drive, your user folder or a system folder. Private files (keys, .env, passwords), hidden files and links inside them are never read.`);
  const folderList = el('ul', 'folder-list');
  const folderEmpty = el('p', 'set-help', 'No folders yet. Until you add one, Developer mode answers like a normal chat.');
  const folderBar = el('div', 'set-bar');
  const folderCount = el('span', 'set-help num');
  const removeAll = button('Remove all', 'btn btn-small');
  const addBtn = button('Add folder', 'btn btn-small btn-primary');
  folderBar.append(folderCount, removeAll, addBtn);
  folderCard.append(folderList, folderEmpty, folderBar);
  // Security review 2026-12-09: folders in settings.json that the rules refuse (a whole drive,
  // a network share, a system folder…, from a hand edit or an old import) are ignored.
  const refusedNote = note(folderCard);
  addBtn.addEventListener('click', () => addFolder(settings));
  removeAll.addEventListener('click', async () => {
    const list = settings.current?.allowedFolders ?? [];
    const ok = await confirmDialog({
      title: 'Remove every folder?',
      message: 'The model stops reading them. Nothing on disk changes. This is also the default (no folders).',
      confirmLabel: 'Remove all',
    });
    if (!ok) return;
    for (const f of list) if (!(await removeFolder(settings, f))) break;
  });

  // ---- lookups per reply ---------------------------------------------------------------------
  const limitCard = card(panel, 'Lookups per reply');
  const limitRow = row(limitCard, 'Most lookups in one reply',
    `Default: ${DEFAULT_MAX_LOOKUPS}. The most any model may use; each model's tool profile may use fewer (Generation › Tool use). `
    + 'When the model reaches it, it is told to answer with what it has. From 1 to 50.');
  limitRow.row.classList.add('set-row-field');
  const limitInput = document.createElement('input');
  limitInput.type = 'number';
  limitInput.className = 'set-number';
  limitInput.min = '1';
  limitInput.max = '50';
  limitInput.step = '1';
  limitInput.setAttribute('aria-label', 'Most lookups in one reply');
  const limitReset = resetButton(`Reset to ${DEFAULT_MAX_LOOKUPS}`, () => {
    showNote(limitNote, null);
    save({ maxLookups: DEFAULT_MAX_LOOKUPS });
  });
  limitRow.control.classList.add('set-buttons');
  limitRow.control.append(limitInput, limitReset.el);
  const limitNote = note(limitCard);
  limitInput.addEventListener('change', () => {
    const n = lookupsValue(limitInput.value);
    if (n === null) {
      showNote(limitNote, 'Use a whole number from 1 to 50.', 'error');
      return;
    }
    showNote(limitNote, null);
    if (n !== settings.current?.maxLookups) save({ maxLookups: n });
  });
  limitInput.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') limitInput.blur();
  });
  async function save(changes) {
    if (saving || !settings.current) return;
    saving = true;
    sync();
    try {
      await settings.save(changes);
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
    saving = false;
    sync();
  }

  const commandSettings = buildCommandSettings(panel, settings, save);
  const contextCard = card(panel, 'Workspace context', 'Coding chats can include a map of your project and brief excerpts related to your request.');
  const embedding = el('input', 'set-input');
  embedding.type = 'text';
  embedding.maxLength = 160;
  embedding.placeholder = 'Automatic';
  embedding.setAttribute('aria-label', 'Local embedding model');
  const embeddingReset = resetButton('Reset embedding model', () => save({ workspaceEmbeddingModel: '' }));
  row(contextCard, 'Local embedding model',
    'Automatic uses nomic-embed-text when installed. Enter another installed Ollama model name, or enter off for keyword search alone.')
    .control.append(embedding, embeddingReset.el);
  embedding.addEventListener('change', () => save({ workspaceEmbeddingModel: embedding.value.trim() }));
  embedding.addEventListener('keydown', (event) => { if (event.key === 'Enter') embedding.blur(); });
  let folderKey = null;
  function sync() {
    const s = settings.current;
    const current = perm?.defaultProfile ?? null;
    for (const b of modeButtons) {
      const p = profileById(perm, b.dataset.profile);
      b.setAttribute('aria-checked', String(current === b.dataset.profile));
      b.disabled = !s || !perm || saving || p.available !== true;
      b.title = p.available === true ? (p.summary || p.label) : `${p.label}: ${p.reason ?? 'not available yet'}`;
    }
    const st = devState(s, details());
    const unavailable = (perm ? profileList(perm) : []).filter((p) => p.available !== true && p.reason);
    const why = unavailable.length
      ? `${unavailable.map((p) => p.label).join(' and ')} can’t be chosen yet: ${unavailable[0].reason}`
      : null;
    showNote(modeNote, [st.note, why, confirmNote(perm)].filter(Boolean).join(' '), st.kind === 'warn' ? 'warn' : 'info');
    // This is where folders are managed, so it lists every stored folder in either mode; the
    // ones the core refuses (`refusedFolders`) are struck through so they can be removed.
    const folders = Array.isArray(s?.allowedFolders) ? s.allowedFolders : [];
    const refused = new Map((Array.isArray(s?.refusedFolders) ? s.refusedFolders : []).map((r) => [r?.path, r?.reason]));
    const key = folders.map((f) => `${refused.has(f) ? '!' : ''}${f}`).join('\n');
    if (key !== folderKey) {
      folderKey = key;
      folderList.replaceChildren(...folders.map((f) => {
        const li = el('li', refused.has(f) ? 'folder-item is-refused' : 'folder-item');
        li.append(el('span', 'set-path', f));
        if (refused.has(f)) {
          const tag = el('span', 'folder-refused', 'ignored');
          tag.title = String(refused.get(f) ?? 'The rules refuse this folder.');
          li.append(tag);
        }
        const rm = button('Remove', 'btn btn-small');
        rm.setAttribute('aria-label', `Remove ${f}`);
        rm.addEventListener('click', () => removeFolder(settings, f));
        li.append(rm);
        return li;
      }));
    }
    setHidden(folderList, !folders.length);
    setHidden(folderEmpty, folders.length > 0);
    showNote(refusedNote, refusedFoldersText(s?.refusedFolders), 'warn');
    setText(folderCount, `${folders.length} of ${MAX_FOLDERS} folders`);
    removeAll.disabled = !folders.length;
    addBtn.disabled = !s || folders.length >= MAX_FOLDERS;
    const max = typeof s?.maxLookups === 'number' ? s.maxLookups : DEFAULT_MAX_LOOKUPS;
    if (document.activeElement !== limitInput) limitInput.value = String(max);
    limitInput.disabled = !s || saving;
    limitRow.row.classList.toggle('changed', max !== DEFAULT_MAX_LOOKUPS);
    limitReset.show(Boolean(s) && max !== DEFAULT_MAX_LOOKUPS);
    limitReset.el.disabled = saving;
    mode.value = s?.defaultPermissionMode ?? 'manual';
    permissionReset.show(Boolean(s) && mode.value !== 'manual', 'Reset default permission mode to Manual');
    permissionReset.el.disabled = saving;
    mode.disabled = !s || saving;
    manual.value = s?.editApproval === 'oncePerTask' ? 'oncePerTask' : 'askEach';
    manual.disabled = !s || saving;
    const projects = Array.isArray(s?.trustedTestProjects) ? s.trustedTestProjects : [];
    const keyNow = JSON.stringify(projects);
    if (keyNow !== trustKey) {
      trustKey = keyNow;
      trustList.replaceChildren(...projects.map((project) => {
        const item = el('li', 'folder-item');
        const revoke = button('Revoke', 'btn btn-small');
        revoke.addEventListener('click', async () => {
          try { settings.adopt((await settings.api.permissionRevokeTestTrust(project)).settings); }
          catch (err) { toast(errorText(err), { kind: 'error' }); }
        });
        const grant = /^([a-z]+)\|(.+)$/.exec(project);
        item.append(el('span', 'set-path', grant ? `${grant[2]} (${grant[1]})` : project), revoke);
        return item;
      }));
      if (!projects.length) trustList.append(el('li', 'set-help', 'No trusted projects.'));
    }
    commandSettings.sync(saving);
    if (document.activeElement !== embedding) embedding.value = s?.workspaceEmbeddingModel ?? '';
    embedding.disabled = !s || saving;
    embeddingReset.show(Boolean(s?.workspaceEmbeddingModel));
    embeddingReset.el.disabled = saving;
  }

  sync();
  loadPerm();
  return {
    // Settings changed (folders, the default): re-read the permission state too.
    sync: () => {
      sync();
      loadPerm();
    },
    refresh: loadPerm,
    focusFolders: () => addBtn.focus(),
    focusMode: () => modeButtons.find((b) => b.getAttribute('aria-checked') === 'true')?.focus(),
  };
}
