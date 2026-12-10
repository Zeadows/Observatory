// H1: the "Tool use" card's rules (settings/toolprofilefmt.js) and how "What was sent" shows the
// tool profile, corrections and stops (chat/sentfmt.js, chat/permfmt.js).

import test from 'node:test';
import assert from 'node:assert/strict';
import {
  toolOverrides, lookupLimit, effectiveProfile, profileSummary, budgetValue,
} from '../js/settings/toolprofilefmt.js';
import { toolUseRows, roundView } from '../js/chat/sentfmt.js';
import { decisionLine } from '../js/chat/permfmt.js';

const FAMILIES = [
  { id: 'qwen35', label: 'Qwen 3 / 3.5', description: 'Small Qwen models.', thinking: 'plan', budget: 8 },
  { id: 'qwen4', label: 'Qwen 4', description: 'Qwen 4.', thinking: 'off', budget: 10 },
  { id: 'generic', label: 'Other models', description: 'Others.', thinking: 'off', budget: 8 },
];
const details = (over = {}) => ({ toolProfiles: { auto: 'qwen35', nativeTools: true, canThink: true, families: FAMILIES, ...over } });

test('the automatic profile, then overrides, with the Developer limit as the ceiling', () => {
  const p = effectiveProfile(details(), {}, 10);
  assert.equal(p.family.id, 'qwen35');
  assert.equal(p.thinking, 'plan');
  assert.equal(p.budget, 8);
  assert.deepEqual(p.changed, { profile: false, calling: false, thinking: false, budget: false });
  assert.equal(profileSummary(p), 'Qwen 3 / 3.5 profile: it thinks on its first step only, up to 8 lookups per reply.');

  const o = effectiveProfile(details(), { profile: 'qwen4', thinking: 'on', budget: 30 }, 10);
  assert.equal(o.family.id, 'qwen4');
  assert.equal(o.auto.id, 'qwen35');
  assert.equal(o.thinking, 'on');
  assert.equal(o.budget, 10);
  assert.equal(o.capped, true);
  assert.match(profileSummary(o), /up to 10 lookups per reply \(Settings › Developer’s limit\)/);
});

test('a hand-edited file: invalid overrides are ignored as the core ignores them', () => {
  const p = effectiveProfile(details(), { thinking: 'max', budget: 999, calling: 1, profile: 'gpt' }, 50);
  assert.equal(p.thinking, 'plan');
  assert.equal(p.budget, 8);
  assert.equal(p.calling, 'native');
  assert.equal(Object.values(p.changed).some(Boolean), false);
  assert.equal(effectiveProfile({}, {}, 10), null);
  assert.equal(effectiveProfile(null, {}, 10), null);
});

test('tools off, or a model Ollama says cannot call tools, is said plainly', () => {
  assert.match(profileSummary(effectiveProfile(details(), { calling: 'off' }, 10)), /^Tools are off for this model/);
  assert.match(profileSummary(effectiveProfile(details({ nativeTools: false }), {}, 10)), /can’t call tools/);
  assert.match(profileSummary(effectiveProfile(details({ canThink: false }), {}, 10)), /this model can’t think/);
  assert.equal(profileSummary(null), 'Tool use appears when the model’s details have been read.');
});

test('stored overrides, the lookup limit and the budget box', () => {
  const s = { maxLookups: 6, perModel: { a: { tools: { budget: 4 } }, b: { tools: [1] } } };
  assert.deepEqual(toolOverrides(s, 'a'), { budget: 4 });
  assert.deepEqual(toolOverrides(s, 'b'), {});
  assert.deepEqual(toolOverrides(s, 'c'), {});
  assert.equal(lookupLimit(s), 6);
  assert.equal(lookupLimit({ maxLookups: 'ten' }), 20);
  assert.equal(budgetValue(' 12 '), 12);
  for (const bad of ['0', '51', '2.5', 'many', '']) assert.equal(budgetValue(bad), null, bad);
});

test('"What was sent" shows the profile, corrections, stops and each request’s thinking', () => {
  const rows = toolUseRows({
    profile: 'qwen35', thinking: 'plan', budget: 8, overridden: [], lookupsUsed: 3,
    corrections: [{ tool: 'write_file', kind: 'unknown_tool', text: 'No tool named write_file.' }],
    stopped: 'repeats',
  });
  assert.deepEqual(rows, [
    ['Tool profile', 'qwen35 · thinking first step only · 8 lookups per reply'],
    ['Lookups used', '3 of 8'],
    ['Corrections sent', 'write_file: No tool named write_file.'],
    ['Lookups stopped', 'the same lookup was asked for again'],
  ]);
  assert.deepEqual(toolUseRows(undefined), []);
  const r = roundView({
    toolsOffered: ['read_file'], think: false, toolCalls: [{ name: 'write_file', args: {} }],
    results: [{ tool: 'write_file', check: 'unknown_tool', status: 'corrected', chars: 40 }, { tool: 'read_file', status: 'repeat', chars: 10 }],
  }, 1, 2);
  assert.ok(r.lines.includes('Thinking for this request: off.'));
  assert.match(r.results[0].line, /not run: corrected/);
  assert.match(r.results[1].line, /not run: same call as before/);
  assert.match(decisionLine({ tool: 'write_file', decision: 'deny', rule: 'invalidCall' }), /told how to fix it/);
});
