// "Show details" for an error message that was cut short (S6b). js/errorfmt.js keeps the main
// message to MAX_CHARS so a banner or note stays readable; when it had to cut, the whole cleaned
// text (still without stack lines, debug noise or the owner's folder names) is one click away.
// Used by the window's error banner (main.js) and Settings notes (settings/ui.js). Text nodes only.

import { errorDetails } from './errorfmt.js';

const owners = new WeakMap(); // the element showing the message → its disclosure

/**
 * Puts a "Show details" disclosure right after `host` when `message` was cut, and removes a
 * stale one otherwise. Returns the disclosure, or null.
 */
export function syncErrorDetails(host, message) {
  const full = message ? errorDetails(message) : null;
  const old = owners.get(host);
  if (!full) {
    old?.remove();
    owners.delete(host);
    return null;
  }
  if (old && old.dataset.full === full) return old;
  old?.remove();
  const box = document.createElement('details');
  box.className = 'error-details';
  box.dataset.full = full;
  const summary = document.createElement('summary');
  summary.textContent = 'Show details';
  const body = document.createElement('p');
  body.textContent = full;
  box.append(summary, body);
  if (host.hidden) box.hidden = true;
  host.after(box);
  owners.set(host, box);
  return box;
}
