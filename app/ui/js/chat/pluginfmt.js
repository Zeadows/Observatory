// Words for plug-ins (D20): the setup page in Library, the message box's Plug-ins menu, the ask
// card, the chips on a reply and "What was sent". Pure: runs under `node --test`.
//
// A plug-in is an ordinary program that runs as you. Nothing here may call it limited or safe.

import { bytesText } from '../format.js';

export const KIND_LABEL = {
  read: 'Reads',
  write: 'Changes files or data',
  execute: 'Runs programs',
  network: 'Uses the network',
  notSure: 'Not sure',
};

export const SETTING_LABEL = { off: 'Off', ask: 'Ask every time', allow: 'Run without asking' };

export const UNVERIFIED = 'Unverified';

const list = (v) => (Array.isArray(v) ? v : []);
const plural = (n, one, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;
const fileName = (path) => String(path ?? '').split(/[\\/]/).filter(Boolean).pop() ?? '';
const oneLine = (text) => String(text ?? '').replace(/\s+/g, ' ').trim();

/** Whether a tool name is a plug-in's ("mcp__library__search"). */
export const isPluginTool = (name) => typeof name === 'string' && name.startsWith('mcp__');

/** A tool's name for people: "search (Offline library)" when the record says where it is from. */
export function pluginToolLabel(tool, plugin = null) {
  if (plugin?.tool) return visible(plugin.server ? `${plugin.tool} (${plugin.server})` : plugin.tool);
  const parts = String(tool ?? '').split('__');
  return parts.length >= 3 ? `${parts.slice(2).join('__')} (${parts[1]})` : String(tool ?? '');
}

// Characters a reader can't see, or can't tell from an ordinary space: control and direction
// characters, zero-width ones, blank letters, odd spaces, unassigned and private ones.
const UNSEEN = '[\\p{C}\\p{Zl}\\p{Zp}\\p{Default_Ignorable_Code_Point}\\u2800]|(?! )\\p{Zs}';
const UNSEEN_AT = new RegExp(UNSEEN, 'uy');
const TOKENS = new RegExp(`\\\\+|${UNSEEN}`, 'gu');

/**
 * Text from a model or a plug-in with nothing hidden: an unseen character is written as
 * `\u{202e}`. Backslashes right before one, or before a `u{` that was there already, are
 * doubled, so what is shown always stands for one text. `lines`: a line break stays one.
 */
export function visible(text, { lines = false } = {}) {
  const all = String(text ?? '');
  const escaped = (at) => {
    UNSEEN_AT.lastIndex = at;
    return UNSEEN_AT.test(all) && !(lines && all[at] === '\n');
  };
  return all.replace(TOKENS, (found, at) => {
    if (found[0] === '\\') {
      const next = at + found.length;
      return all.startsWith('u{', next) || escaped(next) ? found + found : found;
    }
    return escaped(at) ? `\\u{${found.codePointAt(0).toString(16)}}` : found;
  });
}

/** The arguments of a waiting call as [name, exact JSON text]: Rust's own text when the ask
 * carries it, because the page would round a very large number. */
function argPairs(args, sent) {
  if (Array.isArray(sent)) return sent.map(([k, v]) => [String(k), String(v)]);
  return Object.entries(args && typeof args === 'object' ? args : {}).map(([k, v]) => [k, JSON.stringify(v)]);
}

const isJson = (text) => { try { JSON.parse(text); return true; } catch { return false; } };

/** The rows under "Arguments sent": [name, value]. A text is shown as itself with its line
 * breaks, and in quotes when it could be taken for something else (5, true, nothing). */
export function pluginArgRows(args, sent) {
  return argPairs(args, sent).map(([name, json]) => {
    const value = json.startsWith('"') ? JSON.parse(json) : null;
    const plain = value !== null && value !== '' && value.trim() === value && !isJson(value);
    return [visible(name), plain ? visible(value, { lines: true }) : visible(json)];
  });
}

/** All arguments on one line, for the bar. */
export function pluginArgsLine(args, sent) {
  const pairs = argPairs(args, sent);
  return pairs.length ? visible(`{${pairs.map(([k, v]) => `${JSON.stringify(k)}:${v}`).join(',')}}`) : 'no arguments';
}

export const kindText = (kind) => KIND_LABEL[kind] ?? KIND_LABEL.notSure;

/** How many tools are on, how many run without asking and what the ones that are on cost. */
export function toolCounts(server) {
  const tools = list(server?.tools);
  const on = tools.filter((t) => t.setting !== 'off' && !t.tooBig);
  return {
    total: tools.length,
    on: on.length,
    allowed: on.filter((t) => t.setting === 'allow' && t.kind !== 'notSure').length,
    changed: tools.filter((t) => t.changed).length,
    tokens: on.reduce((n, t) => n + (t.tokens || 0), 0),
  };
}

/** "3 of 12 tools on, 1 without asking, about 420 tokens in each request". */
export function toolsLine(server) {
  const c = toolCounts(server);
  if (!c.total) return 'No tools known yet. They are listed when the plug-in has started once.';
  if (!c.on) return `${plural(c.total, 'tool')}, all off. Switch on only the ones you need.`;
  const parts = [`${c.on} of ${plural(c.total, 'tool')} on`];
  if (c.allowed) parts.push(`${c.allowed} without asking`);
  parts.push(`about ${c.tokens.toLocaleString('en-GB')} tokens in each request of a chat that uses it`);
  return parts.join(', ');
}

/** The plug-in's state: { text, tone: 'ok' | 'warn' | 'bad' | 'muted' }. */
export function statusView(server) {
  const s = server?.status ?? {};
  if (server?.changedFile) return { text: 'Switched off: a file changed', tone: 'warn' };
  if (server?.unsealed) return { text: 'Switched off: confirm it again', tone: 'warn' };
  if (!server?.enabled) return { text: 'Not enabled', tone: 'muted' };
  if (s.state === 'running') {
    const memory = bytesText(s.memoryBytes, '');
    const more = s.processes > 1 ? plural(s.processes, 'process', 'processes') : '';
    return { text: ['Running', memory, more].filter(Boolean).join(' · '), tone: 'ok' };
  }
  if (s.state === 'starting') return { text: 'Starting…', tone: 'muted' };
  if (s.state === 'failed') return { text: 'Did not start or stopped with an error', tone: 'bad' };
  return { text: 'Enabled. It starts when a chat needs it.', tone: 'muted' };
}

/** The whole command a plug-in runs, for reading: a part with a space is in quotes. */
export function commandText(server) {
  const quote = (s) => (s.includes('"') ? JSON.stringify(s) : /\s/.test(s) || s === '' ? `"${s}"` : s);
  return [server?.path, server?.script?.path, ...list(server?.args)]
    .filter((s) => typeof s === 'string').map(quote).join(' ');
}

/** What a changed file's note says. */
export function changedFileText(changed) {
  if (!changed) return null;
  return `${fileName(changed.path)} is not the file you confirmed, so this plug-in was switched off. `
    + 'That is normal after an update. If you didn’t update it, don’t enable it. '
    + `Confirmed: ${changed.was || 'unknown'}. Now: ${changed.now || 'unknown'}.`;
}

/** What the note says when the stored entry was not confirmed on this PC. */
export function unsealedText(server) {
  if (!server?.unsealed) return null;
  return 'Its settings were copied here, restored or changed outside Observatory, so your confirmation doesn’t count for them. '
    + 'It was switched off, and tools that ran without asking ask again. Check the command above, then enable it to confirm it again.';
}

// ---- the setup form ---------------------------------------------------------------------------

/** Lines of text to arguments: one per line, blank lines left out, nothing split or unquoted. */
export function argsFromText(text) {
  return String(text ?? '').split(/\r?\n/).filter((line) => line.trim() !== '');
}

/** "NAME=value" lines to an object, or { error }. */
export function envFromText(text) {
  const env = {};
  for (const line of String(text ?? '').split(/\r?\n/)) {
    if (!line.trim()) continue;
    const at = line.indexOf('=');
    const name = at > 0 ? line.slice(0, at).trim() : '';
    if (!name) return { error: `Write each environment entry as NAME=value. This one isn’t: ${oneLine(line).slice(0, 60)}` };
    if (Object.hasOwn(env, name)) return { error: `${name} is listed twice.` };
    env[name] = line.slice(at + 1);
  }
  return { env };
}

export const envToText = (env) => Object.entries(env ?? {}).map(([k, v]) => `${k}=${v}`).join('\n');

/** What the page checks before asking Rust: { field, message } or null. Rust checks it all. */
export function checkPluginForm({ name, path, timeoutSecs }, timeout = {}) {
  if (!String(name ?? '').trim()) return { field: 'name', message: 'Give the plug-in a name.' };
  if (!path) return { field: 'path', message: 'Choose the program first.' };
  const min = timeout.min ?? 5;
  const max = timeout.max ?? 120;
  if (!Number.isInteger(timeoutSecs) || timeoutSecs < min || timeoutSecs > max) {
    return { field: 'timeoutSecs', message: `The time limit is a whole number of seconds from ${min} to ${max}.` };
  }
  return null;
}

// ---- the message box's menu ---------------------------------------------------------------------

/** The chip: { shown, text, title, on }. Hidden until a plug-in is set up; it counts only what a
 * reply would really use (none in Chat Only, none for a model on another computer). */
export function pluginChipView(state, remote = false) {
  const servers = list(state?.servers);
  if (servers.length && (remote || state?.chat?.coding === false)) {
    return { shown: true, on: 0, text: 'Plug-ins', title: menuNote(state, remote) };
  }
  const on = servers.filter((s) => s.onHere && s.enabled);
  const text = on.length ? `Plug-ins: ${on.length}` : 'Plug-ins';
  const names = on.map((s) => s.name).join(', ');
  return {
    shown: servers.length > 0,
    on: on.length,
    text,
    title: on.length
      ? `Plug-ins on in this chat: ${names}. Click to change.`
      : 'No plug-in is on in this chat, so nothing about them is sent. Click to switch one on.',
  };
}

/** The note at the top of the menu: why nothing would be used here, or what switching on means. */
export function menuNote(state, remote) {
  if (remote) return 'The picked model is on another computer. Plug-ins are never offered to it, because their results would leave this PC.';
  if (state?.chat?.coding === false) return 'This chat is Chat Only, so the model gets no plug-ins. Give it Coding permissions to use one.';
  const plan = state?.chat?.plan ? ' In Plan mode only tools marked as reading or using the network are offered.' : '';
  const bypass = state?.chat?.bypass ? ' Bypass asks before every command and change while one is on.' : '';
  return `For this chat, until Observatory closes. A plug-in’s tools are sent with every request while it is on.${plan}${bypass}`;
}

/** One plug-in's line in the menu, and why it can't be switched on (null when it can). */
export function menuOption(server) {
  const c = toolCounts(server);
  const blocked = server.changedFile ? 'A file changed. Look at it in Library › Plug-ins.'
    : server.unsealed ? 'Confirm it again in Library › Plug-ins.'
    : !server.enabled ? 'Not enabled. Enable it in Library › Plug-ins.'
      : c.total && !c.on ? 'All its tools are off. Switch some on in Library › Plug-ins.' : null;
  const facts = [
    blocked ?? toolsLine(server),
    server.unverified ? UNVERIFIED : null,
    server.status?.state === 'failed' ? 'It failed last time' : null,
  ];
  return { sub: facts.filter(Boolean).map((f) => f.replace(/\.$/, '')).join(' · '), blocked: server.onHere ? null : blocked };
}

// ---- asks, chips and "What was sent" ------------------------------------------------------------

/** The rows of a plug-in call's ask card above its arguments. */
export function pluginAskRows(plugin) {
  const rows = [['Plug-in', plugin?.unverified ? `${plugin.server} (${UNVERIFIED.toLowerCase()})` : String(plugin?.server ?? '')]];
  rows.push(['Tool', visible(plugin?.tool)]);
  rows.push(['What it does', kindText(plugin?.kind)]);
  if (plugin?.program) rows.push(['Program', plugin.program]);
  return rows;
}

export const PLUGIN_ACCESS = 'The plug-in is a program that runs as you: it can do anything you can do on this PC. Observatory can’t check or undo what it does.';

/** Why a step asks after a plug-in's result, or null. */
export function outsideText(scope) {
  if (scope?.rule !== 'afterPlugin') return null;
  const name = scope.outside || 'a plug-in';
  if (scope.outsideHow === 'offered') {
    return `${name} is on in this reply, and its own descriptions of its tools are sent to the model. They come from outside Observatory and could try to steer it, so Bypass asks before every command and change while a plug-in is on.`;
  }
  const how = scope.outsideHow === 'plan' ? 'The plan you approved was written after reading' : 'This reply has read';
  return `${how} a result from ${name}. That text comes from outside Observatory and could try to steer the model, so every command and change after it asks, in every mode.`;
}

/** The same in a few words, for the bar above the message box. */
export function outsideShort(scope) {
  if (scope?.rule !== 'afterPlugin') return null;
  if (scope.outsideHow === 'offered') return `Asks because ${scope.outside || 'a plug-in'} is on in this chat`;
  return `Asks because ${scope.outsideHow === 'plan' ? 'the approved plan followed' : 'this reply read'} a result from ${scope.outside || 'a plug-in'}`;
}

const OUTCOME = {
  ok: 'answered',
  error: 'answered with an error',
  timeout: 'no answer in time',
  cancelled: 'stopped',
  killed: 'did not stop when asked, so the plug-in was ended',
  failed: 'could not run it',
};

/** "Offline library › search: answered in 320 ms, 4.1 KB". */
export function pluginResultText(plugin) {
  const where = `${plugin?.server ?? 'Plug-in'} › ${plugin?.tool ?? '?'}`;
  if (!plugin?.outcome) return `${where}: not run`;
  const facts = [OUTCOME[plugin.outcome] ?? plugin.outcome];
  if (Number.isFinite(plugin.durationMs)) facts[0] += ` in ${plugin.durationMs.toLocaleString('en-GB')} ms`;
  if (Number.isFinite(plugin.bytes) && plugin.bytes > 0) facts.push(bytesText(plugin.bytes, ''));
  return `${where}: ${facts.join(', ')}`;
}
