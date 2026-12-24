// Developer mode on the Chat page, ported from LOCAL's public/js/developer.js: the permission
// indicator (S2b, permpicker.js), the "Coding tools" strip above the message box (the permission
// chip, the context meter and the folders the model may read), the mode badge in the chat header
// and the browse dialog. Read-only: nothing here writes to your folders. Folders are added by
// typing their path (no system dialog).
//
// Live-view rule: built once; `render()` only rewrites what changed (folder chips are
// rebuilt only when the list of folders changes).

import { devState, folderChipsTitle, browseWhere, baseName, sizeText, MAX_FOLDERS } from './toolfmt.js';
import { previewShell, toolIcon } from './toolchips.js';
import { MAX_FILES } from './attachfmt.js';
import { extractPdfText } from './pdftext.js';
import { promptDialog, toast } from './dialog.js';
import { errorText } from './chatfmt.js';
import { startPermissions } from './permpicker.js';
import { startPluginPicker } from './pluginpicker.js';
import { el, setText, setHidden } from '../dom.js';

const PDF_NOT_READ = 'This PDF could not be read.'; // the core's answer when a PDF comes without its text

function button(label, className = 'btn btn-small', icon = null) {
  const b = el('button', className);
  b.type = 'button';
  if (icon) b.append(toolIcon(icon));
  b.append(el('span', null, label));
  return b;
}

/** Asks for a folder path and adds it. Resolves the added path, or null. */
export async function addFolder(settings) {
  const typed = await promptDialog({
    title: 'Add a workspace folder',
    label: 'Folder path, like C:\\Users\\you\\projects\\my-app. Coding profiles can change files and ask first by default. Whole drives and system folders are excluded.',
    confirmLabel: 'Add folder',
    maxLength: 1000,
  });
  if (!typed) return null;
  try {
    const r = await settings.api.devFolderAdd({ path: typed });
    settings.adopt(r?.settings);
    toast(`Added ${r?.added ?? typed} to the workspace.`);
    return r?.added ?? typed;
  } catch (err) {
    toast(errorText(err), { kind: 'error', timeout: 7000 });
    return null;
  }
}

/** Stops the model reading `path` (nothing on disk changes). */
export async function removeFolder(settings, path) {
  try {
    const r = await settings.api.devFolderRemove({ path });
    settings.adopt(r?.settings);
    return true;
  } catch (err) {
    toast(errorText(err), { kind: 'error' });
    return false;
  }
}

/** Attaches one file from the allowed folders; PDFs are read here first, as in the attach button. */
async function attachFromFolder(settings, entry, onProgress) {
  const api = settings.api;
  const isPdf = /\.pdf$/i.test(entry.name);
  if (!isPdf) {
    try {
      return (await api.devAttach({ path: entry.path })).attachment;
    } catch (err) {
      if (errorText(err) !== PDF_NOT_READ) throw err; // a PDF without the name
    }
  }
  const bytes = new Uint8Array(await api.devPdfBytes(entry.path));
  const pdf = await extractPdfText(bytes, { onProgress });
  return (await api.devAttach({ path: entry.path, pdf })).attachment;
}

/** LOCAL's "Attach from folders" dialog. `tray` is the composer's AttachmentTray. */
export function browseDialog(settings, tray) {
  const { dlg, body, sub, close } = previewShell('Attach from your folders', browseWhere(null), { className: 'browse-dialog' });
  const bar = el('div', 'browse-bar');
  const up = button('Up', 'btn btn-small', 'up');
  const where = el('span', 'browse-where');
  bar.append(up, where);
  const status = el('p', 'set-note');
  status.hidden = true;
  status.setAttribute('role', 'status');
  const list = el('ul', 'browse-list');
  list.setAttribute('aria-label', 'Files and folders');
  body.append(bar, status, list);
  let parent = null;
  let token = 0;
  let busy = false;

  function say(text, kind = 'info') {
    setHidden(status, !text);
    if (!text) return;
    setText(status, text);
    status.className = `set-note set-note-${kind}`;
  }

  async function open(path) {
    const mine = ++token;
    say('Reading…');
    let data;
    try {
      data = await settings.api.devBrowse(path ?? null);
    } catch (err) {
      if (mine !== token) return;
      say(errorText(err), 'error');
      return;
    }
    if (mine !== token) return;
    parent = data?.parent ?? null;
    setText(sub, browseWhere(data));
    setHidden(sub, false);
    setText(where, data?.path ? baseName(data.path) : 'Allowed folders');
    where.title = data?.path ?? '';
    up.disabled = !data?.path;
    const entries = Array.isArray(data?.entries) ? data.entries : [];
    const items = entries.map((e) => {
      const li = el('li');
      const b = el('button', 'browse-item');
      b.type = 'button';
      b.title = e.path;
      b.append(toolIcon(e.type === 'folder' ? 'folder' : 'file'), el('span', 'browse-name', data?.path ? e.name : e.path));
      if (e.type === 'file') b.append(el('span', 'browse-size num', sizeText(e.size)));
      b.addEventListener('click', () => (e.type === 'folder' ? open(e.path) : attach(e)));
      li.append(b);
      return li;
    });
    list.replaceChildren(...items);
    if (!entries.length) say(data?.path ? 'Nothing here that can be attached.' : 'No folders yet. Add one in the bar above the message box or in Settings › Developer.');
    else if (data?.more) say('Only the first 1,000 items are shown.');
    else say(null);
    items[0]?.querySelector('button')?.focus();
  }

  async function attach(entry) {
    if (busy) return;
    if (tray.items.length >= MAX_FILES) {
      say(`Up to ${MAX_FILES} files per message.`, 'error');
      return;
    }
    busy = true;
    list.classList.add('is-busy');
    say(`Attaching ${entry.name}…`);
    try {
      const meta = await attachFromFolder(settings, entry, (page, pages) => {
        if (pages) say(`Reading ${entry.name}: page ${page} of ${pages}…`);
      });
      tray.restore([meta]);
      toast(`Attached ${entry.name}.`);
      dlg.close();
    } catch (err) {
      say(errorText(err), 'error');
    }
    busy = false;
    list.classList.remove('is-busy');
  }

  up.addEventListener('click', () => open(parent));
  dlg.showModal();
  close.focus();
  open(null);
}

/**
 * Starts the permission indicator and the bar. `ctx`: { settings, formEl, headTools, tray,
 * details() → the picked model's details or null, busy() → a reply is being written,
 * remote() → the picked model is on another computer,
 * onChange() → the chat's permissions changed }. Returns { render(), setChat(id), refresh(),
 * chatSettings() }.
 *
 * S2b: the old Chat / Developer switch is now the chat's profile (permpicker.js). The strip shows
 * when the chat on screen may read files; showing it grants nothing (Rust decides each call).
 * It then holds the Coding controls (permission and Plug-ins chips, compact button, context meter), which sit
 * in the message box's chip row in Chat Only.
 */
export function startDevBar({ settings, formEl, headTools, tray, details, busy, remote, onChange }) {
  const perms = startPermissions({
    settings,
    headTools,
    busy,
    remote,
    onChange: () => {
      render();
      plugins.refresh(); // its menu says when the chat's permissions leave plug-ins out
      onChange?.();
    },
  });
  const plugins = startPluginPicker({ api: settings.api, parent: headTools, busy, remote });

  // ---- the Coding tools strip, on top of the message box ------------------------------------
  const bar = el('div', 'dev-bar');
  bar.hidden = true;
  bar.setAttribute('role', 'group');
  bar.setAttribute('aria-label', 'Coding tools');
  const tools = el('div', 'dev-bar-row coding-tools');
  const title = el('span', 'coding-title');
  title.append(toolIcon('code'), el('span', null, 'Coding tools'));
  tools.append(title);
  const form = formEl;
  const chat = form.closest('.chat-main');
  const badge = form.ownerDocument.querySelector('#chat-mode');
  const meter = form.querySelector('#chat-meter');
  const compactSlot = form.querySelector('.chat-compact-slot');
  const toolsEnd = form.querySelector('.composer-tools-end');
  let coding = null;

  /** The header badge, the page's look and where the Coding controls sit follow the profile. */
  function showMode(next) {
    const known = Boolean(perms.state());
    setHidden(badge, !known);
    if (next === coding) return;
    coding = next;
    chat.dataset.mode = next ? 'coding' : 'chat';
    badge.dataset.mode = next ? 'coding' : 'chat';
    badge.replaceChildren(toolIcon(next ? 'code' : 'chat'), el('span', null, next ? 'Coding' : 'Chat Only'));
    badge.title = next ? 'Coding chat: the model has the Coding tools above the message box.'
      : 'Chat Only: the model sees this chat, your attachments, custom instructions and skills. No workspace tools.';
    if (next) tools.append(perms.chip, plugins.chip, compactSlot, meter);
    else {
      headTools.append(perms.chip, plugins.chip);
      toolsEnd.prepend(meter, compactSlot);
    }
  }
  const head = el('div', 'dev-bar-row');
  const label = el('span', 'dev-bar-label', 'Can read:');
  const chips = el('div', 'dev-folders');
  const add = button('Add folder', 'btn btn-small btn-ghost', 'plus');
  const browse = button('Attach from folders', 'btn btn-small btn-ghost', 'folder');
  for (const b of [add, browse]) {
    b.title = b.textContent;
    b.setAttribute('aria-label', b.textContent);
  }
  head.append(label, chips, add, browse);
  const noteEl = el('p', 'dev-bar-note');
  noteEl.hidden = true;
  bar.append(tools, head, noteEl);
  formEl.insertBefore(bar, formEl.querySelector('.composer-box'));
  add.addEventListener('click', async () => {
    const st = devState(perms.chatSettings(), null);
    if (st.folders.length + st.refused >= MAX_FOLDERS) {
      toast(`Up to ${MAX_FOLDERS} folders.`, { kind: 'error' });
      return;
    }
    await addFolder(settings);
  });
  browse.addEventListener('click', () => browseDialog(settings, tray));
  let chipsKey = null;

  function folderChip(path) {
    const chip = el('span', 'dev-folder');
    chip.title = path;
    chip.append(toolIcon('folder'), el('span', 'dev-folder-name', baseName(path)));
    const x = el('button', 'dev-folder-x');
    x.type = 'button';
    x.title = `Stop the model reading ${path}`;
    x.setAttribute('aria-label', `Remove ${path}`);
    x.append(toolIcon('close'));
    x.addEventListener('click', () => removeFolder(settings, path));
    chip.append(x);
    return chip;
  }

  function render() {
    plugins.render();
    perms.render(); // the chip follows the picked model (Bypass is Manual for another computer)
    const s = perms.chatSettings();
    const st = devState(s, details());
    showMode(st.developer);
    setHidden(bar, !st.developer);
    if (!st.developer) return;
    const key = `${st.refused}\n${st.folders.join('\n')}`;
    if (key !== chipsKey) {
      chipsKey = key;
      chips.replaceChildren(...(st.folders.length ? st.folders.map(folderChip) : [el('span', 'dev-none', st.refused ? 'no usable folders' : 'no folders yet')]));
    }
    chips.title = folderChipsTitle(s);
    setHidden(browse, !st.folders.length);
    add.disabled = st.folders.length + st.refused >= MAX_FOLDERS; // the core counts refused ones too
    setHidden(noteEl, !st.note);
    if (st.note) {
      setText(noteEl, st.note);
      noteEl.className = `dev-bar-note${st.kind === 'warn' ? ' is-warn' : ''}`;
    }
  }

  render();
  return {
    render,
    setChat(id) {
      perms.setChat(id);
      plugins.setChat(id);
    },
    setMode: perms.setMode,
    /** The permission state for the chat on screen. */
    state: perms.state,
    /** The chat's profile and mode, and putting them back (Approve plan's undo). */
    snapshot: perms.snapshot,
    restore: perms.restore,
    refresh: perms.refresh,
    chatSettings: perms.chatSettings,
  };
}
