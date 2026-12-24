// Pure text helpers for Settings › Data › "Back up and restore" and "Trash" (no DOM), tested
// by tests/backup.test.js. Shapes are those of backup_create, restore_check, restore_stage,
// backup_status and trash_list in docs/architecture/2026-12-09-phase2c-chat-contract.md
// (section "Stage S3").

import { formatBytes, formatInt } from './prefs.js';

const plural = (n, one, many = `${one}s`) => `${formatInt(n ?? 0)} ${n === 1 ? one : many}`;

/** "9 Dec 2026, 14:32" from an ISO time; the text itself when it can't be read. */
export function whenText(iso) {
  const at = new Date(iso ?? '');
  if (Number.isNaN(at.getTime())) return String(iso ?? '');
  return at.toLocaleString('en-GB', { day: 'numeric', month: 'short', year: 'numeric', hour: '2-digit', minute: '2-digit' });
}

/** What a backup holds: "12 chats · 4 attached files · 2 skills · 1 chat in the trash · 3.1 MB". */
export function countsText(counts) {
  if (!counts) return '';
  const bits = [plural(counts.chats, 'chat')];
  if (counts.uploads) bits.push(plural(counts.uploads, 'attached file'));
  if (counts.skills) bits.push(plural(counts.skills, 'skill'));
  if (counts.knowledge) bits.push(plural(counts.knowledge, 'knowledge collection'));
  if (counts.memory) bits.push(plural(counts.memory, 'memory file'));
  if (counts.trash) bits.push(`${plural(counts.trash, 'chat')} in the trash`);
  bits.push(formatBytes(counts.bytes ?? 0));
  return bits.join(' · ');
}

/** The line after "Back up now…" finished. */
export function backupDoneText(w) {
  const left = w.skipped?.length ? ` ${plural(w.skipped.length, 'item was', 'items were')} left out (see the backup's manifest.json).` : '';
  return `Backed up ${countsText(w.counts)} to ${w.name}. Verified: every file was read back and matched its checksum.${left}`;
}

const STORE_NAMES = {
  chats: 'Chats',
  uploads: 'Attached files',
  settings: 'Settings',
  skills: 'Skills',
  knowledge: 'Knowledge collections',
  memory: 'Memory',
  trash: 'Trash',
  manifest: 'Data versions',
};

/** One row per store of a restore check: { label, text } in plain words. */
const STORE_ORDER = ['chats', 'uploads', 'settings', 'skills', 'knowledge', 'memory', 'trash', 'manifest'];

export function storeRows(report) {
  const rank = (s) => (STORE_ORDER.includes(s) ? STORE_ORDER.indexOf(s) : STORE_ORDER.length);
  return [...(report?.stores ?? [])].sort((a, b) => rank(a.store) - rank(b.store)).map((r) => {
    const bits = [];
    if (r.replaced) bits.push(`${formatInt(r.replaced)} replaced`);
    if (r.added) bits.push(`${formatInt(r.added)} added`);
    if (r.removed) bits.push(`${formatInt(r.removed)} removed`);
    if (r.same) bits.push(`${formatInt(r.same)} unchanged`);
    return {
      label: STORE_NAMES[r.store] ?? r.store,
      text: `${plural(r.backup, 'file')} in the backup, ${formatInt(r.here)} here${bits.length ? `: ${bits.join(', ')}` : ''}`,
      changes: Boolean(r.replaced || r.added || r.removed),
    };
  });
}

/** The chats a restore would replace, bring back or remove, each with its titles listed. */
export function chatChanges(report) {
  const groups = [
    ['replaced', 'replaced by the backup’s version', 'replaced'],
    ['added', 'brought back (not here now)', 'added'],
    ['removed', 'removed (not in the backup)', 'removed'],
  ];
  return groups
    .map(([key, words, kind]) => {
      const g = report?.chats?.[key] ?? { total: 0, items: [] };
      const titles = (g.items ?? []).map((i) => i.title || '(untitled)');
      const more = g.total > titles.length ? g.total - titles.length : 0;
      return { kind, total: g.total ?? 0, heading: `${plural(g.total ?? 0, 'chat')} ${words}`, titles, more };
    })
    .filter((g) => g.total > 0);
}

/**
 * Files in the folders a restore replaces that are not Observatory's data (so in no backup):
 * the restore keeps them in the data folder's restore\kept-<time> instead of removing them.
 * null when there are none.
 */
export function keptAside(report) {
  const g = report?.keptAside ?? { total: 0, items: [] };
  if (!(g.total > 0)) return null;
  const files = (g.items ?? []).map(String);
  return {
    heading: `${plural(g.total, 'other file')} in these folders ${g.total === 1 ? 'is' : 'are'} not Observatory’s data: kept in the restore\\kept folder, not removed`,
    files,
    more: g.total > files.length ? g.total - files.length : 0,
  };
}

/**
 * S2b: what the restore would change in what the model may do, as groups { heading, items,
 * raise }. Broader settings need a confirmation when the restore is prepared; without it
 * your current permission settings are kept.
 */
export function permissionChanges(report) {
  const list = (v) => (Array.isArray(v) ? v.filter((x) => typeof x === 'string') : []);
  const raises = list(report?.permissions?.raises);
  const lowers = list(report?.permissions?.lowers);
  const out = [];
  if (raises.length) {
    out.push({ heading: `${plural(raises.length, 'permission change')} would give the model more access: you’ll be asked to confirm, or your current ones are kept`, items: raises, raise: true });
  }
  if (lowers.length) out.push({ heading: `${plural(lowers.length, 'permission change')} would give the model less access`, items: lowers, raise: false });
  return out;
}

/** The headline of a restore check. */
export function restoreHeadline(report) {
  const kind = {
    manual: 'Backup',
    'pre-import': 'Automatic backup (before an import)',
    'pre-restore': 'Automatic backup (before a restore)',
    'pre-migration': 'Automatic backup (before a data update)',
  }[report?.kind] ?? 'Backup';
  return `${kind} from ${whenText(report?.createdAt)}, made by Observatory ${report?.appVersion ?? '?'}: ${countsText(report?.counts)}.`;
}

/** Whether restoring would change anything at all. */
export function restoreChangesAnything(report) {
  return (report?.stores ?? []).some((r) => r.replaced || r.added || r.removed);
}

/** The banner text while a restore waits for the next start. */
export function pendingText(p) {
  if (!p) return '';
  const keep = p.keepPermissions === true ? ' Your current permission settings are kept.' : '';
  return `A restore is ready: the backup from ${whenText(p.createdAt)} (${plural(p.files, 'file')}) replaces your data the next time Observatory starts. Your current data is backed up automatically first.${keep} Close and reopen Observatory to apply it.`;
}

// ---- the trash --------------------------------------------------------------------------

/** "30 days left", "1 day left", "Deleted for good at the next start". */
export function daysLeftText(days) {
  if (!(days > 0)) return 'Removed for good at the next start';
  return `${plural(days, 'day')} left`;
}

/** "Deleted 9 Dec 2026, 14:32 · 3 messages · 1 attached file · 12 KB". */
export function trashDetail(item) {
  const bits = [`Deleted ${whenText(item.deletedAt)}`, plural(item.messages, 'message')];
  if (item.uploads) bits.push(plural(item.uploads, 'attached file'));
  bits.push(formatBytes(item.bytes ?? 0));
  return bits.join(' · ');
}

/** The line after "Restore all". */
export function restoreAllText(r) {
  const done = `${plural(r.restored, 'chat')} restored.`;
  if (!r.refused?.length) return done;
  return `${done} ${plural(r.refused.length, 'chat was', 'chats were')} not: ${r.refused.join(' ')}`;
}

/** What the trash keeps, for the card's description. */
export function trashExplain(days) {
  return `Deleted chats wait here for ${formatInt(days)} days with the files sent in them, then are removed for good when Observatory starts. Restoring puts a chat back exactly as it was; it never replaces a chat that is here now. Backups include the trash. Undo records of file changes stay until you delete them under Undo records below, or the oldest are removed to make room.`;
}
