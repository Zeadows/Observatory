// Words and small decisions for permissions (S2b): the profile picker, the indicator in the
// chat header, the ask card's scope buttons, the saved "always" rules and the decisions in
// "What was sent". Pure: runs under `node --test`.
//
// Nothing here decides what the model may do. The Rust permission engine decides every tool
// call when it runs; the page only shows its state (`permissions_get`) and sends the owner's
// choices. Showing a profile never grants anything.

import { TOOL_LABEL } from './toolfmt.js';

/** The profiles as the core lists them, used until its answer arrives (all but Chat Only off). */
export const FALLBACK_PROFILES = [
  { id: 'chatOnly', label: 'Chat Only', summary: 'The model only sees what you type and attach. No tools.', grants: [], available: true, reason: null },
  { id: 'chatWeb', label: 'Chat + Web', summary: '', grants: ['network'], available: false, reason: 'Web access isn’t built yet.' },
  { id: 'coding', label: 'Coding', summary: '', grants: ['read'], available: false, reason: 'Loading…' },
  { id: 'codingWeb', label: 'Coding + Web', summary: '', grants: ['read', 'network'], available: false, reason: 'Web access isn’t built yet.' },
];

const PROFILE_ICON = { chatOnly: 'chat', chatWeb: 'chat', coding: 'code', codingWeb: 'code' };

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
    parts.push(n ? `Can read ${n} folder${n === 1 ? '' : 's'}, never change them.` : 'No folders yet, so it answers like a normal chat.');
    parts.push(perm?.askFirst ? 'Asks before each lookup.' : 'Looks things up without asking.');
    const a = Array.isArray(perm?.chat?.approvals) ? perm.chat.approvals.length : 0;
    if (a) parts.push(`${a} lookup${a === 1 ? '' : 's'} allowed for this chat.`);
  }
  parts.push('Click to change what this chat may do.');
  return { label: p.label, title: parts.join(' ') };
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
  const name = (TOOL_LABEL[tool] || 'this lookup').toLowerCase();
  const list = [
    { scope: 'once', label: 'Allow once', title: 'Run this lookup only.' },
    { scope: 'chat', label: 'Allow for this chat', title: `Allow ${name} in the same folders for the rest of this chat, until Observatory closes.` },
  ];
  if (scope?.canAlways === true) {
    const [folder] = scope.folders;
    list.push({ scope: 'always', label: 'Always for this folder', title: `Always allow ${name} in ${folder}, without asking. Asks you to confirm first; listed in Settings › Developer › Saved permissions.` });
  }
  return list;
}

/** The card's text after an answer. */
export function answeredText(scope) {
  switch (scope) {
    case 'chat': return 'Allowed for this chat. Running it…';
    case 'always': return 'Always allowed for this folder. Running it…';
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
  const tool = rule?.tool && rule.tool !== '*' ? (TOOL_LABEL[rule.tool] || rule.tool) : 'every lookup';
  const where = rule?.scopeKind === 'host' ? `on ${rule.scope}` : `in ${rule?.scope ?? ''}`;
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
};
const ANSWER = { once: 'you allowed it once', chat: 'you allowed it for this chat', always: 'you always allowed it', deny: 'you denied it', timeout: 'no answer in time', stopped: 'the reply was stopped', revoked: 'permission was withdrawn' };

/** One recorded decision as a line: "Read file: allowed (the profile allows it; Coding)". */
export function decisionLine(d) {
  const tool = TOOL_LABEL[d?.tool] || (d?.tool === 'load_skill' ? 'Load skill' : String(d?.tool ?? 'tool'));
  const what = DECISION[d?.decision] ?? String(d?.decision ?? '?');
  const profileRule = d?.decision === 'allow' ? 'the profile allows it' : 'the chat’s profile doesn’t allow it';
  const why = [d?.rule === 'profile' ? profileRule : RULE[d?.rule] ?? d?.rule];
  if (d?.answer) why.push(ANSWER[d.answer] ?? d.answer);
  if (d?.timedOut) why.push('stopped: it took too long');
  const profile = typeof d?.profile === 'string' ? profileById(null, d.profile).label : null;
  if (profile) why.push(profile);
  const n = Array.isArray(d?.scope) ? d.scope.length : 0;
  if (n) why.push(`${n} folder${n === 1 ? '' : 's'}`);
  return `${tool}: ${what} (${why.filter(Boolean).join('; ')})`;
}
