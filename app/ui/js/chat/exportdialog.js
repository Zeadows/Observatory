// "Export chat…": pick Markdown or JSON, then the core writes the file into the app's exports
// folder under a name it makes itself (there is no save dialog, by design) and this dialog
// shows where it went, with "Open folder", "Copy path" and "Copy to clipboard". Text nodes only.

import { chatMarkdown } from './exportfmt.js';
import { errorText } from './chatfmt.js';
import { toast } from './dialog.js';
import { el } from '../dom.js';
import { openFolder } from '../settings/paths.js';

const FORMATS = [
  ['markdown', 'Markdown (.md)', 'Easy to read and share. Reasoning and attachment names are included; attached files themselves are not.'],
  ['json', 'JSON (.json)', 'The chat file exactly as stored (LOCAL’s format), for backups or other tools.'],
];

function btn(text, className = 'btn') {
  const b = el('button', className, text);
  b.type = 'button';
  return b;
}

async function copy(text, what) {
  try {
    await navigator.clipboard.writeText(text);
    toast(`${what} copied.`);
  } catch {
    toast('Could not copy. Select the text and press Ctrl+C instead.', { kind: 'error' });
  }
}

const sizeText = (n) => (n >= 1024 * 1024 ? `${(n / 1024 / 1024).toFixed(1)} MB` : n >= 1024 ? `${Math.round(n / 1024)} KB` : `${n} bytes`);

/**
 * Opens the dialog for chat `id` ("title" for the heading). `api` is chat/api.js; "Open folder"
 * uses its `openFolder`, which the core limits to Observatory's own folders (data/folders.rs).
 */
export function openExportDialog(api, id, title) {
  const dlg = el('dialog', 'dialog export-dialog');
  const box = el('div', 'dialog-box');
  const h = el('h2', null, 'Export chat');
  const sub = el('p', 'dialog-message', `“${title || 'New chat'}” is saved as a file in Observatory’s exports folder.`);
  const choices = el('fieldset', 'export-formats');
  const legend = el('legend', 'visually-hidden', 'Format');
  choices.append(legend);
  const radios = FORMATS.map(([value, label, help], i) => {
    const lab = el('label', 'export-format');
    const input = el('input');
    input.type = 'radio';
    input.name = 'export-format';
    input.value = value;
    input.checked = i === 0;
    const text = el('span', 'export-format-text');
    text.append(el('span', 'export-format-label', label), el('span', 'export-format-help', help));
    lab.append(input, text);
    choices.append(lab);
    return input;
  });
  const err = el('p', 'set-note set-note-error');
  err.hidden = true;
  err.setAttribute('role', 'alert');

  // Step two: where it went.
  const done = el('div', 'export-done');
  done.hidden = true;
  const doneLine = el('p', 'dialog-message');
  const path = el('code', 'export-path');
  path.tabIndex = 0;
  done.append(doneLine, path);

  const actions = el('div', 'dialog-actions');
  const cancel = btn('Cancel');
  const go = btn('Export', 'btn btn-primary');
  const openDir = btn('Open folder');
  const copyPath = btn('Copy path');
  const copyText = btn('Copy to clipboard');
  const close = btn('Done', 'btn btn-primary');
  openDir.hidden = true;
  copyPath.hidden = true;
  copyText.hidden = true;
  close.hidden = true;
  actions.append(cancel, openDir, copyPath, copyText, go, close);
  box.append(h, sub, choices, err, done, actions);
  dlg.append(box);
  document.body.append(dlg);

  let result = null;
  cancel.addEventListener('click', () => dlg.close());
  close.addEventListener('click', () => dlg.close());
  openDir.addEventListener('click', () => result && openFolder(api, result.folder));
  copyPath.addEventListener('click', () => result && copy(result.path, 'Path'));
  copyText.addEventListener('click', () => result && copy(result.text, result.format === 'json' ? 'JSON' : 'Markdown'));
  dlg.addEventListener('click', (e) => { if (e.target === dlg) dlg.close(); });
  dlg.addEventListener('close', () => dlg.remove());

  go.addEventListener('click', async () => {
    const format = radios.find((r) => r.checked)?.value ?? 'markdown';
    go.disabled = true;
    go.textContent = 'Exporting…';
    err.hidden = true;
    try {
      let text;
      if (format === 'markdown') {
        const got = await api.get(id);
        if (!got?.chat) throw new Error('That chat no longer exists');
        text = chatMarkdown(got.chat, { exportedAt: new Date().toISOString() });
      }
      const r = await api.exportChat(id, format, text);
      result = { path: r.path, folder: r.folder, text: format === 'markdown' ? text : r.text ?? '', format };
      doneLine.textContent = `Saved (${sizeText(r.bytes ?? 0)}) to:`;
      path.textContent = r.path;
      done.hidden = false;
      choices.hidden = true;
      sub.hidden = true;
      go.hidden = true;
      cancel.hidden = true;
      openDir.hidden = !r.folder;
      copyPath.hidden = false;
      copyText.hidden = false;
      close.hidden = false;
      h.textContent = 'Chat exported';
      close.focus();
    } catch (e) {
      err.textContent = `Could not export: ${errorText(e)}`;
      err.hidden = false;
      go.disabled = false;
      go.textContent = 'Export';
    }
  });

  dlg.showModal();
  go.focus();
  return dlg;
}
