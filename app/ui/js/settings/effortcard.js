import { el } from '../dom.js';
import { card, row, button, resetButton } from './ui.js';
import { toast } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';

const LEVELS = [['low', 'Low'], ['medium', 'Medium'], ['high', 'High']];
const NUMBERS = [
  ['lookups', 'Lookups', 1, 50], ['changes', 'Changes', 1, 40],
  ['commands', 'Commands', 1, 20], ['steps', 'Steps', 1, 50], ['checks', 'Test runs', 0, 2],
];
const THINKING = [
  ['off', 'Off'], ['plan', 'At the start'], ['recover', 'At the start and after a failure'],
  ['review', 'At the start and during review'], ['on', 'Every request for this model'],
];

function select(label, options) {
  const input = el('select', 'set-select');
  input.setAttribute('aria-label', label);
  input.append(...options.map(([value, name]) => new Option(name, value)));
  return input;
}

export function buildEffortCard(parent, settings, { model, details }) {
  const box = card(parent, 'Effort', 'Budgets apply per Coding reply. A chat can choose its own level.');
  const defaultLevel = select('Default effort', LEVELS);
  async function saveDefault(value) {
    try { await settings.save({ effort: value }); }
    catch (err) { toast(errorText(err), { kind: 'error' }); }
    sync();
  }
  const defaultReset = resetButton('Reset', () => saveDefault('medium'));
  row(box, 'Default effort', '').control.append(defaultLevel, defaultReset.el);
  defaultLevel.addEventListener('change', () => saveDefault(defaultLevel.value));
  const level = select('Effort level to inspect', LEVELS);
  level.value = 'medium';
  row(box, 'Inspect or override', 'Overrides apply to this model and level. Developer limits can cap the effective budget.').control.append(level);
  level.addEventListener('change', sync);
  const fields = NUMBERS.map(([key, label, min, max]) => {
    const input = el('input', 'set-number');
    input.type = 'number';
    input.min = String(min);
    input.max = String(max);
    input.step = '1';
    input.setAttribute('aria-label', label);
    row(box, label, '').control.append(input);
    return { key, input, read: () => Number(input.value) };
  });
  for (const [key, label, options] of [
    ['thinking', 'Thinking schedule', THINKING],
    ['review', 'Review the diff', [['false', 'Off'], ['true', 'On']]],
  ]) {
    const input = select(label, options);
    const control = row(box, label, '').control;
    control.append(input);
    fields.push({ key, input, read: () => key === 'review' ? input.value === 'true' : input.value });
  }
  const thinkingReset = button('Use effort schedule', 'btn btn-small');
  const thinkingField = fields.find(({ key }) => key === 'thinking').input;
  thinkingField.after(thinkingReset);
  thinkingReset.addEventListener('click', async () => {
    try { await settings.saveModel({ model: model(), think: null }); }
    catch (err) { toast(errorText(err), { kind: 'error' }); }
    sync();
  });
  const reset = button('Reset this level', 'btn btn-small');
  box.append(reset);
  const stored = () => settings.current?.perModel?.[model()]?.effort ?? {};
  async function save(prefs) {
    if (!model()) return;
    try {
      await settings.saveModel({ model: model(), effortPatch: prefs });
    } catch (err) { toast(errorText(err), { kind: 'error' }); }
    sync();
  }
  for (const { key, input, read } of fields) {
    input.addEventListener('change', () => {
      if (!input.reportValidity() || !input.value) return sync();
      void save({ [level.value]: { [key]: read() } });
    });
  }
  reset.addEventListener('click', () => {
    void save({ [level.value]: null });
  });

  function sync() {
    defaultLevel.value = settings.current?.effort ?? 'medium';
    defaultReset.show(defaultLevel.value !== 'medium', 'Reset default effort to Medium');
    const current = stored()[level.value] ?? {};
    const thinkingChoice = settings.current?.perModel?.[model()]?.think;
    const hasThinkingChoice = typeof thinkingChoice === 'boolean';
    thinkingReset.hidden = !hasThinkingChoice;
    const base = (details()?.effortDefaults ?? []).find((bundle) => bundle.effort === level.value);
    for (const { key, input } of fields) {
      let value = current[key] ?? base?.[key];
      if (key === 'lookups' && value != null) value = Math.min(value, settings.current?.maxLookups ?? 20);
      if (key === 'commands' && value != null) value = Math.min(value, settings.current?.commandLimits?.perReply ?? 20);
      if (key === 'thinking' && hasThinkingChoice) value = thinkingChoice ? 'on' : 'off';
      input.disabled = value == null || !model() || (key === 'thinking' && hasThinkingChoice);
      input.value = value == null ? '' : String(value);
    }
    reset.disabled = !model() || !Object.keys(current).length;
  }
  sync();
  return { sync };
}
