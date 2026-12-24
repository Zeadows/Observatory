// Words and small decisions for permissions (S2b): the profile picker, the indicator in the
// chat header, the ask card's scope buttons, the saved "always" rules and the decisions in
// "What was sent". Pure: runs under `node --test`.
//
// Nothing here decides what the model may do. The Rust permission engine decides every tool
// call when it runs; the page only shows its state (`permissions_get`) and sends the owner's
// choices. Showing a profile never grants anything.

import { TOOL_LABEL, toolName } from './toolfmt.js';

/** The profiles as the core lists them, used until its answer arrives (all but Chat Only off). */
export const FALLBACK_PROFILES = [
  { id: 'chatOnly', label: 'Chat Only', summary: 'The model sees this chat, your attachments, custom instructions and skills you turn on. No workspace tools.', grants: [], available: true, reason: null },
  { id: 'chatWeb', label: 'Chat + Web', summary: '', grants: ['network'], available: false, reason: 'Web access isn’t built yet.' },
  { id: 'coding', label: 'Coding', summary: '', grants: ['read', 'write'], available: false, reason: 'Loading…' },
  { id: 'codingWeb', label: 'Coding + Web', summary: '', grants: ['read', 'write', 'network'], available: false, reason: 'Web access isn’t built yet.' },
];

const PROFILE_ICON = { chatOnly: 'chat', chatWeb: 'chat', coding: 'code', codingWeb: 'code' };

/** The Bypass banner, from what the core says commands can reach on this PC (platform.js). */
export function bypassText({ changesLimited, networkBlocked, canEmpty = false, services = false }) {
  const can = [];
  if (changesLimited) {
    can.push('read files outside your workspace');
    if (canEmpty) can.push('empty files there');
    if (!networkBlocked) can.push('use the network');
  } else {
    can.push(networkBlocked ? 'access outside files' : 'access outside files and the network');
  }
  // What the system blocks for a command itself, it can ask another program for.
  const asks = [changesLimited && 'change files', networkBlocked && 'use the network'].filter(Boolean);
  if (services && asks.length) can.push(`ask a program that is already running to ${asks.join(' or ')} for them`);
  const last = can.pop();
  return `Bypass permissions is on. Commands can ${can.length ? `${can.join(', ')} and ${last}` : last}.`;
}

/** The profiles from a `permissions_get` answer (only well-formed entries), else the fallback. */
export function profileList(perm) {
  const list = Array.isArray(perm?.profiles)
    ? perm.profiles.filter((p) => p && typeof p.id === 'string' && typeof p.label === 'string')
    : [];
  return list.length ? list : FALLBACK_PROFILES;
}

/** One profile by id (Chat Only when unknown: the default never grants anything). */
export function profileById(perm, id) {
  const list = profileList(perm);
  return list.find((p) => p.id === id) ?? list.find((p) => p.id === 'chatOnly') ?? FALLBACK_PROFILES[0];
}

/** The icon name for a profile. */
export const profileIcon = (id) => PROFILE_ICON[id] ?? 'chat';

/** Whether a profile grants reading files (the folders bar and the Developer wording). */
export function grantsRead(profile) {
  return Array.isArray(profile?.grants) && profile.grants.includes('read');
}

/** H2: whether a profile grants changing files (each change still approved as set). */
export function grantsWrite(profile) {
  return Array.isArray(profile?.grants) && profile.grants.includes('write');
}

/** H2: the edit approval settings, as the core lists them (`editApprovals`), else these. */
export const FALLBACK_EDIT_APPROVALS = [
  { id: 'askEach', label: 'Ask before each edit', summary: 'Every change waits for you, with its diff.' },
  { id: 'oncePerTask', label: 'Ask once per task', summary: 'The first change of a reply waits; allowing it for the reply lets the rest of that reply’s changes in the same folder go ahead.' },
  { id: 'allowInFolder', label: 'Allow in the workspace folders', summary: 'Changes in your workspace folders go ahead without asking.' },
];

/** The edit approval list from a `permissions_get` answer (well-formed entries), else the fallback. */
export function editApprovalList(perm) {
  const list = Array.isArray(perm?.editApprovals)
    ? perm.editApprovals.filter((a) => a && typeof a.id === 'string' && typeof a.label === 'string')
    : [];
  return list.length ? list : FALLBACK_EDIT_APPROVALS;
}

/** The current edit approval (Ask before each edit when unknown: the safest). */
export function editApprovalOf(perm) {
  const list = editApprovalList(perm);
  return list.find((a) => a.id === perm?.editApproval) ?? list.find((a) => a.id === 'askEach') ?? FALLBACK_EDIT_APPROVALS[0];
}

/** Whether moving from one edit approval to another asks less (a raise: confirmed natively). */
export function isEditRaise(from, to) {
  const order = ['askEach', 'oncePerTask', 'allowInFolder'];
  return order.indexOf(to) > order.indexOf(from);
}

/** This chat's profile from a `permissions_get` answer (Chat Only until it arrives). */
export function chatProfile(perm) {
  return profileById(perm, perm?.chat?.profile ?? 'chatOnly');
}

/**
 * The settings the Developer wording reads (`devState`), with "Developer mode" set to whether
 * this chat's profile grants Read. The core's folder lists are kept as they are.
 */
export function settingsForChat(settings, perm) {
  if (!settings || typeof settings !== 'object') return settings;
  const dev = settings.developer && typeof settings.developer === 'object' ? settings.developer : {};
  const read = grantsRead(chatProfile(perm));
  const usable = Array.isArray(dev.usableFolders) ? dev.usableFolders : [];
  return {
    ...settings,
    developer: { ...dev, requested: read, active: read && usable.length > 0 },
  };
}

/**
 * The indicator in the chat header: { label, title }. It names the chat's profile and, when
 * reading is allowed, how many folders and whether each lookup is asked first.
 */
export function indicatorText(perm) {
  const p = chatProfile(perm);
  const parts = [`${p.label}: ${p.summary || 'no tools'}`];
  if (grantsRead(p)) {
    const n = Array.isArray(perm?.workspace) ? perm.workspace.length : 0;
    const write = grantsWrite(p);
    parts.push(n
      ? (write ? `Can read and change ${n} folder${n === 1 ? '' : 's'}.` : `Can read ${n} folder${n === 1 ? '' : 's'}, never change them.`)
      : 'No folders yet, so it answers like a normal chat.');
    if (write && n) {
      parts.push(`${editApprovalOf(perm).label}; moving, deleting and replacing a whole file are always asked.`);
    }
    parts.push(perm?.askFirst ? 'Asks before each lookup.' : 'Looks things up without asking.');
    const a = Array.isArray(perm?.chat?.approvals) ? perm.chat.approvals.length : 0;
    if (a) parts.push(`${a} lookup${a === 1 ? '' : 's'} allowed for this chat.`);
  }
  parts.push('Click to change what this chat may do.');
  return { label: p.label, title: parts.join(' ') };
}

/** Why the chip shows Manual for a chat set to Bypass while its model is on another computer. */
export const REMOTE_BYPASS_NOTE = 'Bypass is set for this chat, but requests to another computer use Manual.';

/**
 * The permission mode a reply in this chat actually gets: `{ id, label, summary, configured }`,
 * or null before the state arrives. Rust runs Bypass as Manual for a model on another computer
 * (`remote`), so the chip says Manual then, and why.
 */
export function effectiveMode(perm, remote) {
  const modes = Array.isArray(perm?.permissionModes) ? perm.permissionModes : [];
  const set = modes.find((entry) => entry?.id === perm?.chat?.permissionMode);
  if (!set) return null;
  if (remote && set.id === 'bypass') {
    const manual = modes.find((entry) => entry?.id === 'manual');
    return {
      id: 'manual',
      label: manual?.label ?? 'Manual',
      summary: [manual?.summary, REMOTE_BYPASS_NOTE].filter(Boolean).join(' '),
      configured: set.id,
    };
  }
  return { id: set.id, label: set.label, summary: set.summary, configured: set.id };
}

/** The line under the picker's title: where the choice applies. */
export function pickerWhere(perm) {
  return perm?.chat?.id
    ? 'For this chat, until Observatory closes. The default for new chats is in Settings › Developer.'
    : 'For the chat you are about to start. The default for new chats is in Settings › Developer.';
}

/** Whether moving from `from` to `to` is a raise (it grants something `from` does not). */
export function isRaise(from, to) {
  const have = new Set(Array.isArray(from?.grants) ? from.grants : []);
  return (Array.isArray(to?.grants) ? to.grants : []).some((c) => !have.has(c));
}

/** The note under the picker when raising needs a confirmation the app can't show yet. */
export function confirmNote(perm) {
  if (perm?.confirm?.available !== false) return null;
  return typeof perm.confirm.note === 'string' && perm.confirm.note
    ? perm.confirm.note
    : 'Giving the model more access needs a confirmation window, which isn’t available in this build.';
}

// ---- the ask card ----------------------------------------------------------------------------

/** The scope line on an ask card: which folder(s) the lookup would reach. */
export function askScopeText(scope) {
  const folders = Array.isArray(scope?.folders) ? scope.folders.filter((f) => typeof f === 'string') : [];
  if (!folders.length) return 'Within your allowed folders.';
  if (folders.length === 1) return `In ${folders[0]}`;
  return `In ${folders.length} folders: ${folders.join('; ')}`;
}

/**
 * The scope buttons on an ask card, in order: [{ scope, label, title }]. "Always for this
 * folder" only when the lookup reaches exactly one folder (`canAlways`).
 */
export function askScopeButtons(tool, scope) {
  if (scope?.kind === 'command') {
    const buttons = [{ scope: 'once', label: 'Allow once', title: 'Run this command once.' }];
    if (scope.canTrustProject) {
      buttons.push({ scope: 'trustProject', label: 'Trust project', title: 'Allow this project to run its tests, builds and code checks in Auto. Revoke in Settings.' });
    }
    return buttons;
  }
  // H2: a change is allowed once, or (Ask once per task) for the rest of this reply.
  if (scope?.kind === 'change') {
    const list = [{ scope: 'once', label: 'Allow', title: 'Make this change. A checkpoint is kept, so you can undo it.' }];
    if (scope.canTask === true) {
      list.push({ scope: 'task', label: 'Allow changes for this reply', title: 'Make this change and the rest of this reply’s changes in the same folder without asking again (moving, deleting and replacing a whole file still ask).' });
    }
    return list;
  }
  // D20: once only; "Run without asking" is a setting in Library, confirmed natively.
  if (scope?.kind === 'plugin') return [{ scope: 'once', label: 'Allow once', title: 'Send this call to the plug-in once.' }];
  // H7: once only, whatever the mode.
  if (scope?.kind === 'memory') return [{ scope: 'once', label: 'Save this memory', title: 'Save this note with exactly this text. You can edit or delete it in Library › Memory.' }];
  const name = (TOOL_LABEL[tool] || 'this lookup').toLowerCase();
  const list = [{ scope: 'once', label: 'Allow once', title: 'Run this lookup only.' }];
  // Only what Rust accepts: a lookup for another computer is allowed once (`canChat: false`).
  if (scope?.canChat !== false) {
    list.push({ scope: 'chat', label: 'Allow for this chat', title: `Allow ${name} in the same folders for the rest of this chat, until Observatory closes.` });
  }
  if (scope?.canAlways === true) {
    const [folder] = scope.folders;
    list.push({ scope: 'always', label: 'Always for this folder', title: `Always allow ${name} in ${folder}, without asking. Asks you to confirm first; listed in Settings › Developer › Saved permissions.` });
  }
  return list;
}

/** The card's text after an answer. */
export function answeredText(scope, kind = null) {
  if (kind === 'memory' && scope === 'once') return 'Saving it…'; // H7
  switch (scope) {
    case 'chat': return 'Allowed for this chat. Running it…';
    case 'always': return 'Always allowed for this folder. Running it…';
    case 'task': return 'Allowed for this reply. Making the change…';
    case 'deny': return 'Denied. Telling the model…';
    default: return 'Allowed. Running it…';
  }
}

// ---- saved rules (Settings › Developer) --------------------------------------------------------

const EFFECT = { allow: 'Always allow', ask: 'Always ask', deny: 'Never allow' };

/** The saved rules from a `permissions_get` answer, newest first, well-formed only. */
export function ruleList(perm) {
  const list = Array.isArray(perm?.rules)
    ? perm.rules.filter((r) => r && typeof r.effect === 'string' && typeof r.scope === 'string')
    : [];
  return [...list].sort((a, b) => String(b.addedAt ?? '').localeCompare(String(a.addedAt ?? '')));
}

/** One rule as { head, where, title }: "Always allow Read file" / "in D:\proj". */
export function ruleText(rule) {
  const effect = EFFECT[rule?.effect] ?? String(rule?.effect ?? 'Rule');
  const tool = rule?.tool && rule.tool !== '*' ? toolName(rule.tool) : 'every lookup';
  const where = rule?.scopeKind === 'host' ? `on ${rule.scope}` : rule?.scopeKind === 'server' ? `of the plug-in ${rule.scope}` : `in ${rule?.scope ?? ''}`;
  const added = typeof rule?.addedAt === 'string' && rule.addedAt ? ` Added ${rule.addedAt.slice(0, 10)}.` : '';
  return { head: `${effect} ${tool}`, where, title: `${effect} ${tool} ${where}.${added}` };
}

/** A stable key for a rule (to rebuild the list only when it changes). */
export const ruleKey = (r) => [r?.effect, r?.capability, r?.tool, r?.scopeKind, r?.scope].join('\u0001');

// ---- "What was sent" ---------------------------------------------------------------------------

const DECISION = { allow: 'allowed', ask: 'asked', deny: 'refused' };
const RULE = {
  skill: 'skills are always allowed',
  chatApproval: 'allowed for this chat',
  savedAllow: 'a saved “always” rule',
  savedAsk: 'a saved “ask” rule',
  savedDeny: 'a saved “never” rule',
  askFirst: '“Ask before each lookup” is on',
  notOffered: 'no tools were offered',
  limit: 'the lookup limit was reached',
  unknownTool: 'not a tool Observatory has',
  // H1: not run by the call checks (the model was sent a correction).
  invalidCall: 'the call didn’t fit the tool, so the model was told how to fix it',
  repeat: 'the same call was already made in this reply',
  unavailable: 'that kind of access isn’t built yet',
  outsideWorkspace: 'outside the allowed folders',
  // H2: changes.
  alwaysConfirm: 'moving, deleting and replacing a whole file are always asked',
  askEachEdit: '“Ask before each edit” is on',
  askOnce: '“Ask once per task”: the first change of this reply here',
  taskApproval: 'you allowed changes for this reply',
  editsAllowed: '“Allow in the workspace folders” is on',
  // D20: plug-ins.
  pluginOff: 'the plug-in is off for this chat',
  pluginToolOff: 'the plug-in’s tool is switched off or changed',
  pluginRemote: 'plug-ins are never used by a model on another computer',
  planReadOnly: 'Plan mode only reads',
  pluginNotSure: 'you marked what it does as not sure',
  pluginAllowed: 'you let this tool run without asking',
  pluginAsk: 'this tool asks every time',
  // H7: notes the model proposes.
  memoryProposal: 'every note for memory needs your approval, in every mode',
  memoryOff: 'proposing notes is switched off',
  memoryRemote: 'a model on another computer can’t propose notes',
  memoryRefused: 'the note could not be saved as it was written',
  afterPlugin: 'the reply had read a plug-in’s result, so every command and change asks',
};
const ANSWER = { once: 'you allowed it once', chat: 'you allowed it for this chat', always: 'you always allowed it', task: 'you allowed changes for this reply', deny: 'you denied it', timeout: 'no answer in time', stopped: 'the reply was stopped', revoked: 'permission was withdrawn' };

/** How an ask was answered ("you allowed it once"), or null when that wasn't recorded. */
export const answerWords = (answer) => (answer ? ANSWER[answer] ?? String(answer) : null);

/** One recorded decision as a line: "Read file: allowed (the profile allows it; Coding)". */
export function decisionLine(d) {
  const tool = d?.tool === 'load_skill' ? 'Load skill' : toolName(d?.tool ?? 'tool');
  const what = DECISION[d?.decision] ?? String(d?.decision ?? '?');
  const profileRule = d?.decision === 'allow' ? 'the profile allows it' : 'the chat’s profile doesn’t allow it';
  const why = [d?.rule === 'profile' ? profileRule : RULE[d?.rule] ?? d?.rule];
  if (d?.answer) why.push(answerWords(d.answer));
  if (d?.timedOut) why.push('stopped: it took too long');
  const profile = typeof d?.profile === 'string' ? profileById(null, d.profile).label : null;
  if (profile) why.push(profile);
  const n = Array.isArray(d?.scope) ? d.scope.length : 0;
  if (n) why.push(`${n} folder${n === 1 ? '' : 's'}`);
  return `${tool}: ${what} (${why.filter(Boolean).join('; ')})`;
}
