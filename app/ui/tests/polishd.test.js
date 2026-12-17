// Polish D: a reply reads in the order it happened, chips keep their height, waiting steps are
// worded by kind and answered once from the card or the approval bar, and a reply whose checks
// did not run or pass never reads as finished work.

import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { replyTimeline } from '../js/chat/timelinefmt.js';
import { newTurn, applyEvent, liveMessage, liveStatusText } from '../js/chat/stream.js';
import { askKind, askTitle, askWhere, askNotes, pausedText } from '../js/chat/askfmt.js';
import { askState } from '../js/chat/askstate.js';
import { askAnnouncement } from '../js/announcefmt.js';
import { answerWithSeparateCheckLine, unverifiedText, pendingCheckText, isCheckCommand, finalStatus } from '../js/chat/verifyfmt.js';
import { agentStopText } from '../js/chat/sentfmt.js';

test('a full context has its own stop text', () => {
  assert.match(agentStopText('contextFull'), /context filled/);
  assert.notEqual(agentStopText('contextFull'), agentStopText('maxTokens'));
});

test('a context retry rewinds only the clipped round', () => {
  const turn = newTurn();
  applyEvent(turn, { type: 'text_delta', text: 'First round 🦉' });
  applyEvent(turn, { type: 'reasoning_delta', text: 'Earlier reasoning' });
  applyEvent(turn, { type: 'text_delta', text: ' clipped response' });
  applyEvent(turn, { type: 'reasoning_delta', text: ' clipped reasoning' });
  applyEvent(turn, {
    type: 'round_rewind', textChars: 'First round 🦉'.length, thinkingChars: 'Earlier reasoning'.length,
  });
  assert.equal(turn.content, 'First round 🦉');
  assert.equal(turn.thinking, 'Earlier reasoning');
  assert.equal(turn.phase, 'waiting');
});

const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), 'utf8');
const shape = (blocks) => blocks.map((b) => (b.type === 'text'
  ? b.text.trim() : `[${[...b.skills.map((s) => s.name), ...b.lookups.map((l) => l.id)].join(' ')}]`));

test('saved host evidence takes precedence over older check attempts', () => {
  const lookups = [{ command: { program: 'cargo', args: ['test'], launched: true, exitCode: 1 } }];
  const retried = [...lookups, { command: { program: 'cargo', args: ['test', '--quiet'], launched: true, exitCode: 0 } }];
  assert.equal(unverifiedText({ agent: { testStatus: 'verified' }, lookups: retried }), '');
  for (const [testStatus, statusLine] of [
    ['testsFailed', 'Not verified: the latest test run failed or did not finish.'],
    ['partial', 'Partially verified: the tests that ran passed, but the full suite did not run.'],
    ['notVerified', 'Not verified: no tests ran after the last change.'],
  ]) {
    assert.equal(unverifiedText({ agent: { testStatus, statusLine }, lookups }), statusLine);
    const modelText = 'Unclosed Markdown fence\n```\nAll tests passed.\n\n';
    assert.equal(answerWithSeparateCheckLine({ content: modelText + statusLine, agent: { statusLine } }), modelText);
  }
  assert.deepEqual(['verified', 'partial', 'notVerified', 'outOfSteps'].map(agentStopText),
    ['Verified', 'Partially verified', 'Not verified', 'Out of steps']);
});

// H3: a reply's test warning comes from the host's own evidence, never a second guess here.
const testStep = (id, program, args, exitCode, launched = true) => ({
  id, command: { program, args, cwd: 'C:\proj', launched, exitCode },
});

test('a failure of one test runner stays visible when another runner passes', () => {
  const lookups = [testStep('a', 'cargo', ['test'], 101), testStep('b', 'node', ['--test'], 0)];
  // A reply saved before the host kept evidence, and wrongly called verified.
  assert.equal(unverifiedText({ agent: { testStatus: 'verified' }, lookups }), 'Not verified: cargo test failed');
  // The host's evidence names the open failure, whatever the steps would suggest.
  const testEvidence = { ids: ['a', 'b'], open: [{ check: 'cargo test', state: 'failed' }] };
  assert.equal(unverifiedText({ agent: { testStatus: 'testsFailed', testEvidence }, lookups }),
    'Not verified: cargo test failed');
  const stopped = { ids: ['a'], open: [{ check: 'cargo test', state: 'didntFinish' }] };
  assert.equal(unverifiedText({ agent: { testEvidence: stopped }, lookups: lookups.slice(0, 1) }),
    'Not verified: cargo test didn’t finish');
});

test('test steps the host judged are left to it; other checks still count', () => {
  const lookups = [
    testStep('a', 'cargo', ['test', 'parser'], 101), testStep('r', 'cargo', ['test'], 0, false),
    testStep('b', 'cargo', ['test'], 0), testStep('c', 'cargo', ['clippy'], 1),
  ];
  const testEvidence = { ids: ['a', 'r', 'b'], open: [] };
  assert.equal(unverifiedText({ agent: { testStatus: 'verified', testEvidence }, lookups }),
    'Not verified: cargo clippy failed');
  assert.equal(unverifiedText({ agent: { testStatus: 'verified', testEvidence }, lookups: lookups.slice(0, 3) }), '');
  // A test command the host did not recognise is judged like any other check.
  const nextest = testStep('n', 'cargo', ['nextest', 'run'], 1);
  assert.equal(unverifiedText({ agent: { testStatus: 'verified', testEvidence }, lookups: [nextest] }),
    'Not verified: cargo nextest failed');
  // Older replies: a later pass of the same runner still supersedes a filtered failure.
  assert.equal(unverifiedText({ agent: { testStatus: 'verified' }, lookups: lookups.slice(0, 3) }), '');
  const many = { ids: [], open: ['cargo test', 'node --test', 'pytest'].map((check) => ({ check, state: 'failed' })) };
  assert.equal(unverifiedText({ agent: { testEvidence: many }, lookups: [] }),
    'Not verified: cargo test failed, node --test failed and 1 more');
});

test('older replies: python and bun test forms match the host’s runners', () => {
  const older = (lookups) => unverifiedText({ agent: { testStatus: 'verified' }, lookups });
  // Any spelling of pytest passing later supersedes an earlier pytest failure.
  for (const [program, args] of [['python3', ['-m', 'pytest']], ['py', ['-m', 'pytest']], ['python', ['-m', 'pytest']]]) {
    assert.equal(older([testStep('a', 'pytest', [], 1), testStep('b', program, args, 0)]), '', program);
  }
  assert.equal(older([testStep('a', 'python3', ['-m', 'unittest'], 1), testStep('b', 'py', ['-m', 'unittest'], 0)]), '');
  // bun test is its own runner: it neither clears nor is cleared by npm test.
  assert.equal(older([testStep('a', 'npm', ['test'], 1), testStep('b', 'bun', ['test'], 0)]), 'Not verified: npm test failed');
  assert.equal(older([testStep('a', 'bun', ['test'], 1), testStep('b', 'npm', ['test'], 0)]), 'Not verified: bun test failed');
  assert.equal(older([testStep('a', 'bun', ['test'], 1), testStep('b', 'bun', ['test'], 0)]), '');
});

// H3 re-review: failures elsewhere stay visible, older replies match by runner and folder, and a
// reply has one final status.
const inFolder = (id, program, args, exitCode, cwd) => ({ id, command: { program, args, cwd, launched: true, exitCode } });

test('older evidence: a failure in another folder stays visible', () => {
  // Edit A, cargo fails in B, cargo passes in A: evidence saved before it covered every folder.
  const lookups = [inFolder('x', 'cargo', ['test'], 101, 'C:/b'), inFolder('y', 'cargo', ['test'], 0, 'C:/a')];
  const older = { ids: ['x', 'y'], open: [] };
  assert.equal(unverifiedText({ agent: { testStatus: 'verified', testEvidence: older }, lookups }), 'Not verified: cargo test failed');
  // A later pass in that same folder still settles it.
  const fixed = [...lookups, inFolder('z', 'cargo', ['test', '--quiet'], 0, 'C:/b/')];
  assert.equal(unverifiedText({ agent: { testStatus: 'verified', testEvidence: { ids: ['x', 'y', 'z'], open: [] } }, lookups: fixed }), '');
  // Newer evidence lists every open failure itself, so its steps are left to it.
  const newer = { ids: ['x', 'y'], open: [{ check: 'cargo test in b', state: 'failed' }], allFolders: true };
  assert.equal(unverifiedText({ agent: { testStatus: 'testsFailed', testEvidence: newer }, lookups }), 'Not verified: cargo test in b failed');
  assert.equal(unverifiedText({ agent: { testStatus: 'verified', testEvidence: { ...newer, open: [] } }, lookups }), '');
});

// Final review F2: a refused test is never hidden by the host's evidence, even when an older
// host listed its step; a later run the host judged replaces it.
test('a refused test stays shown as not run unless a later run of it was judged', () => {
  const refused = { id: 'd', command: { program: 'npm', args: ['test'], cwd: 'C:/a', launched: false } };
  const pass = inFolder('p', 'cargo', ['test'], 0, 'C:/a');
  const evidence = (ids) => ({ ids, open: [], allFolders: true });
  // Newer hosts leave the refused step out; older ones listed it among their ids.
  for (const ids of [['p'], ['d', 'p']]) {
    assert.equal(unverifiedText({ agent: { testStatus: 'verified', testEvidence: evidence(ids) }, lookups: [refused, pass] }),
      'Not verified: npm test didn’t run', ids.join());
    assert.equal(finalStatus({ agent: { stop: 'verified', testEvidence: evidence(ids) }, lookups: [refused, pass] }, 'Verified').label,
      'Not verified');
  }
  const retried = inFolder('r', 'npm', ['test'], 0, 'C:/a');
  assert.equal(unverifiedText({ agent: { testStatus: 'verified', testEvidence: evidence(['p', 'r']) }, lookups: [refused, pass, retried] }), '');
  // A failed retry is the host's to report.
  const failed = inFolder('r', 'npm', ['test'], 1, 'C:/a');
  const open = { ids: ['p', 'r'], open: [{ check: 'npm test', state: 'failed' }], allFolders: true };
  assert.equal(unverifiedText({ agent: { testStatus: 'testsFailed', testEvidence: open }, lookups: [refused, pass, failed] }),
    'Not verified: npm test failed');
});

test('older replies: a pass in another folder or of the project script does not settle a failure', () => {
  const older = (lookups) => unverifiedText({ agent: { testStatus: 'verified' }, lookups });
  assert.equal(older([inFolder('a', 'cargo', ['test'], 101, 'C:/a'), inFolder('b', 'cargo', ['test'], 0, 'C:/b')]),
    'Not verified: cargo test failed');
  assert.equal(older([inFolder('a', 'cargo', ['test'], 101, 'C:/a'), inFolder('b', 'cargo', ['test'], 0, 'C:/a')]), '');
  assert.equal(older([inFolder('a', 'node', ['run-tests.mjs'], 1, 'C:/a'), inFolder('b', 'node', ['--test'], 0, 'C:/a')]),
    'Not verified: node run-tests.mjs failed');
  assert.equal(older([inFolder('a', 'node', ['--test'], 1, 'C:/a'), inFolder('b', 'node', ['run-tests.mjs'], 0, 'C:/a')]),
    'Not verified: node --test failed');
  assert.equal(older([inFolder('a', 'node', ['run-tests.mjs'], 1, 'C:/a'), inFolder('b', 'node', ['run-tests.mjs'], 0, 'C:/a')]), '');
});

test('older replies: folders compare as the host compares them', () => {
  const older = (lookups) => unverifiedText({ agent: { testStatus: 'verified' }, lookups });
  // Windows paths without case, either separator, with or without a trailing slash.
  assert.equal(older([inFolder('a', 'cargo', ['test'], 101, 'C:\\Work\\App'), inFolder('b', 'cargo', ['test'], 0, 'c:/work/app/')]), '');
  // Linux paths keep their case.
  assert.equal(older([inFolder('a', 'cargo', ['test'], 101, '/work/App'), inFolder('b', 'cargo', ['test'], 0, '/work/app')]),
    'Not verified: cargo test failed');
  // `cargo test --workspace` above a member covers it; a plain or filtered run there does not.
  const member = inFolder('a', 'cargo', ['test'], 101, 'C:\\work\\crates\\api');
  assert.equal(older([member, inFolder('b', 'cargo', ['test', '--workspace'], 0, 'C:/Work')]), '');
  assert.equal(older([member, inFolder('b', 'cargo', ['test'], 0, 'C:/work')]), 'Not verified: cargo test failed');
  assert.equal(older([member, inFolder('b', 'cargo', ['test', '--workspace', 'parser'], 0, 'C:/work')]), 'Not verified: cargo test failed');
  assert.equal(older([member, inFolder('b', 'cargo', ['test', '--workspace'], 0, 'C:/work/crates/ap')]), 'Not verified: cargo test failed');
  // Another runner's workspace-wide pass is not cargo's.
  assert.equal(older([inFolder('a', 'pytest', [], 1, 'C:/work/py'), inFolder('b', 'cargo', ['test', '--workspace'], 0, 'C:/work')]),
    'Not verified: pytest failed');
});

test('a reply with a warning never also reads Verified', () => {
  const clippy = [inFolder('c', 'cargo', ['clippy'], 1, 'C:/a')];
  const evidence = { ids: [], open: [], allFolders: true };
  for (const stop of ['verified', 'partial']) {
    const msg = { agent: { stop, testStatus: stop, testEvidence: evidence }, lookups: clippy };
    assert.deepEqual(finalStatus(msg, agentStopText(stop)), { warning: 'Not verified: cargo clippy failed', label: 'Not verified' });
  }
  // The host's own line and its label agree already.
  const statusLine = 'Partially verified: the tests that ran passed, but the full suite did not run.';
  assert.deepEqual(finalStatus({ agent: { stop: 'partial', statusLine } }, 'Partially verified'),
    { warning: statusLine, label: 'Partially verified' });
  const quiet = 'Not verified: npm test succeeded, but its output did not show any test results.';
  assert.deepEqual(finalStatus({ agent: { stop: 'notVerified', statusLine: quiet } }, 'Not verified'),
    { warning: quiet, label: 'Not verified' });
  assert.deepEqual(finalStatus({ agent: { stop: 'verified', testEvidence: evidence }, lookups: [] }, 'Verified'),
    { warning: '', label: 'Verified' });
  // Tests ignored by design are counted in the label, never with a warning.
  const ignored = { ...evidence, ignored: 1 };
  assert.deepEqual(finalStatus({ agent: { stop: 'verified', testEvidence: ignored }, lookups: [] }, 'Verified'),
    { warning: '', label: 'Verified (1 ignored)' });
  assert.deepEqual(finalStatus({ agent: { stop: 'verified', testEvidence: ignored }, lookups: clippy }, 'Verified'),
    { warning: 'Not verified: cargo clippy failed', label: 'Not verified' });
  const skipped = 'Partially verified: the tests passed, but 2 more tests were skipped than before.';
  assert.deepEqual(finalStatus({ agent: { stop: 'partial', statusLine: skipped, testEvidence: ignored } }, 'Partially verified'),
    { warning: skipped, label: 'Partially verified' });
  assert.deepEqual(finalStatus({ agent: { stop: 'completed' }, lookups: clippy }, 'Run complete'),
    { warning: 'Not verified: cargo clippy failed', label: 'Run ended' });
  assert.deepEqual(finalStatus({ agent: { stop: 'outOfSteps' }, lookups: clippy }, 'Out of steps'),
    { warning: 'Not verified: cargo clippy failed', label: 'Out of steps' });
  // The view uses this one status, not a second guess.
  assert.match(read('js/chat/view.js'), /finalStatus\(msg, end\)/);
});

test('text and steps alternate in the order they happened, grouped where no text came between', () => {
  const content = 'First.\n\nSecond.\n\nLast.';
  const lookups = [
    { id: 'a', textAt: 6 }, { id: 'b', textAt: 6 },
    { id: 'c', textAt: 17 }, { id: 'd', textAt: 17 },
  ];
  assert.deepEqual(shape(replyTimeline(content, [], lookups)), ['First.', '[a b]', 'Second.', '[c d]', 'Last.']);
  // A round with no words of its own joins the group before it: only the blank line sits between.
  const quiet = [{ id: 'a', textAt: 6 }, { id: 'b', textAt: 8 }];
  assert.deepEqual(shape(replyTimeline('First.\n\nLast.', [], quiet)), ['First.', '[a b]', 'Last.']);
  // A /name skill comes before any text; a step after the last words ends the reply.
  const skills = [{ name: 'skill', textAt: 0 }];
  assert.deepEqual(shape(replyTimeline('Done.', skills, [{ id: 'x', textAt: 5 }])), ['[skill]', 'Done.', '[x]']);
  assert.deepEqual(shape(replyTimeline('', [], [])), ['']);
});

test('a reply saved before steps recorded their place is shown as it always was', () => {
  assert.deepEqual(shape(replyTimeline('Text.', [], [{ id: 'a' }, { id: 'b', textAt: 2 }])), ['[a b]', 'Text.']);
});

test('while streaming, each step keeps the place it first appeared at', () => {
  const turn = newTurn();
  applyEvent(turn, { type: 'text_delta', text: 'Let me check.' });
  applyEvent(turn, { type: 'lookup', lookup: { id: 'a', tool: 'read_file', status: 'running' } });
  applyEvent(turn, { type: 'lookup', lookup: { id: 'a', tool: 'read_file', status: 'done' } });
  applyEvent(turn, { type: 'text_delta', text: '\n\nNow the edit.' });
  applyEvent(turn, { type: 'lookup', lookup: { id: 'b', tool: 'edit_file', status: 'asking', change: {} } });
  assert.deepEqual(shape(replyTimeline(turn.content, turn.skills, turn.lookups)), ['Let me check.', '[a]', 'Now the edit.', '[b]']);
  assert.equal(turn.lookups[0].textAt, 13);
  assert.equal(liveMessage(turn).lookups[0].textAt, 13);
});

const change = (extra = {}) => ({
  id: 'c1', tool: 'edit_file', status: 'asking', args: { path: 'Cargo.toml' }, scope: { kind: 'change' },
  change: { kind: 'modify', path: 'C:\\proj\\Cargo.toml', diff: { added: 4, removed: 1 } }, ...extra,
});
const command = (args = ['check']) => ({
  id: 'k1', tool: 'run_command', status: 'asking', args: { program: 'cargo', args }, scope: { kind: 'command' },
});
const lookup = { id: 'l1', tool: 'read_file', status: 'asking', args: { path: 'src/main.rs' }, scope: { kind: 'lookup' } };

test('a waiting step is worded by what it is', () => {
  assert.deepEqual([change(), command(), lookup].map(askKind), ['change', 'command', 'lookup']);
  assert.equal(askTitle(change()), 'Edit Cargo.toml (+4 −1)');
  assert.equal(askTitle(command()), 'Run cargo check');
  assert.equal(askTitle(lookup), 'Read file src/main.rs');
  assert.equal(pausedText(change()), 'Paused: allow or deny the change below');
  assert.equal(pausedText(lookup), 'Paused: allow or deny the lookup below');
  assert.equal(pausedText(command()), 'Paused for command approval');
  const status = (l) => liveStatusText({ ...newTurn(), lookups: [l] });
  assert.equal(status(change()), 'Paused: allow or deny the change below');
  assert.equal(status(command()), 'Paused for command approval · Not verified yet: cargo check hasn’t run');
  assert.equal(status(command(['add', 'egui'])), 'Paused for command approval');
  assert.match(askAnnouncement('Edit Cargo.toml (+4 −1)', 'change'), /make a change: Edit Cargo\.toml/);
  assert.match(askAnnouncement('Run cargo check', 'command'), /run a command/);
});

test('one answer acts once and reaches both the card and the bar', () => {
  const state = askState({ ...change(), id: 'once', askedAt: new Date(0).toISOString(), timeoutSecs: 300 });
  const card = [];
  const bar = [];
  state.subscribe(() => card.push([state.locked, state.status]));
  state.subscribe(() => bar.push([state.locked, state.status]));
  assert.match(state.timerText(0), /counts as Deny in 5:00/);
  const sent = [];
  assert.equal(state.answer('once', (d) => sent.push(d)), true);
  assert.equal(state.answer('deny', (d) => sent.push(d)), false);
  assert.equal(askState({ id: 'once' }), state);
  assert.deepEqual(sent.map((d) => [d.lookupId, d.allow, d.scope]), [['once', true, 'once']]);
  assert.deepEqual(card, bar);
  assert.deepEqual(card.at(-1), [true, 'Allowed. Running it…']);
  // An answer that did not go through can be given again.
  sent[0].failed('The confirmation was declined.');
  assert.equal(state.locked, false);
  assert.equal(state.note, 'The confirmation was declined.');
  assert.equal(state.answer('deny', (d) => sent.push(d)), true);
  assert.deepEqual([sent[1].allow, sent[1].scope], [false, 'once']);
  sent[1].stale();
  assert.equal(state.timerText(), 'This change is no longer waiting.');
});

const ran = (args, exitCode, extra = {}) => ({
  id: `${args.join('-')}-${exitCode}`,
  tool: 'run_command',
  command: { program: 'cargo', args, cwd: 'p', launched: exitCode !== null, exitCode, ...extra },
});

test('a refused, failed or cut-off check is said; a passing one is not', () => {
  const msg = (...lookups) => ({ lookups, agent: { verification: [] } });
  assert.equal(unverifiedText(msg(ran(['check'], null, { status: 'refused' }))), 'Not verified: cargo check didn’t run');
  assert.equal(unverifiedText(msg(ran(['test'], 101))), 'Not verified: cargo test failed');
  assert.equal(unverifiedText(msg(ran(['check'], null, { launched: true }))), 'Not verified: cargo check didn’t finish');
  assert.equal(unverifiedText(msg(ran(['check'], 101), ran(['check'], 0))), '');
  assert.equal(unverifiedText(msg(ran(['check'], 101), ran(['test'], 0))), '');
  assert.equal(unverifiedText(msg(ran(['test'], 101), ran(['check'], 0))), 'Not verified: cargo test failed');
  assert.equal(unverifiedText(msg(ran(['--version'], null))), ''); // not a check
  assert.equal(unverifiedText(msg()), '');
  // A check the owner set themselves counts because the harness scheduled it.
  const own = { id: 'own', command: { program: 'make', args: ['verify'], launched: false } };
  assert.equal(unverifiedText({ lookups: [own], agent: { verification: [{ kind: 'codeCheck', lookupId: 'own' }] } }),
    'Not verified: make verify didn’t run');
  assert.equal(unverifiedText({ agent: { verification: [{ kind: 'test', notRun: true }] } }),
    'Not verified: the project tests didn’t run');
  assert.equal(pendingCheckText(command(['build'])), 'Not verified yet: cargo build hasn’t run');
  assert.equal(isCheckCommand({ program: 'npm.cmd', args: ['run', 'build'] }), true);
  assert.equal(isCheckCommand({ program: 'python', args: ['-m', 'http.server'] }), false);
});

test('chips keep their own height and a waiting card is not laid out as a chip', () => {
  assert.match(read('css/tools.css'), /\.tool-chips \{[^}]*align-items: flex-start/);
  assert.doesNotMatch(read('css/features.css'), /\.ask-card \{[^}]*flex-basis/);
  assert.match(read('js/chat/toolchips.js'), /l\.status === 'asking' \? this\.el : this\.row/);
});

test('the approval bar cannot approve by accident', () => {
  const bar = read('js/chat/askbar.js');
  assert.match(bar, /b\.type = 'button'/); // never the composer form's submit button
  assert.doesNotMatch(bar, /allow\.focus|autofocus/);
  assert.doesNotMatch(bar, /(document|window)\.addEventListener\('key/);
  assert.match(bar, /e\.repeat/);
  // Focus stays in the bar while its buttons are disabled, then goes back to the message box.
  assert.match(bar, /bar\.contains\(document\.activeElement\)\) bar\.focus\(\);\s*askState/);
});

test('the bar names exactly what Allow approves: the full path and a move destination', () => {
  assert.equal(askWhere(change()), 'C:\\proj\\Cargo.toml');
  const move = change({ tool: 'move_path', change: { kind: 'move', path: 'C:\\proj\\a.txt', to: 'C:\\proj\\old\\a.txt' } });
  assert.equal(askWhere(move), 'C:\\proj\\a.txt → C:\\proj\\old\\a.txt');
  assert.equal(askWhere(command()), '');
  assert.equal(askWhere(lookup), '');
  assert.doesNotMatch(read('css/features.css').match(/\.ask-bar-title \{[^}]*\}/)[0], /line-clamp/);
});

test('the approval bar is as informed as the card: working folder, recipient and changed warning', () => {
  const run = {
    ...command(['test']),
    args: { program: 'cargo', args: ['test'], cwd: '\\\\?\\C:\\proj\\crate' },
    scope: { kind: 'command', remoteOrigin: 'http://192.168.1.5:11434', changedSince: 'trusted' },
  };
  assert.equal(askWhere(run), 'In C:\\proj\\crate');
  const notes = askNotes(run);
  assert.equal(notes[0], 'Recipient: http://192.168.1.5:11434');
  assert.match(notes[1], /may have changed this project since you trusted it/);
  assert.match(askNotes({ ...run, scope: { kind: 'command', changedSince: 'allowed' } })[0], /since you allowed this command/);
  assert.match(askNotes({ ...run, scope: { kind: 'command', changedSince: 'changed' } })[0], /may have changed files in your workspace/);
  assert.deepEqual(askNotes(command()), []);
  assert.deepEqual(askNotes(lookup), []);
  // The bar draws and announces them.
  const bar = read('js/chat/askbar.js');
  assert.match(bar, /askNotes\(next\)\.join/);
  assert.match(bar, /\.\.\.askNotes\(next\)/);
});
