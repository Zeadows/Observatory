// Confirm and prompt dialogs and short toasts, ported from LOCAL (public/js/dialog.js) and
// drawn in Observatory's palette style. Text only, no HTML.

import { announce } from '../announce.js';

export function buildDialog({ title, message, danger }) {
  const dlg = document.createElement('dialog');
  dlg.className = 'dialog';
  const form = document.createElement('form');
  form.method = 'dialog';
  form.className = 'dialog-box';
  const h = document.createElement('h2');
  h.textContent = title;
  form.append(h);
  if (message) {
    const p = document.createElement('p');
    p.className = 'dialog-message';
    p.textContent = message;
    form.append(p);
  }
  const actions = document.createElement('div');
  actions.className = 'dialog-actions';
  const cancel = document.createElement('button');
  cancel.type = 'button';
  cancel.className = 'btn';
  cancel.textContent = 'Cancel';
  const ok = document.createElement('button');
  ok.type = 'submit';
  ok.className = danger ? 'btn btn-danger' : 'btn btn-primary';
  actions.append(cancel, ok);
  dlg.append(form);
  // Clicking the dimmed backdrop cancels, as in the command palette.
  dlg.addEventListener('click', (e) => { if (e.target === dlg) dlg.close(); });
  document.body.append(dlg);
  return { dlg, form, actions, cancel, ok };
}

/** Resolves true when confirmed. Focus starts on Cancel: the safe default. */
export function confirmDialog({ title, message, confirmLabel = 'OK', danger = false }) {
  return new Promise((resolve) => {
    const { dlg, form, actions, cancel, ok } = buildDialog({ title, message, danger });
    ok.textContent = confirmLabel;
    form.append(actions);
    let result = false;
    cancel.addEventListener('click', () => dlg.close());
    form.addEventListener('submit', () => { result = true; });
    dlg.addEventListener('close', () => {
      dlg.remove();
      resolve(result);
    });
    dlg.showModal();
    cancel.focus();
  });
}

/**
 * Polish C: unsaved text. Resolves 'save', 'discard' or null (keep editing: the safe default,
 * focused, and what Esc and the backdrop do).
 */
export function unsavedDialog({ title, message }) {
  return new Promise((resolve) => {
    const { dlg, form, actions, cancel, ok } = buildDialog({ title, message });
    cancel.textContent = 'Keep editing';
    ok.textContent = 'Save';
    const discard = document.createElement('button');
    discard.type = 'button';
    discard.className = 'btn';
    discard.textContent = 'Discard';
    actions.insertBefore(discard, ok);
    form.append(actions);
    let result = null;
    cancel.addEventListener('click', () => dlg.close());
    discard.addEventListener('click', () => { result = 'discard'; dlg.close(); });
    form.addEventListener('submit', () => { result = 'save'; });
    dlg.addEventListener('close', () => {
      dlg.remove();
      resolve(result);
    });
    dlg.showModal();
    cancel.focus();
  });
}

/**
 * S18a: the first close of the window with "Keep running in the tray" on. Resolves 'hide',
 * 'quit' or null (Cancel: the window stays, focused, and what Esc and the backdrop do).
 */
export function trayDialog() {
  return new Promise((resolve) => {
    const { dlg, form, actions, cancel, ok } = buildDialog({
      title: 'Observatory keeps running in the tray',
      message: 'The window closes, but replies, quick ask and Local AI go on. Observatory’s icon is in the tray, near the clock; it may be behind the small arrow there. Click it to bring the window back. To end Observatory, choose Quit in its menu or in the File menu.',
    });
    ok.textContent = 'Close to the tray';
    const quit = document.createElement('button');
    quit.type = 'button';
    quit.className = 'btn';
    quit.textContent = 'Quit instead';
    actions.insertBefore(quit, ok);
    form.append(actions);
    let result = null;
    cancel.addEventListener('click', () => dlg.close());
    quit.addEventListener('click', () => { result = 'quit'; dlg.close(); });
    form.addEventListener('submit', () => { result = 'hide'; });
    dlg.addEventListener('close', () => {
      dlg.remove();
      resolve(result);
    });
    dlg.showModal();
    cancel.focus();
  });
}

/**
 * Review step 1: an existing chat's first reply on another computer. Resolves 'include',
 * 'fresh' or null (Cancel: the safe default, focused, and what Esc and the backdrop do).
 */
export function historyDialog({ host, origin, summary }) {
  return new Promise((resolve) => {
    const { dlg, form, actions, cancel, ok } = buildDialog({
      title: `Send this chat's history to ${host}?`,
      message: summary
        ? `This chat has a summary saved on this PC. ${origin || host} has not seen its text, which you may have edited. Send it and the earlier messages to ${origin || host}, or start fresh with only your new messages there.`
        : `Earlier messages in this chat were for another computer. They can hold file contents, folder paths and command output. Send them to ${origin || host} too, or start fresh with only your new messages there.`,
    });
    ok.textContent = 'Start fresh';
    const include = document.createElement('button');
    include.type = 'button';
    include.className = 'btn';
    include.textContent = 'Include history';
    actions.insertBefore(include, ok);
    form.append(actions);
    let result = null;
    cancel.addEventListener('click', () => dlg.close());
    include.addEventListener('click', () => { result = 'include'; dlg.close(); });
    form.addEventListener('submit', () => { result = 'fresh'; });
    dlg.addEventListener('close', () => {
      dlg.remove();
      resolve(result);
    });
    dlg.showModal();
    cancel.focus();
  });
}

/**
 * H6: a question's files would go again to a computer they were not sent to (Edit, Retry,
 * Regenerate). Names every file. Resolves 'keep', 'drop' (only when `canLeaveOut`) or null
 * (Cancel: the safe default, focused, and what Esc and the backdrop do).
 */
export function filesDialog({ host, origin, files, canLeaveOut }) {
  return new Promise((resolve) => {
    const count = files.length === 1 ? 'this file' : `these ${files.length} files`;
    const { dlg, form, actions, cancel, ok } = buildDialog({
      title: `Send ${count} to ${host}?`,
      message: `They were attached for another computer. Sending again gives ${origin || host} their contents.`
        + (canLeaveOut ? '' : ' To send the question without them, edit it instead.'),
    });
    let result = null;
    const list = document.createElement('ul');
    list.className = 'dialog-files';
    for (const name of files) {
      const li = document.createElement('li');
      li.textContent = name;
      list.append(li);
    }
    form.append(list);
    ok.textContent = files.length === 1 ? 'Send the file' : 'Send the files';
    if (canLeaveOut) {
      const drop = document.createElement('button');
      drop.type = 'button';
      drop.className = 'btn';
      drop.textContent = 'Leave them out';
      drop.addEventListener('click', () => { result = 'drop'; dlg.close(); });
      actions.insertBefore(drop, ok);
    }
    form.append(actions);
    cancel.addEventListener('click', () => dlg.close());
    form.addEventListener('submit', () => { result = 'keep'; });
    dlg.addEventListener('close', () => {
      dlg.remove();
      resolve(result);
    });
    dlg.showModal();
    cancel.focus();
  });
}

/** Resolves the trimmed text, or null when cancelled. Empty text cannot be saved. */
export function promptDialog({ title, label, value = '', confirmLabel = 'Save', maxLength = 120 }) {
  return new Promise((resolve) => {
    const { dlg, form, actions, cancel, ok } = buildDialog({ title });
    ok.textContent = confirmLabel;
    const field = document.createElement('label');
    field.className = 'dialog-field';
    const span = document.createElement('span');
    span.textContent = label;
    const input = document.createElement('input');
    input.type = 'text';
    input.value = value;
    input.maxLength = maxLength;
    input.required = true;
    input.spellcheck = false;
    field.append(span, input);
    form.append(field, actions);
    const sync = () => { ok.disabled = !input.value.trim(); };
    input.addEventListener('input', sync);
    sync();
    let result = null;
    cancel.addEventListener('click', () => dlg.close());
    form.addEventListener('submit', (e) => {
      if (!input.value.trim()) {
        e.preventDefault();
        return;
      }
      result = input.value.trim();
    });
    dlg.addEventListener('close', () => {
      dlg.remove();
      resolve(result);
    });
    dlg.showModal();
    input.select();
  });
}

/** A short message in the bottom-right corner. kind: 'info' | 'error'. */
export function toast(message, { kind = 'info', timeout = 4000 } = {}) {
  const host = document.querySelector('#toasts');
  if (!host) return;
  const t = document.createElement('div');
  t.className = `toast toast-${kind}`;
  t.textContent = message;
  // S6b: screen readers hear it through the one rate-limited announcer (errors at once).
  announce(message, { priority: kind === 'error' ? 'assertive' : 'polite' });
  host.append(t);
  while (host.children.length > 3) host.firstElementChild.remove();
  setTimeout(() => {
    t.classList.add('toast-leave');
    setTimeout(() => t.remove(), 250);
  }, timeout);
}
