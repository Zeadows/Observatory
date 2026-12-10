// Start-up faults (review stage S1b). The core checks its data folder, lock, log and stores
// before any page starts (app/src-tauri/src/lifecycle/startup.rs) and answers
// `startup_status` with { fatal, warnings, log_dir }. A fatal fault replaces the pages with one
// plain error page: what is wrong, where, and that nothing was deleted. Warnings are notices
// above the page; the app works around them. Text only ever goes in through textContent.

import { el } from './dom.js';

/** The core's answer, or null when it can't be asked (the preview, or an older core). */
export async function startupStatus(tauri) {
  try {
    return await tauri.core.invoke('startup_status');
  } catch {
    return null;
  }
}

/** The lines shown for one fault: { title, detail, path, log } (path and log may be null). */
export function faultLines(fault, logDir) {
  return {
    title: String(fault?.title ?? 'Observatory could not start'),
    detail: String(fault?.detail ?? ''),
    path: fault?.path ? String(fault.path) : null,
    log: logDir ? `The log is in ${logDir}` : null,
  };
}

function faultBody(box, lines) {
  box.append(el('p', 'startup-detail', lines.detail));
  if (lines.path) {
    const where = el('p', 'startup-where', 'Where: ');
    where.append(el('code', 'startup-path', lines.path));
    box.append(where);
  }
}

/** Replaces the pages with the error page. The rail stays for layout but is inert; search is hidden. */
export function showFatal(status) {
  const lines = faultLines(status?.fatal, status?.log_dir);
  const page = el('section', 'startup-fatal');
  page.setAttribute('role', 'alert');
  page.append(el('h2', 'startup-title', lines.title));
  faultBody(page, lines);
  if (lines.log) page.append(el('p', 'startup-log', lines.log));
  page.append(el('p', 'startup-close', 'Close this window when you have read this.'));
  document.querySelector('.content')?.replaceChildren(page);
  document.querySelector('.shell')?.classList.add('is-startup-fault');
  document.querySelector('.sidebar')?.setAttribute('inert', '');
  const title = document.querySelector('#page-title');
  if (title) title.textContent = 'Observatory could not start';
}

/** Notices above the page for faults the app works around. */
export function showWarnings(status) {
  const list = Array.isArray(status?.warnings) ? status.warnings : [];
  const content = document.querySelector('.content');
  if (!content || !list.length) return;
  const box = el('div', 'startup-notices');
  box.setAttribute('role', 'status');
  for (const fault of list) {
    const lines = faultLines(fault, null);
    const item = el('div', 'startup-notice');
    item.append(el('strong', 'startup-notice-title', lines.title));
    faultBody(item, lines);
    box.append(item);
  }
  content.prepend(box);
}
