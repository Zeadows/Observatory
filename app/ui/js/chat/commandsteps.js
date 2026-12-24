import { el } from '../dom.js';
import { sandboxFacts, sandboxLine } from './sandboxfmt.js';

export const COMMAND_ACCESS = 'Observatory checks the starting folder. Programs can read any file your account can. On Windows they can also change other files and use the network. On Linux the system keeps their changes inside your workspace folders and blocks the network where it can, but on most systems they can still ask a program that is already running to do something for them. Each command’s details say what was limited.';

/**
 * Review step 4: the ask for a trusted project that a model on another computer changed
 * since. Shown with COMMAND_ACCESS (what a run can reach on this PC).
 */
export const CHANGED_TRUST_TITLE = 'Trust this project again?';
export const CHANGED_TRUST_NOTE = 'A model on another computer may have changed files in this project since you trusted it. Its tests, builds and code checks run on this PC with your account’s access, so they would run any changed code. Undo can put back recorded file edits, but it cannot reverse what a program does.';
/** The same ask for a project that only had a saved command approval (never trusted). */
export const CHANGED_APPROVAL_TITLE = 'Allow this command again?';
export const CHANGED_APPROVAL_NOTE = 'A model on another computer may have changed files in this project since you allowed this command, so its saved approval was removed. The command runs on this PC with your account’s access and could run any changed code. Undo can put back recorded file edits, but it cannot reverse what a program does.';
/** H9: a project with neither trust nor a saved approval, in a folder another computer may have changed. */
export const CHANGED_FOLDER_NOTE = 'A model on another computer may have changed files in your workspace since you last approved this project. The command runs on this PC with your account’s access and could run any changed code. Undo can put back recorded file edits, but it cannot reverse what a program does.';

/** The same warnings in a few words, for the approval bar above the message box. */
export const CHANGED_SHORT = {
  trusted: 'Another computer may have changed this project since you trusted it.',
  allowed: 'Another computer may have changed this project since you allowed this command.',
  changed: 'Another computer may have changed files in your workspace.',
};

/**
 * The title and note for a command ask, from its scope: `changedSince` is 'trusted', 'allowed',
 * 'changed' or null. `{ title, note }`; `note` is null when nothing may have changed since.
 */
export function commandAskText(scope) {
  const since = scope?.changedSince;
  const note = { trusted: CHANGED_TRUST_NOTE, allowed: CHANGED_APPROVAL_NOTE, changed: CHANGED_FOLDER_NOTE }[since] ?? null;
  if (scope?.canTrustProject) {
    return since === 'trusted'
      ? { title: CHANGED_TRUST_TITLE, note }
      : { title: 'Trust this project to run its tests, builds and code checks?', note };
  }
  if (since === 'allowed') return { title: CHANGED_APPROVAL_TITLE, note };
  return { title: 'Allow this command?', note };
}

export function commandLine(command) {
  const program = typeof command?.program === 'string' ? command.program : 'Command';
  const args = Array.isArray(command?.args) ? command.args.map((arg) => /^[a-z0-9_./:-]+$/i.test(arg) ? arg : JSON.stringify(arg)) : [];
  return [program, ...args].join(' ');
}

export function commandPath(path) {
  if (typeof path !== 'string') return '';
  if (path.startsWith('\\\\?\\UNC\\')) return '\\\\' + path.slice(8);
  if (/^\\\\\?\\[a-z]:\\/i.test(path)) return path.slice(4);
  return path;
}

export function commandFacts(command) {
  const executable = commandPath(command?.executable);
  const target = commandPath(command?.target);
  const rows = [
    ['Program', command?.program || '—'],
    ['Executable', executable || '—'],
    ['Arguments', JSON.stringify(command?.args ?? [])],
    ['Working folder', commandPath(command?.cwd) || '—'],
    ['Project', commandPath(command?.project) || '—'],
    ['Environment names', (Array.isArray(command?.environment) ? command.environment.join(', ') : '') || '—'],
  ];
  if (target && target !== executable) {
    rows.splice(2, 0, ['Executable target', target]);
  }
  if (command?.original) {
    const withFolder = (call) => `${commandLine(call)} (cwd ${commandPath(call.cwd)})`;
    rows.unshift(['Original', withFolder(command.original)], ['Corrected', withFolder(command)]);
  }
  if (command?.status) rows.push(['Status', command.status]);
  if (command?.durationMs != null) {
    rows.push(['Exit code', command.exitCode == null ? '—' : String(command.exitCode)]);
    rows.push(['Duration', command.durationMs < 1000 ? `${command.durationMs} ms` : `${(command.durationMs / 1000).toFixed(1)} s`]);
  }
  return rows;
}

/** What the system limited: one plain line, with the rest behind it. Null for older records. */
function sandboxNote(sandbox) {
  const line = sandboxLine(sandbox);
  if (!line) return null;
  const note = el('details', 'command-limits');
  note.append(el('summary', null, line));
  const facts = el('dl', 'ask-args');
  for (const [label, lines, path] of sandboxFacts(sandbox)) {
    facts.append(el('dt', null, label));
    for (const text of lines) facts.append(el('dd', path ? 'mono' : null, text));
  }
  note.append(facts);
  return note;
}

export function commandStep(command, summary, stepRecord = {}) {
  const step = el('details', 'command-step');
  step.append(el('summary', null, `${commandLine(command)} · ${summary || command?.status || 'Command'}`));
  const facts = el('dl', 'ask-args');
  for (const [label, value] of commandFacts(command)) {
    facts.append(el('dt', null, label), el('dd', 'mono', value));
  }
  if (stepRecord.permission?.reason) facts.append(el('dt', null, 'Permission'), el('dd', null, stepRecord.permission.reason));
  if (stepRecord.suggestedBy) facts.append(el('dt', null, 'Suggested by text in'), el('dd', null, stepRecord.suggestedBy));
  step.append(facts);
  const limits = sandboxNote(command?.sandbox);
  if (limits) step.append(limits);
  if (command?.error) step.append(el('p', 'set-help', command.error));
  if (command?.truncated) step.append(el('p', 'set-help', 'Output reached the capture limit. The end is shown.'));
  if (command?.stdout || command?.stderr) {
    const output = el('div', 'command-output');
    output.tabIndex = 0;
    output.setAttribute('role', 'region');
    output.setAttribute('aria-label', 'Command output');
    for (const [label, text] of [['Standard error', command.stderr], ['Standard output', command.stdout]]) {
      if (text) output.append(el('div', 'set-help', label), el('pre', null, text));
    }
    step.append(output);
  } else if (command?.launched) {
    step.append(el('p', 'set-help', 'No output.'));
  }
  return step;
}

export function commandSteps(lookups) {
  const steps = (lookups ?? []).filter((step) => step?.command);
  if (!steps.length) return null;
  const ran = steps.filter((step) => step.command.launched).length;
  const rest = steps.length - ran;
  const count = (n) => `${n} command${n === 1 ? '' : 's'}`;
  const label = ran ? `Ran ${count(ran)}${rest ? ` · ${rest} not started` : ''}` : `${count(rest)} not started`;
  const group = el('details', 'command-steps changes');
  group.append(el('summary', null, label), ...steps.map((step) => commandStep(step.command, step.summary, step)));
  return group;
}
