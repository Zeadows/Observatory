// Words for skills and Developer mode, ported from LOCAL's public/js/skills.js, developer.js
// and settings/{skills,developer}.js. Pure: no DOM, so it runs under `node --test`.

import { bytesText } from '../format.js';
import { commandLine } from './commandsteps.js';
import { isPluginTool, pluginToolLabel } from './pluginfmt.js';

export const TOOL_LABEL = {
  run_command: 'Run command',
  list_folder: 'List folder',
  read_file: 'Read file',
  search_text: 'Search text',
  find_files: 'Find files',
  // H2: the write tools (Coding profiles, each change approved as Settings › Developer says).
  write_file: 'Write file',
  edit_file: 'Edit file',
  create_folder: 'Create folder',
  move: 'Move',
  delete: 'Delete',
  remember: 'Note for memory', // H7
};

/** LOCAL's defaults (settings.js), shown next to each setting with a reset. */
export const DEFAULT_MAX_LOOKUPS = 20;
export const MAX_FOLDERS = 20;
export const NAME_RE = /^[a-z0-9][a-z0-9-]{0,39}$/;
/** Windows' reserved device names, refused as skill and group names. */
export const DEVICE_NAME_RE = /^(con|prn|aux|nul|com[0-9]|lpt[0-9])$/;
export const MAX_SKILL_CHARS = 16000;
export const MAX_CORE_CHARS = 4000;

const fmt = (n) => (typeof n === 'number' && Number.isFinite(n) ? n.toLocaleString('en-GB') : '?');
/** A whole number for skill sizes ("12,400"; "?" when missing). Named apart from prefs.js formatInt,
 * which says "unknown", because the preview bundle keeps one shared name space. */
export const formatTokens = fmt;

/** The same cautious estimate as the core: 3.5 characters per token. */
export const estimateTokens = (text) => Math.ceil(String(text ?? '').length / 3.5);

/** The last part of a Windows or POSIX path. */
export const baseName = (p) => String(p ?? '').split(/[\\/]/).filter(Boolean).pop() || String(p ?? '');

/** A file size for the browse list ('' when unknown), through the app's one size formatter. */
export function sizeText(n) {
  return bytesText(n, '');
}

// ---- lookups --------------------------------------------------------------------------------

/** A tool's plain name. A plug-in's tool (D20) is named with its plug-in, from the record if there is one. */
export function toolName(tool, plugin = null) {
  if (isPluginTool(tool)) return pluginToolLabel(tool, plugin);
  return TOOL_LABEL[tool] || String(tool ?? 'Lookup');
}

/** A plug-in call's chip: "search (Offline library)", never the arguments. */
function pluginChipText(l) {
  const name = toolName(l.tool, l.plugin);
  if (l.status === 'running') return `${name}…`;
  if (l.ok) return name;
  if (!l.plugin?.outcome) return `Refused ${name}`;
  return `${name}: ${l.summary || 'failed'}`;
}

/** A lookup chip's text: "Read file: README.md…" while running, then the core's summary. */
export function lookupChipText(l) {
  if (isPluginTool(l?.tool)) return pluginChipText(l);
  if (l?.tool === 'remember') { // H7
    if (l.status === 'running') return 'Note for memory…';
    if (l.ok) return l.summary || 'Saved to memory';
    return /you chose Deny/i.test(l.summary ?? '') ? 'Note not saved (denied)' : 'Note not saved';
  }
  const label = TOOL_LABEL[l?.tool] || String(l?.tool ?? 'Lookup');
  if (l?.status === 'running') {
    const what = l.args?.path || l.args?.from || l.args?.query || l.args?.pattern || '';
    return `${label}${what ? `: ${baseName(what)}` : ''}…`;
  }
  if (l?.command && !lookupRefused(l)) {
    const { exitCode } = l.command;
    const result = Number.isInteger(exitCode) ? `exit ${exitCode}` : l.summary || l.command.status;
    return result ? `${commandLine(l.command)}: ${result}` : commandLine(l.command);
  }
  if (lookupRefused(l)) return refusedChipText(l);
  return l?.summary || label;
}

export function lookupRefused(l) {
  return l?.tool === 'run_command'
    ? l.status === 'refused' || l.command?.status === 'refused'
    : l?.ok === false;
}

// Short causes for a refused lookup's chip, matched against the core's full sentence (which
// stays in the chip's tooltip and its dialog). First match wins.
const REFUSED_CAUSES = [
  // H2: changes.
  [/you chose Deny|did not allow this change/i, 'denied'],
  [/old_text was not found/i, 'text not found'],
  [/old_text matches \d+ places/i, 'not unique'],
  [/changed (after|since|meanwhile)|changed by/i, 'file changed meanwhile'],
  [/change limit/i, 'limit'],
  [/already exists/i, 'already exists'],
  [/private file/i, 'private file'],
  [/outside the allowed folders/i, 'outside your folders'],
  [/hard link|is a link|junction/i, 'a link'],
  [/hidden/i, 'hidden'],
  [/too big/i, 'too big'],
  [/is a PDF/i, 'PDF'],
  [/is an image/i, 'image'],
  [/not a text file/i, 'not text'],
  [/is a folder/i, 'a folder'],
  [/is a file, not a folder/i, 'a file'],
  [/network paths/i, 'network path'],
  [/no folders are allowed/i, 'no folders'],
];

/**
 * A refused lookup's chip, short enough never to be cut: "Refused .env (private file)". The
 * whole reason is in `lookupChipDetail` (the tooltip) and the chip's dialog.
 */
export function refusedChipText(l) {
  const target = l?.args?.path || l?.args?.from || l?.args?.query || l?.args?.pattern || '';
  const name = target ? baseName(target) : (TOOL_LABEL[l?.tool] || 'lookup').toLowerCase();
  const short = name.length > 32 ? `${name.slice(0, 31)}…` : name;
  const cause = REFUSED_CAUSES.find(([re]) => re.test(l?.summary ?? ''))?.[1];
  return `Refused ${short}${cause ? ` (${cause})` : ''}`;
}

/** The chip's tooltip: the core's full summary for a refusal, otherwise what a click shows. */
export function lookupChipDetail(l) {
  if (l?.ok && isPluginTool(l.tool)) return 'See what was sent to the plug-in and what came back';
  if (l?.ok && l.tool === 'remember') return 'See the note that was saved';
  if (lookupRefused(l)) return `${l.command?.error || l.summary || 'Refused'} Click for details.`;
  if (l?.command) return 'See command details and output';
  return 'See exactly what the model read';
}

export function lookupTitle(l) {
  if (l?.command) return `${commandLine(l.command)}${lookupRefused(l) ? ' (refused)' : ''}`;
  if (isPluginTool(l?.tool)) return `${toolName(l.tool, l.plugin)}${l.ok ? '' : l.plugin?.outcome ? ' (failed)' : ' (refused)'}`;
  if (l?.tool === 'remember') return `Note for memory${l.ok ? '' : ' (not saved)'}`;
  return `${TOOL_LABEL[l?.tool] || l?.tool || 'Lookup'}${l?.ok ? '' : ' (refused)'}`;
}

/** A lookup's arguments as a readable line. */
export function argsText(args) {
  if (!args || typeof args !== 'object') return '';
  try {
    return JSON.stringify(args);
  } catch {
    return '';
  }
}

// ---- skills ---------------------------------------------------------------------------------

export function skillChipText(s) {
  return s?.status === 'loaded' ? `Skill: ${s.name}` : `Skill: ${s?.name ?? '?'} (not loaded)`;
}

export function skillChipTitle(s) {
  return s?.status === 'loaded' ? 'See the skill text the model got' : `Not loaded: ${s?.reason || 'refused'}`;
}

/** How a skill was loaded, and its size. */
export function skillHow(s) {
  const how = s?.via === 'slash' ? `You typed /${s.name}.` : 'The model asked for it (load_skill).';
  return s?.status === 'loaded' ? `${how} About ${fmt(s.tokens)} tokens.` : how;
}

/** LOCAL's costText: what skills cost in one reply. */
export function costText(cost) {
  if (!cost) return '';
  const parts = [`CORE.md about ${fmt(cost.core)}`, `skill list about ${fmt(cost.index)}`, `loaded skills about ${fmt(cost.loaded)}`];
  let text = `${parts.join(' · ')} tokens. Skills budget: ${fmt(cost.budget)} of the model's ${fmt(cost.contextLimit)}-token memory.`;
  if (cost.note) text += ` ${cost.note}`;
  return text;
}

/** One line of the recent-activity list (LOCAL's auditLine). */
export function auditLine(e, locale = 'en-GB') {
  let when = '';
  const d = new Date(e?.at);
  if (!Number.isNaN(d.getTime())) {
    when = d.toLocaleString(locale, { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
  }
  if (e?.kind === 'change') return `${when} · ${e.action}${e.skill ? `: ${e.skill}` : e.group ? `: ${e.group}` : ''}`;
  const how = e?.via === 'slash' ? `/${e.skill}` : 'model asked';
  const where = e?.where === 'side' ? 'side chat' : e?.mode === 'developer' ? 'Developer mode' : 'chat';
  const what = e?.status === 'loaded' ? `loaded ${e.skill}` : `refused ${e?.skill} (${e?.reason})`;
  return `${when} · ${what} · ${how} · ${where}`;
}

/** Skills by group, groups sorted: [{ group, skills, tokens, on }]. */
export function groupSkills(skills, prefs) {
  const groups = new Map();
  for (const s of skills ?? []) {
    if (!groups.has(s.group)) groups.set(s.group, []);
    groups.get(s.group).push(s);
  }
  return [...groups.keys()].sort((a, b) => a.localeCompare(b)).map((group) => ({
    group,
    skills: groups.get(group),
    tokens: groups.get(group).reduce((n, s) => n + (s.tokens || 0), 0),
    on: !(prefs?.offGroups ?? []).includes(group),
  }));
}

/** The skills page's two notes: what every message carries, and how skills are loaded. */
export function skillsNotes(data, model) {
  const lim = data?.limits ?? {};
  const pm = data?.perMessage ?? {};
  const who = model || 'Your model';
  const cost = data?.enabled
    ? `Sent with every message: CORE.md about ${fmt(pm.core)} + skill list about ${fmt(pm.index)} = about ${fmt(pm.total)} tokens. Skills may use up to ${fmt(lim.budget)} of the model's ${fmt(lim.contextLimit)}-token memory; a skill that doesn't fit isn't loaded. Up to ${lim.maxLoadsPerReply ?? 3} skills per reply.`
    : 'Skills are off. Nothing about skills is sent with your messages.';
  const how = lim.loadSkillTool
    ? `${who} can use tools, so it can load a skill itself when one fits. You can also start a message with /name, like /debugging.`
    : `${who} can't use tools, so it can't load skills itself. Start a message with /name, like /debugging, to use one.`;
  return { cost, how };
}

/** Whether the switches differ from the defaults (everything on). */
export function switchesChanged(prefs) {
  return Boolean(prefs) && (prefs.enabled === false || (prefs.off ?? []).length > 0 || (prefs.offGroups ?? []).length > 0);
}

/** Checks the skill editor before saving (the core checks again). Returns an error or null. */
export function checkSkillForm({ name, group, description, body }) {
  if (!NAME_RE.test(name)) return { field: 'name', message: 'Name: use 1 to 40 lowercase letters, numbers or dashes (no spaces, dots or slashes).' };
  if (!NAME_RE.test(group)) return { field: 'group', message: 'Group: use 1 to 40 lowercase letters, numbers or dashes.' };
  // Windows reserves these names (security review 2026-12-09); the core refuses them too.
  if (DEVICE_NAME_RE.test(name)) return { field: 'name', message: `Name: “${name}” is a name Windows reserves. Choose another.` };
  if (DEVICE_NAME_RE.test(group)) return { field: 'group', message: `Group: “${group}” is a name Windows reserves. Choose another.` };
  if (!/^use when\b/i.test(description) || description.length < 10) return { field: 'description', message: '"When to use it" must start with "Use when" and say when.' };
  if (!String(body ?? '').trim()) return { field: 'body', message: 'The skill text is empty.' };
  if (body.length > MAX_SKILL_CHARS) return { field: 'body', message: `The skill text is too long (max ${fmt(MAX_SKILL_CHARS)} characters).` };
  return null;
}

/** The editor's size line. `warn` past about 1,500 tokens or the limit. */
export function skillCountText(text) {
  const n = estimateTokens(text);
  return {
    text: `About ${fmt(n)} tokens (${fmt(text.length)} of ${fmt(MAX_SKILL_CHARS)} characters). Keep it under about 1,500 tokens. Never tell the model to run commands, go online or ignore your settings.`,
    warn: n > 1500 || text.length > MAX_SKILL_CHARS,
  };
}

export function coreCountText(text) {
  const words = String(text ?? '').split(/\s+/).filter(Boolean).length;
  return {
    text: `${fmt(words)} words, about ${fmt(estimateTokens(text))} tokens (${fmt(text.length)} of ${fmt(MAX_CORE_CHARS)} characters).`,
    warn: words >= 300 || text.length > MAX_CORE_CHARS,
  };
}

// ---- Developer mode -------------------------------------------------------------------------

/**
 * What Developer mode can do right now: the one place the page decides it (review 03 F7/R9,
 * 07 G10), used by the bar above the message box, its folder chips, the empty chat screen and
 * Settings › Developer. It renders only the core's answer, `settings.developer`
 * (`developer_state` in dev/policy.rs, the rule each turn uses); the stored `allowedFolders`
 * list is never read here, so a folder the rules refuse is never shown as usable.
 * `details`: the picked model's details from the core (null while unknown).
 *
 * Returns { developer: the switch is on Developer, active: a reply would look things up,
 * folders: the usable folders, refused: how many stored folders are refused, noTools, note,
 * kind }.
 */
export function devState(settings, details) {
  const core = settings?.developer;
  const developer = core?.requested === true;
  const folders = developer && Array.isArray(core.usableFolders)
    ? core.usableFolders.filter((f) => typeof f === 'string')
    : [];
  const refused = developer && Number.isInteger(core.refusedCount) ? core.refusedCount : 0;
  const noTools = Boolean(details) && !details.tools;
  const active = developer && core.active === true && folders.length > 0 && !noTools;
  let note = null;
  let kind = 'info';
  if (developer && !folders.length && refused) {
    note = `Developer mode is off: no usable folders (${refused} refused). Settings › Developer says why; add another folder.`;
    kind = 'warn';
  } else if (developer && !folders.length) note = 'Until you add a folder, Developer mode answers like a normal chat.';
  else if (developer && noTools) {
    note = `${details.name || settings?.model || 'This model'} can’t use tools, so it can’t look things up itself. Use Attach from folders to attach files from your folders.`;
    kind = 'warn';
  }
  return { developer, active, folders, refused, noTools, note, kind };
}

/**
 * Settings › Developer's note for stored folders the rules refuse (`settings.refusedFolders`,
 * `[{path, reason}]`): they are ignored. Null when there are none. Security review 2026-12-09.
 */
/** Without trailing full stops (`.` or `。`); by hand, as `/[.。]+$/` is quadratic. */
function trimFullStops(s) {
  let e = s.length;
  while (e > 0 && (s[e - 1] === '.' || s[e - 1] === '。')) e--;
  return s.slice(0, e);
}

export function refusedFoldersText(refused) {
  const list = Array.isArray(refused) ? refused.filter((r) => r && typeof r.path === 'string') : [];
  if (!list.length) return null;
  const one = list.length === 1;
  const items = list.map((r) => `${r.path} (${trimFullStops(String(r.reason ?? 'refused'))})`);
  return `${one ? 'This folder is' : 'These folders are'} ignored, so the model never reads ${one ? 'it' : 'them'}: ${items.join('; ')}. Remove ${one ? 'it' : 'them'} from the list.`;
}

/**
 * Starter questions for an empty chat in Developer mode, named after the allowed folders
 * ("Summarise the README in recipes"). None until a folder is allowed.
 */
export function devSuggestions(folders) {
  const names = (Array.isArray(folders) ? folders : []).map(baseName).filter(Boolean);
  if (!names.length) return [];
  const [first, second] = names;
  return [
    `Summarise the README in ${first}`,
    `Where is the main entry point in ${first}?`,
    second ? `What is in ${second}?` : `Find the TODO comments in ${first}`,
  ];
}

export function folderChipsTitle(settings) {
  const { folders } = devState(settings, null);
  return folders.length
    ? `The model can list, read, search and find in these folders (up to ${settings.maxLookups ?? DEFAULT_MAX_LOOKUPS} lookups per reply). Changing files and running commands follow the chat’s permission mode.`
    : 'Until you add a folder, Developer mode answers like a normal chat.';
}

/** The browse dialog's line under its title. */
export function browseWhere(data) {
  return data?.path || 'Your allowed folders. Private files (keys, .env, passwords), hidden files and links are never shown.';
}

/** Checks a typed "lookups per reply" value: a whole number from 1 to 50, or null. */
export function lookupsValue(text) {
  const n = Number(String(text ?? '').trim());
  return Number.isInteger(n) && n >= 1 && n <= 50 ? n : null;
}
