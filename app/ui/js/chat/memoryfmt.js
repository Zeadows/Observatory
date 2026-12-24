// H7: the words for memory: Library › Memory, "Remember this", the card for a note the model
// proposes, "Memories used" under a reply and its part of "What was sent". Pure: no DOM, so it
// runs under `node --test`. Shapes are those of the contract doc, section "Stage H7".

import { formatInt } from '../settings/prefs.js';
import { workflowOrigin } from './msgwindow.js';
import { visible } from './pluginfmt.js';

const many = (n, one, more = `${one}s`) => `${formatInt(n)} ${n === 1 ? one : more}`;

/** The settings key `memory`, as it is before anything is changed (Rust: memory/settings.rs). */
export const MEMORY_DEFAULTS = { about: false, project: false, propose: false, answerTokens: 600 };
export const TOKENS_MIN = 100;
export const TOKENS_MAX = 4000;

/** A note's limits, as the core has them (used until its list arrives). */
export const NOTE_LIMITS = { title: 120, body: 1200 };

/** The switches: [key, title, help]. */
export const SWITCHES = [
  ['about', 'Use notes about me', 'In every chat with a model on this PC, Chat Only chats too.'],
  ['project', 'Use project notes', 'In Coding chats, the notes of the chat’s workspace folders.'],
  ['propose', 'Let the model propose notes', 'Adds one small tool to Coding chats. Every note it proposes waits for you on a card with the exact text, in every permission mode. At most two for each reply.'],
];

export const memorySettings = (settings) => ({ ...MEMORY_DEFAULTS, ...settings?.memory });

/** Whether any chat may use notes: "Remember this" is offered only then. */
export const memoryOn = (settings) => {
  const m = memorySettings(settings);
  return m.about || m.project;
};

/** "24 Dec 2026", or '' when there is no date. */
export function dayText(iso) {
  const at = new Date(iso ?? '');
  if (!iso || Number.isNaN(at.getTime())) return '';
  return at.toLocaleDateString('en-GB', { day: 'numeric', month: 'short', year: 'numeric' });
}

// ---- text that hides nothing ---------------------------------------------------------------

/** A note's text to read, with every character nobody can see written out (a tab as spaces). */
export const readable = (text) => visible(String(text ?? '').replaceAll('\t', '    '), { lines: true });

// Hidden characters no writing needs. Joiners and emoji style marks stay: the core knows where they belong.
const HIDDEN = /(?![\n\t\u200c\u200d\ufe0e\ufe0f])[\p{Cc}\p{Cf}\p{Zl}\p{Zp}\p{Default_Ignorable_Code_Point}\u2800]/gu;

/** Text for a form: a hidden character is written out, so it can be seen and deleted there. */
export const unhidden = (text) => String(text ?? '').replace(/\r\n?/g, '\n')
  .replace(HIDDEN, (c) => `\\u{${c.codePointAt(0).toString(16)}}`);

/** A scope's name, with its folder when another one in `scopes` has the same name. */
export function scopeLabel(scope, scopes = []) {
  const twin = scope.folder && scopes.some((s) => s.id !== scope.id && s.name === scope.name);
  return visible(twin ? `${scope.name} (${scope.folder})` : scope.name);
}

// ---- the Library page --------------------------------------------------------------------

/** Under a scope's name. */
export function scopeLine(scope) {
  if (scope.state !== 'ok') return scope.reason ?? 'It can’t be read.';
  const n = scope.memories?.length ?? 0;
  const bits = [n ? many(n, 'note') : 'No notes yet'];
  const pinned = (scope.memories ?? []).filter((m) => m.pinned).length;
  if (pinned) bits.push(`${formatInt(pinned)} pinned`);
  if (scope.kind === 'project' && !scope.current) bits.push('not one of the workspace folders now');
  return bits.join(' · ');
}

const seen = (items) => (items ?? []).map((x) => visible(x));
const list = (items) => (items.length < 2 ? items.join('') : `${items.slice(0, -1).join(', ')} and ${items.at(-1)}`);

/** Where a note came from, in one sentence. */
export function sourceText(source) {
  const chat = source?.chat ? ` in “${visible(source.chat)}”` : '';
  const after = source?.after?.length ? `, after reading ${list(seen(source.after))}` : '';
  switch (source?.kind) {
    case 'reply': return `From a reply${chat}${after}`;
    case 'proposal': return `Proposed by the model${chat}${after}; you approved it`;
    case 'import': return `Imported${source.file ? ` from ${visible(source.file)}` : ''}`;
    default: return 'Written by you';
  }
}

/** When it was last used: "Last used 24 Dec 2026 · 2 chats". */
export function usedText(note) {
  if (!note.lastUsedAt) return 'Not used yet';
  const n = note.usedIn?.length ?? 0;
  return [`Last used ${dayText(note.lastUsedAt)}`, n ? many(n, 'chat') : ''].filter(Boolean).join(' · ');
}

/** A scope's notes that hold every word of `query`, pinned first, then the newest. */
export function shownNotes(memories, query = '') {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  return (memories ?? [])
    .filter((m) => {
      const text = `${m.title}\n${m.body}`.toLowerCase();
      return words.every((w) => text.includes(w));
    })
    .sort((a, b) => Number(Boolean(b.pinned)) - Number(Boolean(a.pinned))
      || (a.pinned ? String(a.pinnedAt).localeCompare(String(b.pinnedAt)) : 0)
      || String(b.createdAt).localeCompare(String(a.createdAt)));
}

/** What an import did: { text, kind }. */
export function importText(r) {
  const bits = [r.added ? `${many(r.added, 'note')} added` : 'Nothing was added'];
  if (r.double) bits.push(`${formatInt(r.double)} already here`);
  let text = `${bits.join(', ')}.`;
  const refused = r.refused ?? [];
  if (refused.length) text += ` Left out: ${refused.map((x) => `“${visible(x.title) || 'no title'}” (${x.reason})`).join(' ')}`;
  return { text, kind: refused.length ? 'warn' : 'info' };
}

/** What a chosen file holds, before anything is saved: { count, summary, notes: [{ title, body, tags, reason }] }. */
export function importView(preview) {
  const notes = preview?.notes ?? [];
  const count = notes.filter((n) => !n.reason && !n.double).length;
  const bits = [count ? `${many(count, 'note')} to save` : 'Nothing to save'];
  const double = notes.filter((n) => n.double).length;
  const refused = notes.filter((n) => n.reason).length;
  if (double) bits.push(`${formatInt(double)} already here`);
  if (refused) bits.push(`${formatInt(refused)} left out`);
  return {
    count,
    summary: `${bits.join(', ')}.`,
    notes: notes.map((n) => ({
      title: visible(n.title) || 'No title',
      body: n.reason ? '' : readable(n.body),
      reason: n.reason ?? null,
      tags: [n.reason && ['Left out', true], n.double && ['Already here', false], n.flagged && ['Reads like instructions', true]].filter(Boolean),
    })),
  };
}

/** What is wrong with the form, before it is sent: { field, message }, or null. */
export function checkNote({ title, body }, limits = NOTE_LIMITS) {
  if (!title.trim()) return { field: 'title', message: 'Give the note a title.' };
  if (title.trim().length > limits.title) return { field: 'title', message: `A title is at most ${formatInt(limits.title)} characters.` };
  if (!body.trim()) return { field: 'body', message: 'Write what should be remembered.' };
  const n = body.trim().length;
  if (n > limits.body) return { field: 'body', message: `This is ${formatInt(n)} characters, and a note holds ${formatInt(limits.body)}. Keep only what a new chat needs.` };
  return null;
}

/** The size line under the form: { text, warn }. */
export function noteCount(body, limits = NOTE_LIMITS) {
  const n = body.trim().length;
  return { text: `${formatInt(n)} of ${formatInt(limits.body)} characters`, warn: n > limits.body };
}

/** "Remember this": a draft from a reply's text or the part of it that is selected. */
export function draftFrom(text) {
  const body = unhidden(text).trim();
  const first = body.split('\n').map((l) => l.replace(/^[\s#>*\-+\d.)`]+/, '').replace(/[*_`]+/g, '').trim()).find(Boolean) ?? '';
  const words = first.split(/(?<=[.!?])\s/)[0].replace(/[.:]$/, '');
  const title = words.length <= 60 ? words : `${words.slice(0, 60).replace(/\s+\S*$/, '')}…`;
  return { title, body };
}

/** What the "Remember this" form says about where its text comes from. */
export function draftSource(msg) {
  const from = visible(workflowOrigin(msg));
  if (!from) return 'A note for future chats. Shorten it to what a new chat needs to know.';
  return `Copied from a workflow’s text (${from}). The model did not write it, and it may hold what a file or another model said. Read it before you save it: future chats are given it.`;
}

// ---- the card for a proposed note --------------------------------------------------------

/**
 * What the card says around the exact text: { title, body, size, where, notes: [{ text, warn }] }.
 * Characters nobody can see are written out, so what is approved is what is read.
 */
export function proposalView(memory) {
  const m = memory ?? {};
  const now = seen(m.readInReply);
  const before = seen(m.readEarlier);
  const scope = visible(m.scopeName ?? '');
  const notes = [{ text: `If you save it, future chats in ${scope || 'this project'} are given this text.`, warn: false }];
  if (now.length) notes.push({ text: `Before it proposed this, the reply read ${list(now)}. Text in there can try to plant a note.`, warn: true });
  if (before.length) notes.push({ text: `Earlier in this chat the model read ${list(before)}.`, warn: true });
  if (!now.length && !before.length) notes.push({ text: 'The model had read no files, command output, plug-in results, knowledge passages, skills, saved notes, attachments or text from a workflow in this chat.', warn: false });
  if (m.copiedFrom) notes.push({ text: `This text stands word for word in ${visible(m.copiedFrom)}.`, warn: true });
  if (m.flagged) notes.push({ text: 'It reads like instructions to a model, not like a fact. Save it only if you want every future chat here to see that.', warn: true });
  return {
    title: visible(m.title ?? ''),
    body: visible(m.body ?? '', { lines: true }),
    size: many(String(m.body ?? '').length, 'character'),
    where: [scope, visible(m.folder ?? '')].filter(Boolean).join(' · '),
    notes,
  };
}

// ---- under a reply, and "What was sent" --------------------------------------------------

const matchText = (m) => (m.pinned ? 'pinned'
  : [m.embeddingMatch && 'by meaning', m.keywordMatch && 'by keywords'].filter(Boolean).join(' and ').replace(/^by/, 'found by'));

/** A reply's memory record for the page, or null when memory was off. */
export function memoryUsedView(record) {
  if (!record || typeof record !== 'object') return null;
  const memories = Array.isArray(record.memories) ? record.memories : [];
  return {
    label: memories.length ? `Memories used: ${formatInt(memories.length)}` : 'Memories used: none',
    names: (Array.isArray(record.scopes) ? record.scopes : []).map((s) => visible(s.name ?? '')).filter(Boolean),
    note: typeof record.note === 'string' ? record.note : null,
    quiet: record.quiet === true,
    message: typeof record.message === 'string' ? record.message : null,
    sentChars: typeof record.sentChars === 'number' ? record.sentChars : null,
    budget: typeof record.budget === 'number' ? record.budget : null,
    memories: memories.map((m) => ({
      title: visible(m.title ?? 'A note'), text: readable(m.text), scope: visible(m.scopeName ?? ''),
      detail: [visible(m.scopeName ?? ''), matchText(m)].filter(Boolean).join(' · '),
      line: [visible(m.title ?? ''), visible(m.scopeName ?? ''), matchText(m)].filter(Boolean).join(' · '),
    })),
  };
}
