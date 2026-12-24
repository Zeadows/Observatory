// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// 2d-3/4: skills, Developer mode and "What was sent" — the DOM-free parts, and the stream's
// skill and lookup events.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import {
  lookupChipText, lookupRefused, lookupTitle, skillChipText, skillHow, costText, auditLine, groupSkills, skillsNotes,
  switchesChanged, checkSkillForm, skillCountText, coreCountText, devState, lookupsValue, baseName, sizeText,
  estimateTokens, DEFAULT_MAX_LOOKUPS,
} from '../js/chat/toolfmt.js';
import { sentView, messageView, roundView, summaryRows, optionsLines, msText, charsText, rebuiltMessages, deliveryOf, roundDeliveryOf } from '../js/chat/sentfmt.js';
import { newTurn, applyEvent, liveMessage } from '../js/chat/stream.js';
import { commandAccess, setCommandAccess } from '../js/platform.js';
import { bypassText } from '../js/chat/permfmt.js';
import { sandboxFacts, sandboxLine } from '../js/chat/sandboxfmt.js';
import { commandStep, commandFacts, commandPath, commandAskText, commandAccessText, CHANGED_TRUST_NOTE, CHANGED_APPROVAL_NOTE, CHANGED_FOLDER_NOTE } from '../js/chat/commandsteps.js';

test('lookup chips: running, done and refused', () => {
  assert.equal(lookupChipText({ tool: 'read_file', status: 'running', args: { path: 'src/app.js' } }), 'Read file: app.js…');
  const done = { tool: 'read_file', status: 'done', ok: true, path: 'C:\\p\\src\\app.js', summary: 'app.js (1 KB)' };
  assert.ok(lookupChipText(done).length > 0);
  assert.equal(lookupTitle(done), 'Read file');
  assert.equal(lookupTitle({ ...done, ok: false }), 'Read file (refused)');
});

test('a command that exits nonzero shows its exit code', () => {
  const l = {
    tool: 'run_command', status: 'done', ok: false,
    command: { program: 'cargo', args: ['test'], status: 'exited', launched: true, exitCode: 101 },
  };
  assert.equal(lookupChipText(l), 'cargo test: exit 101');
  assert.equal(lookupTitle(l), 'cargo test');
  assert.equal(lookupRefused(l), false);
  const refused = { ...l, status: 'refused', command: { status: 'refused' } };
  assert.match(lookupChipText(refused), /^Refused /);
  assert.equal(lookupRefused(refused), true);
});

test('command facts show ordinary Windows paths', () => {
  const executable = '\\\\?\\C:\\bin\\cargo.exe';
  const facts = Object.fromEntries(commandFacts({
    executable, target: 'C:\\bin\\cargo.exe', cwd: '\\\\?\\C:\\project',
  }));
  assert.equal(facts.Executable, 'C:\\bin\\cargo.exe');
  assert.equal(facts['Working folder'], 'C:\\project');
  assert.equal(facts['Executable target'], undefined);
  assert.equal(commandPath('\\\\?\\UNC\\server\\share'), '\\\\server\\share');
  assert.equal(commandPath('/usr/bin/cargo'), '/usr/bin/cargo');
});

const LIMITED = {
  writesLimited: true, writable: ['.'], ownFolders: ['temp', 'cache'], sharedFolders: ['/dev/shm'], skipped: [], gaps: ['services'],
  alsoBlocked: ['localServers'], redirected: ['TMPDIR'], readsLimited: false, network: 'kernel',
  mechanism: 'Landlock ABI 6 + seccomp', reason: null,
};
const OPEN = {
  writesLimited: false, writable: [], ownFolders: [], skipped: [], gaps: [], alsoBlocked: [], redirected: [], readsLimited: false,
  network: 'settings', mechanism: null, reason: 'Windows has no safe way yet that also keeps common tools working.',
};

test('a command says in plain words what the system limited', () => {
  const whole = { ...LIMITED, gaps: [] };
  assert.equal(sandboxLine(whole), 'The system kept its changes inside the project folder. The details list the exceptions.');
  assert.equal(sandboxLine({ ...whole, writable: ['/a', '/b'] }), 'The system kept its changes inside your workspace folders. The details list the exceptions.');
  assert.equal(sandboxLine({ ...whole, writable: [] }), 'The system stopped it from making changes to files. The details list the exceptions.');
  // What it can't stop is in the line itself, not only in the details.
  assert.equal(sandboxLine(LIMITED), 'The system kept its changes inside the project folder, unless it asked another running program to make them. The details list the exceptions.');
  for (const writable of [[], ['/a']]) {
    const line = sandboxLine({ ...LIMITED, writable, gaps: ['emptyFiles', 'services'] });
    assert.match(line, /most/);
    assert.match(line, /unless it asked another running program/);
  }
  assert.equal(sandboxLine(OPEN), 'Not limited by the system: Windows has no safe way yet that also keeps common tools working.');
  // The main line never needs the mechanism's name; the details have it.
  assert.doesNotMatch(sandboxLine(LIMITED), /Landlock|seccomp|ABI/);
  assert.deepEqual(sandboxFacts(LIMITED).at(-1), ['How', ['Landlock ABI 6 + seccomp'], false]);
});

test('the details never claim a limit that was not there', () => {
  const facts = (sandbox) => Object.fromEntries(sandboxFacts(sandbox).map(([label, lines]) => [label, lines.join('; ')]));
  const open = facts(OPEN);
  assert.equal(open['Could change files in'], 'Any folder your account can');
  assert.equal(open['Could read'], 'Any file your account can');
  assert.match(open.Network, /^Not blocked by the system/);
  assert.equal(open.How, 'Nothing in the system limited it');
  assert.equal(open['Could still'], undefined);
  const limited = facts(LIMITED);
  assert.equal(limited['Could change files in'], 'The project folder');
  assert.equal(facts({ ...LIMITED, writable: ['.', 'notes'] })['Could change files in'], 'The project folder; notes');
  assert.match(limited['Often stopped by this'], /linked Git worktree.*\/tmp.*Gradle.*Adding a folder to the workspace/);
  // Observatory's own read-only Git, on a Linux version that can't stop files being emptied.
  const git = facts({ ...LIMITED, writable: [], ownFolders: [], sharedFolders: [], gaps: ['emptyFiles'] });
  assert.equal(git['Often stopped by this'], undefined);
  assert.match(git['Could still'], /empty files elsewhere/);
  assert.equal(limited['Could read'], 'Any file your account can');
  assert.equal(limited.Network, 'Blocked by the system, unless it asked another running program to connect for it');
  assert.equal(facts({ ...LIMITED, gaps: [] }).Network, 'Blocked by the system');
  assert.equal(limited['Its own temporary files and caches'], 'A temporary folder of its own, removed when it ended; A cache folder kept for commands in this workspace');
  assert.equal(limited['Memory shared with every program'], '/dev/shm');
  const blocking = facts({ ...LIMITED, gaps: [], alsoBlocked: ['localServers', 'namespaces', 'services'] });
  assert.match(blocking['Also blocked'], /Operation not permitted/);
  assert.match(limited['Also blocked'], /Servers on this PC/);
  assert.match(limited['Could still'], /Docker/);
  assert.match(limited['Could still'], /permissions and dates/);
  const skipped = facts({ ...LIMITED, skipped: [{ folder: '/gone', reason: 'It is not a folder.' }, null] });
  assert.equal(skipped['Folders left out'], '/gone: It is not a folder.');
});

test('a workspace folder is never shown as one of Observatory’s own', () => {
  const names = ['.', 'cache', 'temp', 'constructor', '__proto__'];
  const rows = Object.fromEntries(sandboxFacts({ ...LIMITED, writable: names, ownFolders: ['temp', 'cache', '.', 'constructor'] }));
  assert.deepEqual(rows['Could change files in'], ['The project folder', ...names.slice(1)]);
  const own = rows['Its own temporary files and caches'];
  assert.match(own[1], /^A cache folder/);
  assert.deepEqual(own.slice(2), ['.', 'constructor']);
});

test('with only the network blocked, the line says so', () => {
  const open = { ...OPEN, network: 'kernel', gaps: ['services'], mechanism: 'seccomp', reason: 'This Linux kernel doesn’t have Landlock.' };
  assert.equal(sandboxLine(open), 'Its file changes weren’t limited by the system: This Linux kernel doesn’t have Landlock.');
  const facts = Object.fromEntries(sandboxFacts(open));
  assert.equal(facts['Could change files in'][0], 'Any folder your account can');
  assert.match(facts.Network[0], /^Blocked by the system, unless/);
  const git = { ...LIMITED, writable: [], gaps: ['emptyFiles'] };
  assert.equal(sandboxLine(git), 'The system stopped it from making most changes to files. The details list the exceptions.');
});

test('warnings before a command follow what the core says about this PC', () => {
  const before = commandAccessText();
  assert.match(before, /access files and the network with your account’s permissions/);
  assert.match(bypassText({ changesLimited: false, networkBlocked: false }), /access outside files and the network\.$/);
  assert.match(bypassText({ changesLimited: false, networkBlocked: true }), /access outside files\.$/);
  assert.match(bypassText({ changesLimited: true, networkBlocked: true }), /read files outside your workspace\.$/);
  assert.match(bypassText({ changesLimited: true, networkBlocked: false }), /read files outside your workspace and use the network\.$/);
  // The ways round the limits are in the banner too.
  const linux = { changesLimited: true, networkBlocked: true, services: true };
  assert.equal(bypassText(linux), 'Bypass permissions is on. Commands can read files outside your workspace and ask a program that is already running to change files or use the network for them.');
  assert.match(bypassText({ ...linux, canEmpty: true }), /read files outside your workspace, empty files there and ask a program/);
  assert.match(bypassText({ ...linux, changesLimited: false }), /access outside files and ask a program that is already running to use the network for them\.$/);
  assert.equal(bypassText(commandAccess()), 'Bypass permissions is on. Commands can access outside files and the network.');
  try {
    setCommandAccess({ text: 'The system limits this.', changesLimited: true, networkBlocked: true });
    assert.match(commandAccessText(), /The system limits this\./);
  } finally {
    setCommandAccess(null);
  }
  assert.equal(commandAccessText(), before);
});

test('a record from before, or a damaged one, claims nothing', () => {
  for (const sandbox of [undefined, null, 'yes', {}, { writesLimited: 'yes' }]) {
    assert.equal(sandboxLine(sandbox), null);
    assert.deepEqual(sandboxFacts(sandbox), []);
  }
  assert.equal(sandboxFacts({ writesLimited: false }).find(([label]) => label === 'Network')[1][0], 'Not recorded');
});

test('command details show the line, with the rest folded away', () => {
  class Node {
    constructor(tag) { this.tag = tag; this.children = []; }
    append(...items) { this.children.push(...items); }
    setAttribute() {}
    all(tag) { return this.children.flatMap((c) => [...(c.tag === tag ? [c] : []), ...c.all(tag)]); }
  }
  const before = globalThis.document;
  globalThis.document = { createElement: (tag) => new Node(tag) };
  try {
    const command = { program: 'cargo', args: ['test'], launched: true, exitCode: 0 };
    const [note] = commandStep({ ...command, sandbox: LIMITED }).all('details');
    assert.equal(note.children[0].textContent, sandboxLine(LIMITED));
    assert.ok(!note.open);
    assert.ok(note.all('dd').some((dd) => dd.textContent === 'The project folder'));
    assert.equal(commandStep(command).all('details').length, 0);
    const failed = commandStep({ ...command, exitCode: 1, sandbox: { ...LIMITED, hint: 'That may be why.' } });
    assert.ok(failed.children.some((c) => c.textContent === 'That may be why.'));
  } finally {
    globalThis.document = before;
  }
});

test('skill chips say how a skill came and whether it loaded', () => {
  assert.equal(skillChipText({ name: 'python', status: 'loaded' }), 'Skill: python');
  assert.equal(skillChipText({ name: 'python', status: 'refused' }), 'Skill: python (not loaded)');
  assert.match(skillHow({ name: 'python', status: 'loaded', via: 'slash', tokens: 120 }), /You typed \/python\. About 120 tokens/);
  assert.match(skillHow({ name: 'python', status: 'refused', via: 'tool' }), /load_skill/);
  const cost = { core: 50, index: 80, loaded: 300, budget: 2867, contextLimit: 8192 };
  assert.match(costText(cost), /2,867 of the model's 8,192-token memory/);
});

test('audit lines for loads, refusals and changes', () => {
  const at = '2026-12-09T10:00:00.000Z';
  assert.match(auditLine({ at, kind: 'change', action: 'skill added', skill: 'python' }), /skill added: python$/);
  assert.match(auditLine({ at, skill: 'python', status: 'loaded', via: 'slash', where: 'main', mode: 'chat' }), /loaded python · \/python · chat$/);
  assert.match(auditLine({ at, skill: 'x', status: 'refused', reason: 'over budget', via: 'tool', mode: 'developer' }), /refused x \(over budget\) · model asked · Developer mode$/);
});

test('skills grouped and the switch defaults', () => {
  const skills = [{ name: 'b', group: 'zeta', tokens: 10 }, { name: 'a', group: 'alpha', tokens: 5 }, { name: 'c', group: 'zeta', tokens: 7 }];
  const g = groupSkills(skills, { offGroups: ['zeta'] });
  assert.deepEqual(g.map((x) => [x.group, x.skills.length, x.tokens, x.on]), [['alpha', 1, 5, true], ['zeta', 2, 17, false]]);
  assert.equal(switchesChanged({ enabled: true, off: [], offGroups: [] }), false);
  assert.equal(switchesChanged({ enabled: false, off: [], offGroups: [] }), true);
  assert.equal(switchesChanged({ enabled: true, off: ['a'], offGroups: [] }), true);
  const notes = skillsNotes({ enabled: true, perMessage: { core: 1, index: 2, total: 3 }, limits: { budget: 9, contextLimit: 30, loadSkillTool: false } }, 'm');
  assert.match(notes.cost, /about 3 tokens/);
  assert.match(notes.how, /m can't use tools/);
  assert.match(skillsNotes({ enabled: false }, 'm').cost, /Skills are off/);
});

test('the skill editor checks what the core checks', () => {
  const ok = { name: 'my-skill', group: 'mine', description: 'Use when writing tests', body: 'Do this.' };
  assert.equal(checkSkillForm(ok), null);
  assert.equal(checkSkillForm({ ...ok, name: 'My Skill' }).field, 'name');
  assert.equal(checkSkillForm({ ...ok, name: '../x' }).field, 'name');
  assert.equal(checkSkillForm({ ...ok, group: '' }).field, 'group');
  assert.equal(checkSkillForm({ ...ok, description: 'Writing tests' }).field, 'description');
  assert.equal(checkSkillForm({ ...ok, body: '   ' }).field, 'body');
  assert.equal(checkSkillForm({ ...ok, body: 'x'.repeat(16001) }).field, 'body');
  assert.equal(skillCountText('x'.repeat(35)).warn, false);
  assert.equal(skillCountText('x'.repeat(6000)).warn, true);
  assert.match(coreCountText('one two three').text, /^3 words/);
  assert.equal(estimateTokens('abcdefg'), 2);
});

/** Settings as the core returns them, with its `developer` answer (dev/policy.rs developer_state). */
function coreSettings(mode, usable, refused = []) {
  const requested = mode === 'developer';
  return {
    mode,
    allowedFolders: [...refused, ...usable],
    ...(refused.length ? { refusedFolders: refused.map((path) => ({ path, reason: 'a whole drive' })) } : {}),
    developer: {
      requested,
      active: requested && usable.length > 0,
      reason: !requested ? 'chat' : usable.length ? 'on' : refused.length ? 'refusedFolders' : 'noFolders',
      usableFolders: usable,
      refusedCount: refused.length,
    },
  };
}

test('Developer mode state, folders and the lookup limit', () => {
  assert.equal(devState(coreSettings('chat', ['C:\\p']), null).developer, false);
  const none = devState(coreSettings('developer', []), { tools: true });
  assert.match(none.note, /Until you add a folder/);
  const noTools = devState(coreSettings('developer', ['C:\\p']), { name: 'gemma', tools: false });
  assert.equal(noTools.kind, 'warn');
  assert.match(noTools.note, /gemma can’t use tools/);
  assert.equal(noTools.active, false);
  const on = devState(coreSettings('developer', ['C:\\p']), { tools: true });
  assert.equal(on.note, null);
  assert.equal(on.active, true);
  assert.equal(lookupsValue('10'), 10);
  assert.equal(lookupsValue(' 50 '), 50);
  for (const bad of ['0', '51', '2.5', '', 'ten']) assert.equal(lookupsValue(bad), null, bad);
  assert.equal(DEFAULT_MAX_LOOKUPS, 20);
  assert.equal(baseName('C:\\Users\\me\\proj\\'), 'proj');
  assert.equal(sizeText(2048), '2 KiB');
  assert.equal(sizeText(undefined), '');
});

test('Developer mode comes only from the core: refused folders are never chips or starters (03 F7, 07 G10)', () => {
  // Every stored folder refused: the bar says off and why, with nothing to show as a chip.
  const allRefused = devState(coreSettings('developer', [], ['C:\\', 'C:\\Windows']), { tools: true });
  assert.equal(allRefused.developer, true, 'the switch is still on Developer, so the bar shows');
  assert.equal(allRefused.active, false);
  assert.deepEqual(allRefused.folders, []);
  assert.equal(allRefused.refused, 2);
  assert.equal(allRefused.kind, 'warn');
  assert.match(allRefused.note, /^Developer mode is off: no usable folders \(2 refused\)/);
  // A mix: only the usable folder is a chip.
  const mixed = devState(coreSettings('developer', ['D:\\proj'], ['C:\\']), { tools: true });
  assert.deepEqual(mixed.folders, ['D:\\proj']);
  assert.equal(mixed.active, true);
  // The stored list is never trusted on its own: without the core's answer, nothing is on.
  const storedOnly = devState({ mode: 'developer', allowedFolders: ['C:\\'] }, { tools: true });
  assert.equal(storedOnly.developer, false);
  assert.deepEqual(storedOnly.folders, []);
  // The core lists usable folders only in Developer mode.
  assert.deepEqual(devState(coreSettings('chat', ['D:\\proj']), null).folders, []);
  // Every place that shows Developer mode goes through devState, never the stored list.
  const read = (p) => readFileSync(fileURLToPath(new URL(p, import.meta.url)), 'utf8');
  for (const file of ['../js/chat/emptystate.js', '../js/chat/devbar.js']) {
    const src = read(file);
    assert.match(src, /devState\(/, file);
    assert.doesNotMatch(src, /allowedFolders/, `${file} must not read the stored folder list`);
    assert.doesNotMatch(src, /mode === 'developer'/, `${file} must not decide the mode itself`);
  }
  const empty = read('../js/chat/emptystate.js');
  assert.match(empty, /const dev = st\.developer && !st\.noTools && \(st\.folders\.length > 0 \|\| st\.refused === 0\)/);
  assert.match(empty, /devSuggestions\(folders\)/);
});

test('stream: skill and lookup events become chips, a lookup is replaced in place', () => {
  const t = newTurn(0);
  assert.ok(applyEvent(t, { type: 'skill', skill: { name: 'python', status: 'loaded', via: 'slash' } }).has('tools'));
  applyEvent(t, { type: 'lookup', lookup: { id: 'a', tool: 'read_file', status: 'running' } });
  applyEvent(t, { type: 'lookup', lookup: { id: 'b', tool: 'list_folder', status: 'running' } });
  applyEvent(t, { type: 'lookup', lookup: { id: 'a', tool: 'read_file', status: 'done', ok: true, output: 'x' } });
  assert.deepEqual(t.lookups.map((l) => [l.id, l.status]), [['a', 'done'], ['b', 'running']]);
  assert.equal(applyEvent(t, { type: 'lookup' }).size, 0);
  assert.equal(applyEvent(t, { type: 'skill', skill: null }).size, 0);
  const m = liveMessage(t);
  assert.equal(m.skills.length, 1);
  assert.deepEqual(m.lookups.map((l) => l.id), ['a']); // a lookup still running is not kept
  assert.equal('skills' in liveMessage(newTurn(0)), false);
});

const record = {
  version: 1,
  model: 'qwen3:8b',
  mode: 'developer',
  think: false,
  options: { temperature: 0.7, num_ctx: 8192 },
  contextLimit: 8192,
  system: { text: 'CORE\n\n## Skill list', chars: 19, parts: [{ label: 'CORE.md', chars: 4 }], note: null },
  messages: [
    { id: 'u1', role: 'user', chars: 12, same: true },
    { id: 'a1', role: 'assistant', skipped: 'it has no text' },
    { id: 'u2', role: 'user', chars: 340, same: false, ownChars: 20, sentHead: 'Attached file a.txt', attachments: [
      { id: 'f', name: 'a.txt', kind: 'text', chars: 320, head: 'hello', truncated: false },
      { id: 'i', name: 'p.png', kind: 'image', sent: 'the image itself' },
    ], images: 1 },
  ],
  rounds: [
    { toolsOffered: ['load_skill', 'read_file'], extraMessages: 0, toolCalls: [{ name: 'read_file', args: { path: 'a.js' } }],
      results: [{ tool: 'read_file', lookupId: 'L1', status: 'done', chars: 100, head: 'const' }], ms: 850, firstTokenMs: 300, finish: 'completed' },
    { toolsOffered: [], extraMessages: 2, toolCalls: [], results: [], ms: 2400, finish: 'completed' },
  ],
  totalMs: 3300,
};

test('"What was sent": summary, messages, rounds', () => {
  const v = sentView(record);
  assert.deepEqual(v.summary[0], ['Model', 'qwen3:8b']);
  assert.match(summaryRows(record).find(([k]) => k === 'Requests')[1], /^2 /);
  assert.deepEqual(optionsLines(record.options), ['temperature 0.7', 'context 8,192']);
  assert.equal(v.system.parts[0], 'CORE.md: 4 characters');
  assert.equal(v.messages[0].line, 'Sent as written · 12 characters');
  assert.equal(v.messages[1].sent, false);
  assert.match(v.messages[2].line, /Sent with changes · 340 characters \(your text: 20 characters\)/);
  assert.equal(v.messages[2].files.length, 2);
  assert.equal(v.messages[2].files[0].head, 'hello');
  assert.equal(v.rounds[0].title, 'Request 1 of 2');
  assert.match(v.rounds[0].lines[0], /load_skill, read_file/);
  assert.equal(v.rounds[0].calls[0].args, '{"path":"a.js"}');
  assert.equal(v.rounds[0].results[0].lookupId, 'L1');
  assert.match(v.rounds[1].lines[0], /No tools offered/);
  assert.match(v.rounds[1].lines[1], /2 messages/);
  assert.equal(v.trimmed, null);
  assert.equal(sentView(undefined), null);
  assert.equal(msText(850), '850 ms');
  assert.equal(msText(2400), '2.4 s');
  assert.equal(charsText(1), '1 character');
});

test('"What was sent": trimmed records and refusals', () => {
  const v = sentView({ ...record, trimmed: 'Trimmed to fit: file starts left out.', messagesLeftOut: 3, system: { ...record.system, textTrimmed: true } });
  assert.match(v.trimmed, /Trimmed/);
  assert.equal(v.messagesLeftOut, 3);
  assert.equal(v.system.partial, true);
  const r = roundView({ toolsOffered: ['read_file'], toolCalls: [], results: [
    { tool: 'read_file', limit: 'not run', status: 'not run', chars: 10 },
    { tool: 'load_skill', skill: 'x', status: 'refused', chars: 5 },
  ] }, 0, 1);
  assert.equal(r.title, 'The request');
  assert.match(r.results[0].line, /not run \(limit\)/);
  assert.match(r.results[1].line, /^Skill x: refused/);
  assert.equal(messageView({ role: 'user', chars: 1, same: true, note: 'its reasoning is not sent again' }, 0).details[0], 'Its reasoning is not sent again.');
});

test('the new page modules never build HTML from text', () => {
  const dir = fileURLToPath(new URL('../js/', import.meta.url));
  const files = ['dom.js', 'chat/toolchips.js', 'chat/sentview.js', 'chat/devbar.js', 'settings/ui.js', 'settings/skillstab.js', 'settings/devtab.js'];
  for (const f of files) {
    const src = readFileSync(`${dir}${f}`, 'utf8');
    for (const bad of ['innerHTML', 'outerHTML', 'insertAdjacentHTML', 'document.write', 'createContextualFragment', "setAttribute('style'", '.style.']) {
      assert.equal(src.includes(bad), false, `${f} uses ${bad}`);
    }
  }
});

test('the request inspector links harness verification to its command record', () => {
  const command = { id: 'check-1', program: 'cargo', args: ['test', '--offline'], exitCode: 1 };
  const records = [
    { kind: 'test', project: 'project', lookupId: 'check-1', result: { head: 'One test failed.' } },
    { kind: 'test', project: 'other', summary: 'No supported project test entry point was found.' },
    { kind: 'review', summary: 'Review the checkpointed diff.' },
  ];
  const view = sentView({ rounds: [{}], commands: [command], agent: { verification: records } });
  assert.deepEqual(view.verification, [
    { title: 'Project test · project', lookupId: 'check-1', summary: 'One test failed.', command },
    { title: 'Project test · other', lookupId: null, summary: records[1].summary, command: null },
    { title: 'Diff review', lookupId: null, summary: records[2].summary, command: null },
  ]);
  assert.deepEqual(sentView({ rounds: [{}] }).verification, []);
});

test('What was sent tells a refused, a failed and a delivered request apart', () => {
  const destination = 'http://remote.test';
  const row = (req) => summaryRows({ destination, ...req })[1];
  // Rust's record: refused or stopped before sending, tried with no answer, answered.
  assert.deepEqual(row({ delivery: 'notSent', requestAttempted: false }), ['Would have gone to', `${destination} · not sent`]);
  assert.deepEqual(row({ delivery: 'unconfirmed', requestAttempted: true }),
    ['Tried to send to', `${destination} · no answer came, so it may not have arrived`]);
  assert.deepEqual(row({ delivery: 'answered', requestAttempted: true }), ['Sent to', destination]);
  // Older records: an attempt is not proof of delivery unless Ollama's counts came back.
  assert.equal(row({ requestAttempted: false })[0], 'Would have gone to');
  assert.equal(row({ requestAttempted: true, rounds: [{}] })[0], 'Tried to send to');
  assert.match(row({ requestAttempted: true, rounds: [{}] })[1], /doesn’t say whether it arrived/);
  assert.deepEqual(row({ requestAttempted: true, rounds: [{ promptTokens: 10 }] }), ['Sent to', destination]);
  // Final review F8: no evidence either way is not "sent"; an answered finish is evidence.
  assert.equal(row({})[0], 'Tried to send to');
  assert.deepEqual(row({ rounds: [{ finish: 'completed' }] }), ['Sent to', destination]);
  // Two attempts in one round reached Ollama (a "busy" answer, then the reply).
  const requests = summaryRows({ delivery: 'answered', rounds: [{ answeredAttempts: 2 }] }).find(([k]) => k === 'Requests');
  assert.equal(requests[1], '1 (no tools used) · Ollama answered 2');
  const plain = summaryRows({ delivery: 'answered', rounds: [{ answeredAttempts: 1 }] }).find(([k]) => k === 'Requests');
  assert.equal(plain[1], '1 (no tools used)');
});

test('What was sent says what you chose for messages written for another computer', () => {
  const row = (historyChoice, delivery = 'answered') => summaryRows({ destination: 'http://remote.test', historyChoice, delivery })
    .find(([k]) => k === 'Earlier messages');
  assert.equal(row(undefined), undefined);
  assert.match(row({ choice: 'fresh', withheld: 4 })[1], /^4 not sent: .*Start fresh/);
  assert.match(row({ choice: 'include', withheld: 0 })[1], /^Sent, as you chose/);
  // Never "Sent" for a request that was refused or never answered.
  assert.equal(row({ choice: 'include', withheld: 0 }, 'notSent')[1], 'Included, as you chose, but this request was not sent');
  assert.match(row({ choice: 'include', withheld: 0 }, 'unconfirmed')[1], /may not have arrived$/);
});

// Review follow-up: every "sent" word in the inspector comes from the one Delivery state, so a
// request that was not sent, or got no answer, never also reads "Sent as written".
const PLANS = {
  all: {},
  included: { historyChoice: { choice: 'include', through: 'q0', origin: 'http://remote.test', withheld: 0 } },
  withheld: {
    historyChoice: { choice: 'fresh', through: 'a0', origin: 'http://remote.test', withheld: 2 },
    lead: [
      { role: 'user', skipped: 'it was for another computer, and you chose to start fresh on this one' },
      { role: 'assistant', skipped: 'it was for another computer, and you chose to start fresh on this one' },
    ],
  },
  // Refused at the history question: nothing was chosen and nothing went.
  asked: { delivery: 'notSent', requestAttempted: false },
};
const DELIVERIES = {
  notSent: { delivery: 'notSent', requestAttempted: false },
  unconfirmed: { delivery: 'unconfirmed', requestAttempted: true },
  answered: { delivery: 'answered', requestAttempted: true },
};

function inspectorRecord(delivery, plan) {
  const { lead = [], ...planFields } = PLANS[plan];
  return {
    model: 'qwen3:8b',
    destination: 'http://remote.test',
    ...DELIVERIES[delivery],
    ...planFields,
    messages: [
      ...lead,
      { role: 'user', chars: 12, same: true },
      { role: 'assistant', chars: 30, same: true, note: 'its reasoning is not sent again' },
      { role: 'user', chars: 340, ownChars: 20, sentHead: '[file]', images: 1, attachments: [
        { name: 'gone.txt', sent: 'a note that the file is no longer on this PC' },
        { name: 'p.png', kind: 'image', sent: 'the image itself' },
      ] },
    ],
    summaries: [{ firstIndex: 0, lastIndex: 1, count: 2, chars: 4, text: 'gist' }],
    rounds: [{ extraMessages: 2, finish: 'stopped', delivery: PLANS[plan].delivery ?? DELIVERIES[delivery].delivery,
      retries: [{ attempt: 1, error: 'Ollama is busy (HTTP 503)', waitedMs: 1000 }] }],
  };
}

/** Every line the inspector shows for a record, as text. */
function inspectorText(req) {
  const v = sentView(req);
  return [
    ...v.summary.flat(),
    ...v.messages.flatMap((m) => [m.line, ...m.details, ...m.files.map((f) => f.line)]),
    ...v.rounds.flatMap((r) => [...r.lines, ...r.retries, r.finish]),
    ...v.summaries.map((x) => x.line),
    `x ${v.sentWords.past} first`, `Message as ${v.sentWords.past}`,
  ];
}

// "Sent" as a claim, with the negations ("not sent", "is not sent again") taken out first.
const claimsSent = (line) => /\bsent\b|went through/i.test(line.replace(/\bnot sent\b/gi, ''));

test('What was sent never says "sent" for a request that was not sent or got no answer', () => {
  for (const plan of Object.keys(PLANS)) {
    for (const delivery of Object.keys(DELIVERIES)) {
      const req = inspectorRecord(delivery, plan);
      const state = deliveryOf(req);
      const lines = inspectorText(req);
      const where = `${delivery} × ${plan}`;
      if (state === 'answered') {
        assert.ok(lines.includes('Sent as written · 12 characters'), where);
        assert.ok(lines.some((l) => l.startsWith('Sent with changes')), where);
        assert.ok(!lines.some((l) => /would have gone|may not have arrived/i.test(l)), where);
      } else {
        assert.deepEqual(lines.filter(claimsSent), [], where);
        assert.ok(lines.includes('Included as written · 12 characters'), where);
        assert.ok(lines.some((l) => /not sent|may not have arrived/.test(l)), `${where}: the overview says how far it got`);
      }
      // Messages left out read "Not sent" whatever happened to the request.
      if (plan === 'withheld') {
        const v = sentView(req);
        assert.match(v.messages[0].line, /^Not sent: it was for another computer/, where);
        assert.match(v.summary.find(([k]) => k === 'Earlier messages')[1], /^2 not sent: .*Start fresh/, where);
      }
      if (plan === 'included') {
        const row = sentView(req).summary.find(([k]) => k === 'Earlier messages')[1];
        assert.equal(row.startsWith('Sent'), state === 'answered', where);
      }
      if (plan === 'all' || plan === 'asked') {
        assert.equal(sentView(req).summary.find(([k]) => k === 'Earlier messages'), undefined, where);
      }
    }
  }
});

test('What was sent reads old records without a delivery the same careful way', () => {
  const base = { model: 'm', messages: [{ role: 'user', chars: 3, same: true }] };
  const line = (req) => sentView({ ...base, ...req }).messages[0].line;
  // Final review F8: a record that says nothing about delivery and has no counts back is not
  // claimed as sent; counts back from Ollama prove it arrived.
  assert.equal(deliveryOf({}), 'unknown');
  assert.equal(line({}), 'Included as written · 3 characters');
  assert.equal(line({ rounds: [{ promptTokens: 9 }] }), 'Sent as written · 3 characters');
  assert.equal(line({ requestAttempted: false, destination: 'http://r.test' }), 'Included as written · 3 characters');
  // Tried, with no count back: it doesn't say whether it arrived, so it doesn't say "Sent".
  const unknown = { requestAttempted: true, destination: 'http://r.test', rounds: [{}] };
  assert.equal(deliveryOf(unknown), 'unknown');
  assert.equal(line(unknown), 'Included as written · 3 characters');
  assert.deepEqual(inspectorText({ ...base, ...unknown }).filter(claimsSent), []);
  assert.equal(line({ ...unknown, rounds: [{ promptTokens: 9 }] }), 'Sent as written · 3 characters');
  // A request for this PC keeps its Delivery state per round only, and says it in the overview.
  const local = { rounds: [{ delivery: 'notSent', finish: 'failed' }] };
  assert.equal(deliveryOf(local), 'notSent');
  assert.equal(line(local), 'Included as written · 3 characters');
  assert.deepEqual(sentView({ ...base, ...local }).summary[1], ['Delivery', 'Not sent']);
  assert.equal(deliveryOf({ rounds: [{ delivery: 'notSent' }, { delivery: 'answered' }] }), 'answered');
  assert.equal(sentView({ ...base, rounds: [{ delivery: 'answered' }] }).summary.some(([k]) => k === 'Delivery'), false);
  // The list rebuilt for a compact record follows the same state.
  assert.equal(rebuiltMessages({ messages: base.messages }, 'unconfirmed').messages[0].line, 'Included as written · 3 characters');
  assert.equal(rebuiltMessages({ messages: base.messages }).messages[0].line, 'Sent as written · 3 characters');
  // Rust's reason for a summarised message is not doubled.
  assert.equal(messageView({ role: 'user', skipped: 'not sent: the summary of messages 1–2 was sent instead' }, 0).line,
    'Not sent: the summary of messages 1–2 was sent instead.');
});

test('F8: each request round is labelled by its own delivery, not the reply’s best', () => {
  // Round 1 answered and asked for a lookup; round 2, carrying its result, was refused.
  const req = { model: 'm', delivery: 'answered', destination: 'http://r.test', rounds: [
    { delivery: 'answered', toolsOffered: ['read_file'], promptTokens: 5 },
    { delivery: 'notSent', extraMessages: 2, toolsOffered: [] },
  ] };
  const v = sentView(req);
  assert.equal(v.delivery, 'answered');
  assert.ok(v.rounds[1].lines.includes('Also included: 2 messages from earlier lookups in this reply.'), v.rounds[1].lines.join('|'));
  assert.ok(!v.rounds[1].lines.some(claimsSent));
  // Tried with no answer reads the same careful way; an answered later round says "sent".
  assert.ok(sentView({ ...req, rounds: [req.rounds[0], { ...req.rounds[1], delivery: 'unconfirmed' }] })
    .rounds[1].lines.includes('Also included: 2 messages from earlier lookups in this reply.'));
  assert.ok(sentView({ ...req, rounds: [req.rounds[0], { ...req.rounds[1], delivery: 'answered' }] })
    .rounds[1].lines.includes('Also sent: 2 messages from earlier lookups in this reply.'));
  // Older records without a per-round state: only a round with counts back is "sent".
  assert.equal(roundDeliveryOf({}, 'answered', 1), 'answered');
  assert.equal(roundDeliveryOf({ outputTokens: 3 }, 'answered', 2), 'answered');
  assert.equal(roundDeliveryOf({}, 'answered', 2), 'unknown');
  assert.equal(roundDeliveryOf({ outputTokens: 3 }, 'notSent', 2), 'notSent');
  const legacy = sentView({ model: 'm', requestAttempted: true, rounds: [{ promptTokens: 5 }, { extraMessages: 1 }] });
  assert.ok(legacy.rounds[1].lines.includes('Also included: 1 message from earlier lookups in this reply.'));
});

test('What was sent shows the connected peer and its IP at approval when it changed', () => {
  const round = roundView({ peerIp: '192.0.2.5', approvedPeerIp: '192.0.2.4' }, 0, 1);
  assert.deepEqual(round.cameBackCounts[0], ['Connected IP', '192.0.2.5 (was 192.0.2.4 at approval)']);
});

test('the trust-again card after another computer changed a project names host access and Undo limits', () => {
  // Trust ends before the remote step runs, so the code only may have changed.
  assert.match(CHANGED_TRUST_NOTE, /another computer may have changed files/);
  assert.match(CHANGED_APPROVAL_NOTE, /may have changed files/);
  assert.match(CHANGED_TRUST_NOTE, /on this PC with your account’s access/);
  assert.match(CHANGED_TRUST_NOTE, /cannot reverse what a program does/);
  assert.match(commandAccessText(), /network/);
});

test('a command ask says what changed since: trusted, a saved approval, or nothing', () => {
  const trust = { canTrustProject: true };
  assert.equal(commandAskText({ ...trust, changedSince: 'trusted' }).title, 'Trust this project again?');
  // Never trusted, only a saved approval: no "since you trusted it".
  const allowedTrust = commandAskText({ ...trust, changedSince: 'allowed' });
  assert.equal(allowedTrust.title, 'Trust this project to run its tests, builds and code checks?');
  assert.equal(allowedTrust.note, CHANGED_APPROVAL_NOTE);
  // Manual: the plain ask gets the reason and the Undo warning too.
  const manual = commandAskText({ changedSince: 'allowed' });
  assert.equal(manual.title, 'Allow this command again?');
  assert.match(manual.note, /since you allowed this command/);
  assert.match(manual.note, /cannot reverse what a program does/);
  assert.doesNotMatch(manual.note, /trusted/);
  assert.equal(commandAskText({ changedSince: 'trusted' }).note, CHANGED_TRUST_NOTE);
  assert.deepEqual(commandAskText({}), { title: 'Allow this command?', note: null });
  assert.equal(commandAskText(trust).note, null);
});

test('H9: a project never trusted or allowed still hears that another computer may have changed the workspace', () => {
  const trust = commandAskText({ canTrustProject: true, changedSince: 'changed' });
  assert.equal(trust.title, 'Trust this project to run its tests, builds and code checks?');
  assert.equal(trust.note, CHANGED_FOLDER_NOTE);
  const plain = commandAskText({ changedSince: 'changed' });
  assert.equal(plain.title, 'Allow this command?');
  assert.match(plain.note, /may have changed files in your workspace/);
  assert.match(plain.note, /cannot reverse what a program does/);
  assert.doesNotMatch(plain.note, /trusted|allowed this command/);
});
