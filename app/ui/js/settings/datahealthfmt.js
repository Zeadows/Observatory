// Settings › Data › "Files that need attention" (S1a): the words for chat files the list had
// to leave out (`chats_damaged`) and for problems with settings.json itself (`settings_get`'s
// `fileState`). Pure: no DOM, so it runs under `node --test`.

import { formatBytes } from './prefs.js';

/** "2026-12-09 14:03 UTC" from a `toISOString()` time; '' when there is none. */
export function changedText(iso) {
  if (typeof iso !== 'string' || !/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}/.test(iso)) return '';
  return `${iso.slice(0, 10)} ${iso.slice(11, 16)} UTC`;
}

/** One line per damaged chat file: { file, line }. */
export function damagedRows(reply) {
  const files = Array.isArray(reply?.files) ? reply.files : [];
  return files
    .filter((f) => f && typeof f.file === 'string')
    .map((f) => {
      const parts = [typeof f.reason === 'string' && f.reason ? f.reason : 'it could not be read'];
      if (typeof f.bytes === 'number') parts.push(formatBytes(f.bytes));
      const changed = changedText(f.modified);
      if (changed) parts.push(`changed ${changed}`);
      return { file: f.file, line: parts.join(' · ') };
    });
}

/** The card's headline for `n` damaged chat files. */
export function damagedHeadline(n) {
  if (!n) return 'Every chat file reads fine.';
  return n === 1
    ? '1 chat file could not be read, so it is missing from the chat list.'
    : `${n.toLocaleString('en-GB')} chat files could not be read, so they are missing from the chat list.`;
}

/** Notes about settings.json: [{ kind: 'warn' | 'info', text }], empty when it is fine. */
export function settingsFileNotes(fileState) {
  if (!fileState || typeof fileState !== 'object') return [];
  const notes = [];
  if (fileState.readOnly) {
    notes.push({ kind: 'warn', text: `${fileState.readOnly} Changes made on the Settings page cannot be saved until it is replaced.` });
  }
  if (fileState.problem) notes.push({ kind: 'warn', text: fileState.problem });
  const kept = Array.isArray(fileState.setAside) ? fileState.setAside.filter((n) => typeof n === 'string') : [];
  if (kept.length) {
    notes.push({
      kind: 'info',
      text: `${kept.length === 1 ? 'An earlier settings file was' : `${kept.length} earlier settings files were`} kept in the data folder: ${kept.join(', ')}.`,
    });
  }
  return notes;
}
