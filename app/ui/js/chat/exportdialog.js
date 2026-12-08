// "Export chat…": pick Markdown or JSON, then the core writes the file into the app's exports
// folder under a name it makes itself (there is no save dialog, by design) and this dialog
// shows where it went, with "Copy path" and "Copy to clipboard". Text nodes only.

import { chatMarkdown } from './exportfmt.js';
import { errorText } from './chatfmt.js';
import { toast } from './dialog.js';

const FORMATS = [
  ['markdown', 'Markdown (.md)', 'Easy to read and share. Reasoning and attachment names are included; attached files themselves are not.'],
  ['json', 'JSON (.json)', 'The chat file exactly as stored (LOCAL’s format), for backups or other tools.'],
];

function node(tag, className, text) {
  const e = document.createElement(tag);
  if (className) e.className = className;
  if (text !== undefined) e.textContent = text;
  return e;
}

function btn(text, className = 'btn') {
  const b = node('button', className, text);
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

/** Opens the dialog for chat `id` ("title" for the heading). `api` is chat/api.js. */
export function openExportDialog(api, id, title) {
  const dlg = node('dialog', 'dialog export-dialog');
  const box = node('div', 'dialog-box');
  const h = node('h2', null, 'Export chat');
  const sub = node('p', 'dialog-message', `“${title || 'New chat'}” is saved as a file in Observatory’s exports folder.`);
  const choices = node('fieldset', 'export-formats');
  const legend = node('legend', 'visually-hidden', 'Format');
  choices.append(legend);
  const radios = FORMATS.map(([value, label, help], i) => {
    const lab = node('label', 'export-format');
    const input = node('input');
    input.type = 'radio';
    input.name = 'export-format';
    input.value = value;
    input.checked = i === 0;
    const text = node('span', 'export-format-text');
    text.append(node('span', 'export-format-label', label), node('span', 'export-format-help', help));
    lab.append(input, text);
    choices.append(lab);
    return input;
  });
  const err = node('p', 'set-note set-note-error');
  err.hidden = true;
  err.setAttribute('role', 'alert');

  // Step two: where it went.
  const done = node('div', 'export-done');
  done.hidden = true;
  const doneLine = node('p', 'dialog-message');
  const path = node('code', 'export-path');
  path.tabIndex = 0;
  done.append(doneLine, path);

  const actions = node('div', 'dialog-actions');
  const cancel = btn('Cancel');
  const go = btn('Export', 'btn btn-primary');
  const copyPath = btn('Copy path');
  const copyText = btn('Copy to clipboard');
  const close = btn('Done', 'btn btn-primary');
  copyPath.hidden = true;
  copyText.hidden = true;
  close.hidden = true;
  actions.append(cancel, copyPath, copyText, go, close);
  box.append(h, sub, choices, err, done, actions);
  dlg.append(box);
  document.body.append(dlg);

  let result = null;
  cancel.addEventListener('click', () => dlg.close());
  close.addEventListener('click', () => dlg.close());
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
      result = { path: r.path, text: format === 'markdown' ? text : r.text ?? '', format };
      doneLine.textContent = `Saved (${sizeText(r.bytes ?? 0)}) to:`;
      path.textContent = r.path;
      done.hidden = false;
      choices.hidden = true;
      sub.hidden = true;
      go.hidden = true;
      cancel.hidden = true;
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
