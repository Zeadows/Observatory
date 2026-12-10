// H1: Settings › Generation, "Tool use (Developer mode)": the model-family tool profile picked
// from Ollama's metadata, and this model's overrides (profile, tools on/off, thinking during
// lookups, lookups per reply), each with a dot when changed and one reset for all of them.
// Rules: settings/toolprofilefmt.js. Saved through `settings_save_model` (`tools`).

import { el, setText } from '../dom.js';
import { toast } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';
import { card, row, toggle, button } from './ui.js';
import {
  THINKING_CHOICES, toolOverrides, lookupLimit, effectiveProfile, profileSummary, budgetValue,
} from './toolprofilefmt.js';

/**
 * Builds the card in `parent`. `model()` is the model the Generation tab shows, `details()` its
 * details (or null). Returns { sync() }, called whenever either or the settings change.
 */
export function buildToolProfileCard(parent, settings, { model, details }) {
  const c = card(parent, 'Tool use (Developer mode)',
    'How this model works with the read-only file tools. Chosen from what Ollama reports about the model; '
    + 'change any of it for this model. Changes apply from your next message.');
  const summary = el('p', 'set-help');
  c.append(summary);

  const profileRow = row(c, 'Profile', '');
  const profileSelect = el('select', 'set-select');
  profileSelect.setAttribute('aria-label', 'Tool profile for this model');
  profileRow.control.append(profileSelect);

  const toolsRow = row(c, 'Use tools', 'Off: Developer mode answers this model’s replies without looking at files.');
  const toolsToggle = toggle('Use tools', (on, input) => save({ calling: on ? null : 'off' }, () => { input.checked = !on; }));
  toolsRow.control.append(toolsToggle.el);

  const thinkRow = row(c, 'Thinking during lookups',
    'First step only: the model plans, then looks things up without thinking (faster). The Thinking switch above still turns thinking on everywhere.');
  const thinkSelect = el('select', 'set-select');
  thinkSelect.setAttribute('aria-label', 'Thinking during lookups');
  for (const [id, label] of THINKING_CHOICES) thinkSelect.append(new Option(label, id));
  thinkRow.control.append(thinkSelect);

  const budgetRow = row(c, 'Lookups per reply', '');
  budgetRow.row.classList.add('set-row-field');
  const budgetInput = document.createElement('input');
  budgetInput.type = 'number';
  budgetInput.className = 'set-number num';
  budgetInput.min = '1';
  budgetInput.max = '50';
  budgetInput.step = '1';
  budgetInput.setAttribute('aria-label', 'Lookups per reply for this model');
  budgetRow.control.append(budgetInput);

  const bar = el('div', 'set-bar');
  const hint = el('span', 'set-help', 'A dot marks what you have changed for this model.');
  const resetBtn = button('Reset tool use');
  bar.append(hint, resetBtn);
  c.append(bar);

  let saving = false;
  let shownFor = null;

  async function save(tools, undo = () => {}) {
    const name = model();
    if (!name || saving) return;
    saving = true;
    sync();
    try {
      await settings.saveModel({ model: name, tools });
    } catch (err) {
      undo();
      toast(errorText(err), { kind: 'error' });
    }
    saving = false;
    sync();
  }

  profileSelect.addEventListener('change', () => {
    const v = profileSelect.value;
    save({ profile: v === 'auto' ? null : v });
  });
  thinkSelect.addEventListener('change', () => {
    const p = current();
    const v = thinkSelect.value;
    // Back to the profile's own choice stores nothing.
    save({ thinking: p && v === p.family.thinking && !p.changed.profile ? null : v });
  });
  budgetInput.addEventListener('change', () => {
    const n = budgetValue(budgetInput.value);
    if (n === null) {
      toast('Use a whole number from 1 to 50.', { kind: 'error' });
      sync();
      return;
    }
    const p = current();
    save({ budget: p && n === p.family.budget ? null : n });
  });
  budgetInput.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') budgetInput.blur();
  });
  resetBtn.addEventListener('click', () => save(null));

  function current() {
    const name = model();
    return name ? effectiveProfile(details(), toolOverrides(settings.current, name), lookupLimit(settings.current)) : null;
  }

  function sync() {
    const name = model();
    const p = current();
    const ready = Boolean(p && settings.current) && !saving;
    setText(summary, profileSummary(p));
    const families = details()?.toolProfiles?.families ?? [];
    const key = `${name}\n${families.map((f) => f.id).join(',')}\n${p?.auto.id ?? ''}`;
    if (shownFor !== key) {
      shownFor = key;
      const auto = p ? `Automatic (${p.auto.label})` : 'Automatic';
      profileSelect.replaceChildren(new Option(auto, 'auto'), ...families.map((f) => new Option(f.label, f.id)));
    }
    profileSelect.value = p?.changed.profile ? p.family.id : 'auto';
    setText(profileRow.help, p ? p.family.description : '');
    toolsToggle.input.checked = Boolean(p && p.nativeTools && p.calling === 'native');
    thinkSelect.value = p?.thinking ?? 'off';
    if (document.activeElement !== budgetInput) budgetInput.value = p ? String(p.budget) : '';
    setText(budgetRow.help, p
      ? `This profile’s default is ${p.family.budget}. Settings › Developer’s limit (${lookupLimit(settings.current)}) still applies.`
      : '');
    profileSelect.disabled = !ready;
    toolsToggle.input.disabled = !ready || !p.nativeTools;
    const usable = ready && p.nativeTools && p.calling === 'native';
    thinkSelect.disabled = !usable || !p.canThink;
    budgetInput.disabled = !usable;
    for (const [r, k] of [[profileRow, 'profile'], [toolsRow, 'calling'], [thinkRow, 'thinking'], [budgetRow, 'budget']]) {
      r.row.classList.toggle('changed', Boolean(p?.changed[k]));
    }
    thinkRow.row.classList.toggle('is-off', Boolean(p && !p.canThink));
    resetBtn.disabled = !ready || !Object.values(p.changed).some(Boolean);
  }

  sync();
  return { sync };
}
