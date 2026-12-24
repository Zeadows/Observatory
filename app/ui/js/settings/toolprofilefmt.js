// H1: the "Tool use" card's rules (Settings › Generation, per model). Pure functions, so they
// run under `node --test`. The core picks the profile from Ollama's metadata and applies the
// same rules when a reply runs (app/src-tauri/src/dev/model_profiles.rs); this module only
// shows them. `details.toolProfiles` is { auto, nativeTools, canThink, families: [...] }.

import { prefsFor } from './prefs.js';
import { DEFAULT_MAX_LOOKUPS } from '../chat/toolfmt.js';

const isObject = (v) => Boolean(v) && typeof v === 'object' && !Array.isArray(v);

export const MAX_BUDGET = 50;

export const THINKING_CHOICES = [
  ['off', 'Off'],
  ['plan', 'First step only'],
  ['on', 'Every step'],
];

/** The stored overrides for one model ({ profile?, calling?, thinking?, budget? }), or {}. */
export function toolOverrides(settings, model) {
  const t = prefsFor(settings, model).tools;
  return isObject(t) ? t : {};
}

/** Settings › Developer's "Lookups per reply", the ceiling for every model. */
export function lookupLimit(settings) {
  const n = settings?.maxLookups;
  return Number.isInteger(n) && n >= 1 && n <= MAX_BUDGET ? n : DEFAULT_MAX_LOOKUPS;
}

/**
 * What a reply runs with: the family (overridden or automatic), calling, thinking and budget,
 * with the same "ignore anything invalid" rule as the core. `null` without profile data.
 */
export function effectiveProfile(details, overrides, limit) {
  const tp = details?.toolProfiles;
  if (!isObject(tp) || !Array.isArray(tp.families)) return null;
  const byId = (id) => tp.families.find((f) => f && f.id === id) ?? null;
  const auto = byId(tp.auto) ?? tp.families[tp.families.length - 1] ?? null;
  if (!auto) return null;
  const o = isObject(overrides) ? overrides : {};
  const family = byId(o.profile) ?? auto;
  const calling = o.calling === 'off' || o.calling === 'native' ? o.calling : 'native';
  const thinking = THINKING_CHOICES.some(([id]) => id === o.thinking) ? o.thinking : family.thinking;
  const own = Number.isInteger(o.budget) && o.budget >= 1 && o.budget <= MAX_BUDGET ? o.budget : family.budget;
  const budget = Math.min(own, Math.max(1, limit));
  return {
    family,
    auto,
    calling,
    thinking,
    budget,
    capped: own > budget,
    nativeTools: tp.nativeTools === true,
    canThink: tp.canThink === true,
    changed: {
      profile: Boolean(byId(o.profile)),
      calling: o.calling === 'off' || o.calling === 'native',
      thinking: THINKING_CHOICES.some(([id]) => id === o.thinking),
      budget: Number.isInteger(o.budget) && o.budget >= 1 && o.budget <= MAX_BUDGET,
    },
  };
}

/** One line saying what this model does in Developer mode, in plain words. */
export function profileSummary(p) {
  if (!p) return 'Tool use appears when the model’s details have been read.';
  if (!p.nativeTools) return 'This model’s details say it can’t call tools, so Developer mode answers without looking at files.';
  if (p.calling === 'off') return 'Tools are off for this model: Developer mode answers without looking at files.';
  const think = !p.canThink ? 'this model can’t think'
    : p.thinking === 'on' ? 'it thinks on every step'
      : p.thinking === 'plan' ? 'it thinks on its first step only' : 'no thinking';
  const cap = p.capped ? ' (Settings › Developer’s limit)' : '';
  return `${p.family.label} profile: ${think}, up to ${p.budget} lookup${p.budget === 1 ? '' : 's'} per reply${cap}.`;
}

/** Whether a lookup budget typed in the box is usable: a whole number 1 to 50, else null. */
export function budgetValue(text) {
  const n = Number(String(text).trim());
  return Number.isInteger(n) && n >= 1 && n <= MAX_BUDGET ? n : null;
}
