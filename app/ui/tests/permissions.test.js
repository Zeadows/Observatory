// Run: node --test "app/ui/tests/*.test.js"  (Node built-ins only)
// S2b: the permission engine's page side. The page only shows the engine's state and sends the
// owner's choices; these tests cover the DOM-free words and decisions (permfmt.js) and the
// rules the page modules must keep (no HTML from text, no permission change through
// settings_save, the preview mock and bundle know the new commands and modules).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import {
  FALLBACK_PROFILES, profileList, profileById, chatProfile, grantsRead, settingsForChat, indicatorText,
  pickerWhere, isRaise, confirmNote, askScopeText, askScopeButtons, answeredText, ruleList, ruleText, ruleKey,
  decisionLine, effectiveMode, REMOTE_BYPASS_NOTE,
} from '../js/chat/permfmt.js';
import { devState } from '../js/chat/toolfmt.js';
import { roundView } from '../js/chat/sentfmt.js';

const read = (p) => readFileSync(fileURLToPath(new URL(p, import.meta.url)), 'utf8');

const PROFILES = [
  { id: 'chatOnly', label: 'Chat Only', summary: 'No tools.', grants: [], available: true, reason: null },
  { id: 'chatWeb', label: 'Chat + Web', summary: 'Web.', grants: ['network'], available: false, reason: 'Web access isn’t built yet.' },
  { id: 'coding', label: 'Coding', summary: 'Read files.', grants: ['read'], available: true, reason: null },
  { id: 'codingWeb', label: 'Coding + Web', summary: 'Both.', grants: ['read', 'network'], available: false, reason: 'Web access isn’t built yet.' },
];
const state = (profile, extra = {}) => ({
  profiles: PROFILES, defaultProfile: 'chatOnly', chat: { id: 'c1', profile, source: 'chat', approvals: [] },
  workspace: ['D:\\proj'], askFirst: false, rules: [], confirm: { available: true, note: null }, ...extra,
});

test('profiles: the core’s list, else a fallback where only Chat only can be chosen', () => {
  assert.equal(profileList(null), FALLBACK_PROFILES);
  assert.deepEqual(FALLBACK_PROFILES.filter((p) => p.available).map((p) => p.id), ['chatOnly']);
  assert.equal(profileList({ profiles: [{ id: 1 }, null] }), FALLBACK_PROFILES, 'malformed entries are ignored');
  assert.equal(profileList(state('coding')).length, 4);
  // Unknown or missing: Chat only (the default never grants anything).
  assert.equal(profileById(state('x'), 'nope').id, 'chatOnly');
  assert.equal(chatProfile(null).id, 'chatOnly');
  assert.equal(chatProfile(state('coding')).id, 'coding');
  assert.equal(grantsRead(chatProfile(state('coding'))), true);
  assert.equal(grantsRead(chatProfile(state('chatOnly'))), false);
});

test('raising is any capability the current profile lacks; lowering is never a raise', () => {
  const [chat, web, coding, codingWeb] = PROFILES;
  assert.equal(isRaise(chat, coding), true);
  assert.equal(isRaise(chat, web), true);
  assert.equal(isRaise(coding, codingWeb), true);
  assert.equal(isRaise(coding, chat), false);
  assert.equal(isRaise(codingWeb, coding), false);
  assert.equal(isRaise(coding, coding), false);
  assert.equal(isRaise(web, coding), true, 'sideways (web → files) is a raise too');
});

test('the Developer wording follows the chat’s profile, never the stored mode alone', () => {
  const settings = {
    mode: 'developer',
    developer: { requested: true, active: true, usableFolders: ['D:\\proj'], refusedCount: 0 },
  };
  // A Chat only chat under a Developer default: no bar, no folders.
  const chatOnly = devState(settingsForChat(settings, state('chatOnly')), { tools: true });
  assert.equal(chatOnly.developer, false);
  assert.deepEqual(chatOnly.folders, []);
  // A Coding chat under a Chat default: the core's usable folders.
  const chatDefault = { mode: 'chat', developer: { requested: false, active: false, usableFolders: ['D:\\proj'], refusedCount: 0 } };
  const coding = devState(settingsForChat(chatDefault, state('coding')), { tools: true });
  assert.equal(coding.developer, true);
  assert.equal(coding.active, true);
  assert.deepEqual(coding.folders, ['D:\\proj']);
  // Before the state arrives: Chat only.
  assert.equal(devState(settingsForChat(settings, null), null).developer, false);
  assert.equal(settingsForChat(null, state('coding')), null);
  // The stored settings object is not changed.
  assert.equal(settings.developer.requested, true);
});

test('the indicator names the profile and, for reading, the folders and asking', () => {
  const chat = indicatorText(state('chatOnly'));
  assert.equal(chat.label, 'Chat Only');
  assert.match(chat.title, /^Chat Only: No tools\./);
  assert.doesNotMatch(chat.title, /folder/);
  const coding = indicatorText(state('coding', {
    askFirst: true,
    chat: { id: 'c1', profile: 'coding', approvals: [{ capability: 'read', tool: 'read_file', scope: 'D:\\proj' }] },
  }));
  assert.equal(coding.label, 'Coding');
  assert.match(coding.title, /Can read 1 folder, never change them\./);
  assert.match(coding.title, /Asks before each lookup\./);
  assert.match(coding.title, /1 lookup allowed for this chat\./);
  assert.match(indicatorText(state('coding', { workspace: [] })).title, /No folders yet/);
  assert.match(indicatorText(null).title, /Click to change/);
  assert.match(pickerWhere(state('coding')), /^For this chat/);
  assert.match(pickerWhere({ chat: { id: null } }), /about to start/);
});

test('confirmation unavailable: the core’s note is shown; available: nothing', () => {
  assert.equal(confirmNote(state('coding')), null);
  assert.equal(confirmNote(null), null);
  assert.equal(confirmNote({ confirm: { available: false, note: 'Not in this build.' } }), 'Not in this build.');
  assert.match(confirmNote({ confirm: { available: false } }), /confirmation window/);
});

test('ask card: the scope line and buttons; Always only for one folder', () => {
  assert.equal(askScopeText({ folders: ['D:\\proj'] }), 'In D:\\proj');
  assert.match(askScopeText({ folders: ['D:\\a', 'E:\\b'] }), /^In 2 folders: D:\\a; E:\\b$/);
  assert.equal(askScopeText(null), 'Within your allowed folders.');
  const one = askScopeButtons('read_file', { folders: ['D:\\proj'], canAlways: true });
  assert.deepEqual(one.map((b) => b.scope), ['once', 'chat', 'always']);
  assert.deepEqual(one.map((b) => b.label), ['Allow once', 'Allow for this chat', 'Always for this folder']);
  assert.match(one[2].title, /read file in D:\\proj/);
  assert.match(one[2].title, /confirm/);
  assert.deepEqual(askScopeButtons('search_text', { folders: ['D:\\a', 'E:\\b'], canAlways: false }).map((b) => b.scope), ['once', 'chat']);
  // An old record without a scope (a reply from before S2b): no Always.
  assert.deepEqual(askScopeButtons('read_file', undefined).map((b) => b.scope), ['once', 'chat']);
  assert.match(answeredText('chat'), /for this chat/);
  assert.match(answeredText('always'), /Always/);
  assert.match(answeredText('deny'), /Denied/);
  assert.match(answeredText('once'), /^Allowed/);
});

test('saved rules: newest first, well-formed only, in plain words', () => {
  const rules = ruleList({ rules: [
    { effect: 'allow', capability: 'read', tool: 'read_file', scopeKind: 'folder', scope: 'D:\\a', addedAt: '2026-12-01T00:00:00Z' },
    { effect: 'allow', capability: 'read', tool: 'search_text', scopeKind: 'folder', scope: 'D:\\b', addedAt: '2026-12-09T00:00:00Z' },
    { effect: 'allow' }, null, 'x',
  ] });
  assert.deepEqual(rules.map((r) => r.scope), ['D:\\b', 'D:\\a']);
  const t = ruleText(rules[1]);
  assert.equal(t.head, 'Always allow Read file');
  assert.equal(t.where, 'in D:\\a');
  assert.match(t.title, /Added 2026-12-01\./);
  assert.equal(ruleText({ effect: 'deny', tool: '*', scopeKind: 'host', scope: 'example.com' }).head, 'Never allow every lookup');
  assert.notEqual(ruleKey(rules[0]), ruleKey(rules[1]));
  assert.deepEqual(ruleList(null), []);
});

test('"What was sent" lists each permission decision and why', () => {
  assert.equal(decisionLine({ tool: 'read_file', decision: 'allow', rule: 'profile', profile: 'coding', scope: ['D:\\p'] }),
    'Read file: allowed (the profile allows it; Coding; 1 folder)');
  assert.equal(decisionLine({ tool: 'load_skill', decision: 'allow', rule: 'skill', profile: 'chatOnly', scope: [] }),
    'Load skill: allowed (skills are always allowed; Chat Only)');
  assert.match(decisionLine({ tool: 'read_file', decision: 'deny', rule: 'profile', profile: 'chatOnly' }), /refused \(the chat’s profile doesn’t allow it/);
  assert.match(decisionLine({ tool: 'read_file', decision: 'allow', rule: 'askFirst', answer: 'chat', profile: 'coding' }), /you allowed it for this chat/);
  assert.match(decisionLine({ tool: 'read_file', decision: 'deny', rule: 'askFirst', answer: 'revoked' }), /permission was withdrawn/);
  assert.match(decisionLine({ tool: 'read_file', decision: 'allow', rule: 'savedAllow', timedOut: true }), /took too long/);
  assert.match(decisionLine({ tool: 'run_shell', decision: 'deny', rule: 'unknownTool' }), /^run_shell: refused \(not a tool Observatory has/);
  const r = roundView({ permissions: [{ tool: 'read_file', decision: 'allow', rule: 'profile', profile: 'coding' }] }, 0, 1);
  assert.deepEqual(r.permissions, ['Read file: allowed (the profile allows it; Coding)']);
  assert.deepEqual(roundView({}, 0, 1).permissions, [], 'records from before S2b have none');
});

test('the permission modules never build HTML from text', () => {
  const files = ['../js/chat/permfmt.js', '../js/chat/permpicker.js', '../js/chat/askcard.js', '../js/settings/permrules.js', '../js/settings/askcard.js', '../js/settings/devtab.js'];
  for (const f of files) {
    const src = read(f);
    for (const bad of ['innerHTML', 'outerHTML', 'insertAdjacentHTML', 'document.write', 'createContextualFragment', "setAttribute('style'", '.style.', 'eval(', 'new Function']) {
      assert.equal(src.includes(bad), false, `${f} uses ${bad}`);
    }
  }
});

test('permissions change only through the permission commands, never settings_save', () => {
  // The old Chat / Developer switch saved `mode` through settings_save; Rust now refuses that
  // raise there, and the page uses permission_set_profile (a native confirmation first).
  for (const f of ['../js/chat/devbar.js', '../js/chat/permpicker.js', '../js/settings/devtab.js']) {
    assert.doesNotMatch(read(f), /save\(\{\s*mode\b/, `${f} must not save the mode directly`);
  }
  assert.doesNotMatch(read('../js/settings/askcard.js'), /askBeforeLookup:\s*(v|false|true)/, 'ask goes through permission_set_ask');
  assert.match(read('../js/settings/askcard.js'), /permissionSetAsk\(/);
  assert.match(read('../js/chat/permpicker.js'), /permissionSetProfile\(target, 'coding', 'chat'\)/);
  assert.match(read('../js/settings/devtab.js'), /permissionSetProfile\(null, id, 'default'\)/);
  // The permission mode still uses its dedicated command, with no profile or settings shortcut.
  assert.match(read('../js/chat/permpicker.js'), /permissionSetMode\(target, id\)/);
  assert.match(read('../js/settings/devtab.js'), /permissionSetMode\(null, mode\.value, true\)/);
  const store = read('../js/settings/store.js');
  for (const cmd of ['permissions_get', 'permission_set_profile', 'permission_set_ask', 'permission_rule_remove', 'permission_rules_reset']) {
    assert.match(store, new RegExp(`invoke\\('${cmd}'`), cmd);
  }
  assert.match(read('../js/chat/api.js'), /invoke\('chat_lookup_answer', \{ chatId, lookupId, allow, scope \}\)/);
});

test('the preview knows the new commands and modules', () => {
  const mock = read('../../preview/mock.js');
  for (const cmd of ['permissions_get', 'permission_set_profile', 'permission_set_ask', 'permission_rule_remove', 'permission_rules_reset']) {
    assert.match(mock, new RegExp(`case '${cmd}'`), cmd);
  }
  assert.match(mock, /canAlways: true/);
  const bundle = read('../../preview/bundle.py');
  const order = (m) => bundle.indexOf(`'js/${m}'`);
  for (const m of ['chat/permfmt.js', 'chat/permpicker.js', 'settings/permrules.js']) assert.ok(order(m) > 0, m);
  assert.ok(order('chat/toolfmt.js') < order('chat/permfmt.js'));
  assert.ok(order('chat/permfmt.js') < order('chat/askcard.js'));
  assert.ok(order('chat/permfmt.js') < order('chat/sentfmt.js'));
  assert.ok(order('chat/permpicker.js') < order('chat/devbar.js'));
  assert.ok(order('settings/permrules.js') < order('pages/settings.js'));
});

test('restore check: permission changes are listed, broader ones first and flagged', async () => {
  const { permissionChanges, pendingText } = await import('../js/settings/backupfmt.js');
  const groups = permissionChanges({ permissions: {
    raises: ['Profile for new chats: Chat Only → Coding', 'Workspace folder added: D:\\old'],
    lowers: ['Ask before each lookup: off → on', 7],
  } });
  assert.equal(groups.length, 2);
  assert.equal(groups[0].raise, true);
  assert.match(groups[0].heading, /^2 permission changes would give the model more access/);
  assert.match(groups[0].heading, /current ones are kept/);
  assert.deepEqual(groups[1].items, ['Ask before each lookup: off → on'], 'non-text entries are dropped');
  assert.deepEqual(permissionChanges({}), []);
  assert.deepEqual(permissionChanges({ permissions: { raises: [], lowers: [] } }), []);
  assert.match(pendingText({ createdAt: '2026-12-01T10:00:00Z', files: 3, keepPermissions: true }), /current permission settings are kept/);
  assert.doesNotMatch(pendingText({ createdAt: '2026-12-01T10:00:00Z', files: 3 }), /permission/);
  assert.match(read('../js/settings/backup.js'), /permissionChanges\(r\)/);
});

test('a lookup for another computer offers only what Rust accepts: no Allow for this chat', () => {
  const remote = askScopeButtons('read_file', { kind: 'lookup', folders: ['D:\proj'], canAlways: false, canChat: false, remoteOrigin: 'http://192.168.1.5:11434' });
  assert.deepEqual(remote.map((b) => b.scope), ['once']);
  const local = askScopeButtons('read_file', { kind: 'lookup', folders: ['D:\proj'], canAlways: true, canChat: true });
  assert.deepEqual(local.map((b) => b.scope), ['once', 'chat', 'always']);
});

test('the permission chip shows the mode replies get: Bypass is Manual for another computer', () => {
  const modes = [
    { id: 'manual', label: 'Manual', summary: 'Ask before changes.' },
    { id: 'auto', label: 'Auto', summary: 'Rules decide.' },
    { id: 'bypass', label: 'Bypass permissions', summary: 'Skip prompts.' },
  ];
  const perm = (id) => ({ permissionModes: modes, chat: { permissionMode: id } });
  assert.equal(effectiveMode(perm('bypass'), false).id, 'bypass');
  const remote = effectiveMode(perm('bypass'), true);
  assert.deepEqual([remote.id, remote.label, remote.configured], ['manual', 'Manual', 'bypass']);
  assert.match(remote.summary, new RegExp(REMOTE_BYPASS_NOTE));
  // Other modes are what they say on either computer.
  assert.equal(effectiveMode(perm('auto'), true).id, 'auto');
  assert.equal(effectiveMode(null, true), null);
  // The picker still marks the chat's own setting, and the banner follows the chip.
  const picker = readFileSync(fileURLToPath(new URL('../js/chat/permpicker.js', import.meta.url)), 'utf8');
  assert.match(picker, /set\?\.configured/);
  assert.match(picker, /setHidden\(banner, !isCoding \|\| mode\?\.id !== 'bypass'\)/);
});
