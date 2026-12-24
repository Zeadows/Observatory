// Words for a step that waits for approval: the card in the reply, the bar above the message box
// and the status line. Pure: runs under `node --test`.

import { toolName, baseName } from './toolfmt.js';
import { kindText, outsideShort, pluginArgsLine } from './pluginfmt.js';
import { changeCountsText } from './difffmt.js';
import { proposalView } from './memoryfmt.js';
import { commandLine, commandPath, CHANGED_SHORT } from './commandsteps.js';

const ARG_LABEL = { path: 'Path', query: 'Text to find', pattern: 'File name pattern', max_results: 'At most' };

/** The tool's plain name ("Read file"). */
export function askToolLabel(tool, plugin = null) {
  return toolName(tool, plugin);
}

/** What is waiting: 'change' (a file or folder), 'command', 'plugin' (D20), 'memory' (H7) or 'lookup'. */
export function askKind(lookup) {
  if (lookup?.change || lookup?.scope?.kind === 'change') return 'change';
  if (lookup?.scope?.kind === 'command' || lookup?.tool === 'run_command') return 'command';
  if (lookup?.scope?.kind === 'plugin') return 'plugin';
  if (lookup?.scope?.kind === 'memory') return 'memory';
  return 'lookup';
}

const CHANGE_VERB = {
  create: 'Create', modify: 'Edit', overwrite: 'Replace', mkdir: 'Create folder',
  delete: 'Delete', rmdir: 'Delete folder', move: 'Move',
};

/** The waiting step in a few words: "Edit Cargo.toml (+4 −1)", "Run cargo check". */
export function askTitle(lookup) {
  const kind = askKind(lookup);
  if (kind === 'command') return `Run ${commandLine(lookup.args)}`;
  if (kind === 'change') {
    const change = lookup.change ?? {};
    const verb = CHANGE_VERB[change.overwrite ? 'overwrite' : change.kind] ?? askToolLabel(lookup.tool);
    const name = baseName(change.path ?? lookup.args?.path ?? lookup.args?.from ?? '');
    const counts = changeCountsText(change);
    return [verb, name, counts ? `(${counts})` : ''].filter(Boolean).join(' ');
  }
  if (kind === 'plugin') return `Use ${askToolLabel(lookup.tool, lookup.scope.plugin)}`;
  if (kind === 'memory') return `Remember “${proposalView(lookup.scope.memory).title}”`;
  const what = lookup?.args?.path ?? lookup?.args?.query ?? lookup?.args?.pattern ?? '';
  return [askToolLabel(lookup?.tool), String(what)].filter(Boolean).join(' ');
}

/**
 * Where a waiting step lands, in full: the bar shows it under the title so a single click
 * never approves something the title doesn't name (a move's destination, the folder, the
 * folder a command starts in). Lookups show their full title instead, so this is '' for them.
 */
export function askWhere(lookup) {
  const kind = askKind(lookup);
  if (kind === 'command') {
    const cwd = commandPath(lookup.args?.cwd);
    return cwd ? `In ${cwd}` : '';
  }
  // Everything a plug-in would be sent, so one click never hides it.
  if (kind === 'plugin') return `${kindText(lookup.scope.plugin?.kind)} · ${pluginArgsLine(lookup.args, lookup.scope.plugin?.args)}`;
  // H7: the whole note, so one click never saves text that was not shown.
  if (kind === 'memory') return proposalView(lookup.scope.memory).body;
  if (kind !== 'change') return '';
  const change = lookup.change ?? {};
  const from = String(change.path ?? lookup.args?.path ?? lookup.args?.from ?? '');
  const to = change.to ?? lookup.args?.to;
  return to ? `${from} → ${to}` : from;
}

/**
 * What else the full card says that matters before one click: who gets the result (a model on
 * another computer) and whether that computer may have changed the project since you approved
 * it. Lines for the bar, in order; [] when neither applies.
 */
export function askNotes(lookup) {
  const notes = [];
  const origin = lookup?.scope?.remoteOrigin;
  if (typeof origin === 'string' && origin) notes.push(`Recipient: ${origin}`);
  const since = CHANGED_SHORT[lookup?.scope?.changedSince];
  if (since) notes.push(since);
  const outside = outsideShort(lookup?.scope); // D20
  if (outside) notes.push(outside);
  if (askKind(lookup) === 'memory') { // H7
    const view = proposalView(lookup.scope.memory);
    notes.push(`${view.size}.`, ...view.notes.map((n) => n.text));
  }
  return notes;
}

/** The reply's status line while it waits. */
export function pausedText(lookup) {
  const kind = askKind(lookup);
  if (kind === 'command') return 'Paused for command approval';
  if (kind === 'plugin') return 'Paused: allow or deny the plug-in call below';
  if (kind === 'memory') return 'Paused: save or deny the note below';
  return `Paused: allow or deny the ${kind} below`;
}

/** The arguments as [label, value] rows, in the order the model sent them. */
export function askArgRows(args) {
  if (!args || typeof args !== 'object' || Array.isArray(args)) return [];
  return Object.entries(args).map(([k, v]) => [
    ARG_LABEL[k] || k,
    typeof v === 'string' ? v : JSON.stringify(v),
  ]);
}

/** Seconds left before no answer counts as Deny (never below 0). */
export function secondsLeft(askedAt, timeoutSecs, now = Date.now()) {
  const at = new Date(askedAt ?? '').getTime();
  const total = Number.isFinite(timeoutSecs) && timeoutSecs > 0 ? timeoutSecs : 300;
  if (!Number.isFinite(at)) return total;
  return Math.max(0, Math.round(total - (now - at) / 1000));
}

/** "Counts as Deny in 4:05". */
export function countdownText(secs) {
  if (secs <= 0) return 'Counting as Deny now…';
  const m = Math.floor(secs / 60);
  const s = String(secs % 60).padStart(2, '0');
  return `No answer counts as Deny in ${m}:${s}`;
}
