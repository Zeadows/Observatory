// "Open folder" and "Copy path" next to every path the Settings page shows (the log folder in
// General, the five folders in Usage), so where Observatory writes is one click away
// (VISION principle 9). Opening goes through the core's `open_folder`, which only opens
// Observatory's own folders and the measured models folder (app/src-tauri/src/data/folders.rs).

import { chatIcon } from '../chat/view.js';
import { toolIcon } from '../chat/toolchips.js';
import { toast } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';

/** Shows `folder` in Explorer; a refusal or failure becomes a toast. */
export async function openFolder(api, folder) {
  if (!folder) {
    toast('That folder is not known yet.', { kind: 'error' });
    return;
  }
  try {
    await api.openFolder(folder);
  } catch (err) {
    toast(`Could not open the folder. ${errorText(err)}`, { kind: 'error', timeout: 6000 });
  }
}

/** Copies `path` to the clipboard. */
export async function copyPath(path) {
  try {
    await navigator.clipboard.writeText(path);
    toast('Path copied.');
  } catch {
    toast('Could not copy. Select the path and press Ctrl+C instead.', { kind: 'error' });
  }
}

function smallButton(icon, label, onClick) {
  const b = document.createElement('button');
  b.type = 'button';
  b.className = 'icon-btn small';
  b.title = label;
  b.setAttribute('aria-label', label);
  b.append(icon);
  b.addEventListener('click', onClick);
  return b;
}

/**
 * The two buttons, built once: { el, set(path, folder) }. `path` is what Copy copies (a file
 * or a folder); `folder` is what Open shows (null disables it, e.g. a folder not created yet).
 */
export function pathButtons(api, { what = 'this folder' } = {}) {
  let path = '';
  let folder = null;
  const el = document.createElement('span');
  el.className = 'path-actions';
  const open = smallButton(toolIcon('folder'), `Open ${what} in Explorer`, () => openFolder(api, folder));
  const copy = smallButton(chatIcon('copy'), 'Copy path', () => copyPath(path));
  el.append(open, copy);
  function set(nextPath, nextFolder = nextPath) {
    path = nextPath || '';
    folder = nextFolder || null;
    open.disabled = !folder;
    copy.disabled = !path;
  }
  set('', null);
  return { el, set };
}
