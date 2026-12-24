// S15: the branch tree and the "files on disk" notice, in words. The core sends the tree as rows
// (chat_branches): a row is a run of messages without a choice in it, parents before children.
// Pure: runs under `node --test`.

import { baseName } from './toolfmt.js';

const branchCount = (n, one, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

/** The rows as the tree shows them: { id, parent, level, pos, size, shown, title, meta, name }. */
export function branchTreeRows(rows) {
  const list = Array.isArray(rows) ? rows.filter((r) => typeof r?.id === 'string') : [];
  return list.map((r, i) => {
    const size = Number.isInteger(r.count) && r.count > 0 ? r.count : 1;
    const pos = Number.isInteger(r.index) && r.index > 0 ? r.index : 1;
    const who = r.role === 'user' ? 'You' : 'Reply';
    // A reply often starts with a Markdown heading; its marks are noise on one line.
    const title = `${who}: ${String(r.text ?? '').replace(/^#+\s*/, '') || '(no text)'}`;
    const meta = [
      size > 1 ? `Version ${pos} of ${size}` : '',
      branchCount(r.messages ?? 0, 'message'),
      r.changes > 0 ? `${branchCount(r.changes, 'file change')} not undone` : '',
    ].filter(Boolean).join(' · ');
    return {
      id: r.id,
      parent: Number.isInteger(r.parent) && r.parent >= 0 && r.parent < i ? r.parent : null,
      level: (Number.isInteger(r.depth) ? r.depth : 0) + 1,
      pos,
      size,
      shown: r.shown === true,
      title,
      meta,
      name: `${title}. ${meta}${r.shown === true ? '. Shown now' : ''}`,
    };
  });
}

/** Whether the tree has a choice in it (one row and nothing hidden is a chat without versions). */
export function branchTreeHasChoice(rows) {
  return Array.isArray(rows) && rows.length > 1;
}

/** The row a key moves to from row `i`, or null when the key does nothing there. */
export function branchTreeMove(rows, i, key) {
  const last = rows.length - 1;
  const to = {
    ArrowDown: () => i + 1,
    ArrowUp: () => i - 1,
    Home: () => 0,
    End: () => last,
    ArrowLeft: () => rows[i]?.parent ?? -1,
    ArrowRight: () => rows.findIndex((r) => r.parent === i),
  }[key]?.();
  return Number.isInteger(to) && to >= 0 && to <= last && to !== i ? to : null;
}

const FILE_WORDS = { create: 'added', mkdir: 'added', delete: 'deleted', rmdir: 'deleted', move: 'moved' };

/** The files of one reply, each once: "app.py (changed twice)" reads worse than a short list. */
function branchFileNames(files) {
  const seen = new Map();
  for (const f of Array.isArray(files) ? files : []) {
    const path = String(f?.path ?? '');
    if (!path) continue;
    const words = f.kind === 'move' && f.to ? `moved to ${baseName(f.to)}` : FILE_WORDS[f.kind] ?? 'changed';
    const had = seen.get(path);
    seen.set(path, { path, name: baseName(path), words: had && had.words !== words ? 'changed' : words });
  }
  return [...seen.values()];
}

/**
 * The notice for files that a branch not shown left on disk (chat_branch_files), or null when
 * there are none: { title, text, replies: [{ messageId, question, files, canUndo, reason }],
 * commandReplies, more, key }. It comes from the saved records, not from looking at the disk, so it
 * says "may". When commands are all there is, it is raised once for each reply that ran them:
 * `seen` has the ones already mentioned. `key` changes when there is something new to say, so a closed notice stays closed
 * until then.
 */
export function branchFilesNotice(report, seen = []) {
  const replies = (Array.isArray(report?.replies) ? report.replies : []).map((r) => ({
    messageId: r.messageId,
    question: r.question || 'A reply in another version',
    files: branchFileNames(r.files),
    canUndo: r.canUndo === true,
    reason: r.canUndo === true ? '' : String(r.reason || 'These changes can’t be undone.'),
  }));
  const commands = Number.isInteger(report?.commands) ? report.commands : 0;
  const commandReplies = (Array.isArray(report?.commandReplies) ? report.commandReplies : []).filter((r) => typeof r === 'string');
  const pluginCalls = Number.isInteger(report?.pluginCalls) ? report.pluginCalls : 0;
  if (!replies.length && !commands && !pluginCalls) return null;
  if (!replies.length && commandReplies.length && commandReplies.every((r) => seen.includes(r))) return null;
  // Plug-in calls (D20) that may change files: like a command, nothing records what they did.
  const what = [commands && branchCount(commands, 'command'), pluginCalls && branchCount(pluginCalls, 'plug-in call')].filter(Boolean).join(' and ');
  const by = [commands && 'a command', pluginCalls && 'a plug-in'].filter(Boolean).join(' or ');
  const ran = what ? `Another version also ran ${what}. Undo can’t put back what ${by} changed.` : '';
  const key = JSON.stringify([replies.map((r) => [r.messageId, r.files.length, r.canUndo]), commands, commandReplies, ...(pluginCalls ? [pluginCalls] : [])]);
  if (!replies.length) {
    return {
      title: `Another version of this chat ran ${what}`,
      text: 'Files on disk may include what they changed. Switching versions never changes files.',
      replies, commandReplies, more: 0, key,
    };
  }
  const names = new Set(replies.flatMap((r) => r.files.map((f) => f.path)));
  return {
    title: `Files on disk may include changes from another version of this chat (${branchCount(names.size, 'file')})`,
    text: ['Switching versions never changes files.', ran].filter(Boolean).join(' '),
    replies,
    commandReplies,
    more: Number.isInteger(report.more) ? report.more : 0,
    key,
  };
}

const SEEN_KEY = 'observatory.branches.commandsSeen';
const SEEN_MAX = 500;

/** The replies whose commands the notice already mentioned (ids). [] when nothing is readable. */
export function readSeenCommands(storage) {
  try {
    const list = JSON.parse(storage?.getItem(SEEN_KEY) ?? '[]');
    return Array.isArray(list) ? list.filter((r) => typeof r === 'string') : [];
  } catch {
    return [];
  }
}

/** Remembers `replies` as mentioned; the oldest go past SEEN_MAX. */
export function saveSeenCommands(storage, replies) {
  const seen = readSeenCommands(storage);
  const fresh = replies.filter((r) => !seen.includes(r));
  if (!fresh.length) return;
  try {
    storage?.setItem(SEEN_KEY, JSON.stringify([...seen, ...fresh].slice(-SEEN_MAX)));
  } catch { /* a page preference only: the notice comes again */ }
}
