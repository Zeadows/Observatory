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

/** The runner of a test-suite run (not a build or a lint): cargo test, pytest, node --test, npm test, bun test; else ''. */
function testRunner(command) {
  const { program, args } = words(command);
  const p = String(program).toLowerCase().replace(/\.(exe|cmd)$/, '');
  if (p === 'cargo' && args[0] === 'test') return 'cargo';
  const python = ['python', 'python3', 'py'].includes(p) && args[0] === '-m';
  if (p === 'pytest' || (python && args[1] === 'pytest')) return 'pytest';
  if (python && args[1] === 'unittest') return 'unittest';
  if (p === 'node' && (args.includes('--test') || /test/i.test(String(args[0] ?? '')))) return 'node';
  const script = args[0] === 'run' ? args[1] : args[0];
  // Bun's own runner is not the package's test script, as on the host.
  if (p === 'bun' && script === 'test') return 'bun';
  if (['npm', 'pnpm', 'yarn'].includes(p) && script === 'test') return 'package';
  return p === 'go' && args[0] === 'test' ? 'go' : '';
}

/**
 * Replies saved before the host kept test evidence: when the host said "verified", a test run is
 * dropped only if a later run of the same runner passed, so another runner's failure stays shown.
 */
function olderTestPasses(msg, lookups, hostTests) {
  if (hostTests || msg?.agent?.testStatus !== 'verified') return () => false;
  const lastPass = new Map(); // runner → index of its latest passing run
  lookups.forEach((step, index) => {
    const runner = step?.command ? testRunner(step.command) : '';
    if (runner && !outcome(step)) lastPass.set(runner, index);
  });
  return (command, index) => {
    const runner = testRunner(command);
    return Boolean(runner) && (lastPass.get(runner) ?? -1) > index;
  };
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
  const hostTests = Array.isArray(evidence?.ids) ? new Set(evidence.ids) : null;
  const records = Array.isArray(msg?.agent?.verification) ? msg.agent.verification : [];
  const scheduled = new Set(records.filter((r) => r?.kind !== 'review').map((r) => r?.lookupId).filter(Boolean));
  const lookups = Array.isArray(msg?.lookups) ? msg.lookups : [];
  const passedLater = olderTestPasses(msg, lookups, hostTests);
  const checks = new Map(); // command line and folder → { name, state }
  lookups.forEach((step, index) => {
    const command = step?.command;
    if (!command || !(scheduled.has(step.id) || isCheckCommand(command))) return;
    if (hostTests ? hostTests.has(step.id) : passedLater(command, index)) return;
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
  const open = hostTests && Array.isArray(evidence.open) ? evidence.open : [];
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
