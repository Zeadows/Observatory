// Show the host's verdict for new replies and infer check state for older replies.
// Pure: runs under `node --test`.

import { commandLine } from './commandsteps.js';

const NAMED = 2; // checks named in one line before "and N more"

function words(command) {
  const program = String(command?.program ?? '').split(/[\\/]/).pop().toLowerCase().replace(/\.(exe|cmd|bat)$/, '');
  const args = Array.isArray(command?.args) ? command.args.map(String) : [];
  return { program, args: args.filter((a) => !a.startsWith('+')) };
}

/** True for a command that checks code: a test, build, lint or syntax check. */
export function isCheckCommand(command) {
  const { program, args } = words(command);
  const [first, second] = args;
  if (program === 'cargo') return ['check', 'test', 'build', 'clippy', 'nextest'].includes(first);
  if (program === 'go') return ['test', 'build', 'vet'].includes(first);
  if (['npm', 'pnpm', 'yarn', 'bun'].includes(program)) {
    const script = first === 'run' ? second : first;
    return /^(test|build|lint|check|typecheck)(:|$)/.test(script ?? '');
  }
  if (program === 'node') return args.includes('--test') || args.includes('--check') || first === 'run-tests.mjs';
  if (['python', 'python3', 'py'].includes(program)) {
    const module = args[args.indexOf('-m') + 1];
    return args.includes('-m') && ['pytest', 'unittest', 'py_compile'].includes(module);
  }
  return program === 'pytest' || program === 'tsc';
}

/** A short name for a check: "cargo check", "npm run build". */
export function checkName(command) {
  const { program, args } = words(command);
  if (['cargo', 'go', 'npm', 'pnpm', 'yarn', 'bun'].includes(program) && args.length) {
    return [program, ...args.slice(0, args[0] === 'run' ? 2 : 1)].join(' ');
  }
  const line = commandLine({ program: program || command?.program, args: command?.args });
  return line.length > 60 ? `${line.slice(0, 57)}…` : line;
}

/**
 * The runner of a test-suite run (not a build or a lint): cargo test, pytest, node --test,
 * a project's own `node run-tests.mjs`, npm test, bun test; else ''.
 */
function testRunner(command) {
  const { program, args } = words(command);
  const p = String(program).toLowerCase().replace(/\.(exe|cmd)$/, '');
  if (p === 'cargo' && args[0] === 'test') return 'cargo';
  const python = ['python', 'python3', 'py'].includes(p) && args[0] === '-m';
  if (p === 'pytest' || (python && args[1] === 'pytest')) return 'pytest';
  if (python && args[1] === 'unittest') return 'unittest';
  if (p === 'node' && args.includes('--test')) return 'node';
  // A project's own script is not Node's discovery, as on the host.
  if (p === 'node' && /test/i.test(String(args[0] ?? ''))) return `node ${args[0]}`;
  const script = args[0] === 'run' ? args[1] : args[0];
  // Bun's own runner is not the package's test script, as on the host.
  if (p === 'bun' && script === 'test') return 'bun';
  if (['npm', 'pnpm', 'yarn'].includes(p) && script === 'test') return 'package';
  return p === 'go' && args[0] === 'test' ? 'go' : '';
}

const folder = (command) => String(command?.cwd ?? '').replace(/[\\/]+$/, '');

/**
 * For replies saved before the host's evidence covered every folder: a test run counts as
 * superseded only if a later run of the same runner passed in the same folder, so another
 * runner's or another folder's failure stays shown.
 */
function laterPasses(lookups) {
  const lastPass = new Map(); // runner and folder → index of its latest passing run
  lookups.forEach((step, index) => {
    const runner = step?.command ? testRunner(step.command) : '';
    if (runner && !outcome(step)) lastPass.set(`${runner}\n${folder(step.command)}`, index);
  });
  return (command, index) => {
    const runner = testRunner(command);
    return Boolean(runner) && (lastPass.get(`${runner}\n${folder(command)}`) ?? -1) > index;
  };
}

/** Which test steps this line leaves out because the host, or a later pass, accounts for them. */
function settledTests(msg, lookups) {
  const evidence = msg?.agent?.testEvidence;
  const hostTests = Array.isArray(evidence?.ids) ? new Set(evidence.ids) : null;
  // The host's `open` lists every unresolved failure in any folder: its steps are left to it.
  if (hostTests && evidence.allFolders === true) return (step) => hostTests.has(step.id);
  const passedLater = laterPasses(lookups);
  // Older evidence listed only the changed projects' failures, so a failure elsewhere is shown
  // here unless the host named that check or the same runner later passed in the same folder.
  if (hostTests) {
    const named = new Set((Array.isArray(evidence.open) ? evidence.open : []).map((o) => o?.check));
    return (step, index) => hostTests.has(step.id)
      && (named.has(checkName(step.command)) || passedLater(step.command, index));
  }
  // Replies saved before the host kept evidence: only when it said "verified".
  if (msg?.agent?.testStatus !== 'verified') return () => false;
  return (step, index) => passedLater(step.command, index);
}

function outcome(step) {
  const command = step.command;
  if (!command?.launched) return 'didn’t run';
  if (command.exitCode === 0) return null;
  return Number.isInteger(command.exitCode) ? 'failed' : 'didn’t finish';
}

/**
 * "Not verified: cargo check didn’t run" for a reply whose checks were refused, stopped, failed
 * or cut off by the run's limit; '' otherwise. The last attempt of each check counts.
 */
export function unverifiedText(msg) {
  if (typeof msg?.agent?.statusLine === 'string') return msg.agent.statusLine;
  // Newer replies carry the host's test evidence: the test steps it judged and the failures still
  // open. Those steps are left to it, so this line cannot disagree with the host's verdict.
  const evidence = msg?.agent?.testEvidence;
  const records = Array.isArray(msg?.agent?.verification) ? msg.agent.verification : [];
  const scheduled = new Set(records.filter((r) => r?.kind !== 'review').map((r) => r?.lookupId).filter(Boolean));
  const lookups = Array.isArray(msg?.lookups) ? msg.lookups : [];
  const settled = settledTests(msg, lookups);
  const checks = new Map(); // command line and folder → { name, state }
  lookups.forEach((step, index) => {
    const command = step?.command;
    if (!command || !(scheduled.has(step.id) || isCheckCommand(command))) return;
    if (settled(step, index)) return;
    const cwd = String(command.cwd ?? '');
    const state = outcome(step);
    const { program, args } = words(command);
    // A later passing test, build or lint also compiled what `cargo check` checks.
    if (!state && program === 'cargo' && args[0] !== 'check') {
      for (const [key, c] of checks) if (c.compileOnly && c.cwd === cwd) checks.delete(key);
    }
    checks.set(`${commandLine(command)}\n${cwd}`, {
      name: checkName(command), state, cwd, compileOnly: program === 'cargo' && args[0] === 'check',
    });
  });
  const open = Array.isArray(evidence?.ids) && Array.isArray(evidence.open) ? evidence.open : [];
  const bad = open.map((o) => `${o?.check} ${o?.state === 'didntFinish' ? 'didn’t finish' : 'failed'}`);
  bad.push(...[...checks.values()].filter((c) => c.state).map((c) => `${c.name} ${c.state}`));
  for (const r of records) {
    if (r?.notRun) bad.push(r.kind === 'codeCheck' ? 'the code check didn’t run' : 'the project tests didn’t run');
  }
  const said = [...new Set(bad)];
  if (!said.length) return '';
  const more = said.length > NAMED ? ` and ${said.length - NAMED} more` : '';
  return `Not verified: ${said.slice(0, NAMED).join(', ')}${more}`;
}

/**
 * One final status for a reply: the warning line ('' when none) and the label at the end of the
 * summary. A reply with a warning never also reads "Verified" or as finished work.
 */
export function finalStatus(msg, end) {
  const warning = unverifiedText(msg);
  if (!warning) return { warning, label: end };
  if (end === 'Run complete') return { warning, label: 'Run ended' };
  if (['verified', 'partial'].includes(msg?.agent?.stop)) {
    return { warning, label: warning.startsWith('Partially verified') ? 'Partially verified' : 'Not verified' };
  }
  return { warning, label: end };
}

/** Display the saved check line outside the model's Markdown. */
export function answerWithSeparateCheckLine(msg) {
  const text = msg?.content ?? '';
  const line = msg?.agent?.statusLine;
  return typeof line === 'string' && line && text.endsWith(line)
    ? text.slice(0, -line.length)
    : text;
}

/** While a check waits for approval: "Not verified yet: cargo check hasn’t run"; else ''. */
export function pendingCheckText(lookup) {
  const command = lookup?.args;
  return isCheckCommand(command) ? `Not verified yet: ${checkName(command)} hasn’t run` : '';
}
