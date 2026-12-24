import { el, setHidden } from '../dom.js';
import { errorText } from '../chat/chatfmt.js';
import { commandAccessText, commandPath } from '../chat/commandsteps.js';
import { isLinux } from '../platform.js';
import { button, card, row, note, showNote, resetButton, toggle } from './ui.js';

const LIMITS = [
  ['seconds', 'Seconds per command', 120, 300],
  ['outputBytes', 'Output bytes per command', 8192, 10240],
  ['perReply', 'Command ceiling per reply', 20, 20],
];

export function buildCommandSettings(panel, settings, saveLimits) {
  const limits = card(panel, 'Command limits');
  const inputs = LIMITS.map(([key, title, initial, max]) => {
    const field = row(limits, title, 'Default ' + initial + ' · range 1–' + max);
    const input = el('input', 'set-number');
    input.type = 'number';
    input.min = '1';
    input.max = String(max);
    input.step = '1';
    input.setAttribute('aria-label', title);
    field.control.append(input);
    input.addEventListener('change', () => {
      if (!input.reportValidity() || !input.value) {
        input.value = String(settings.current?.commandLimits?.[key] ?? initial);
        return;
      }
      const current = settings.current.commandLimits;
      void saveLimits({ commandLimits: { ...current, [key]: Number(input.value) } });
    });
    return { key, input, initial };
  });
  // Only Linux can refuse this, so other systems don't show a switch that does nothing.
  const services = row(limits, 'Block local connections',
    'Off by default. Stops commands from asking a program that is already running, such as Docker or your desktop’s service manager, to change files or use the network for them. Tools that talk to their own helpers this way fail with “Operation not permitted”: Python’s multiprocessing from 3.14, .NET builds, and signing with an agent.');
  const block = toggle('Block local connections', (on) => {
    void saveLimits({ commandLimits: { ...settings.current.commandLimits, blockServices: on } });
  });
  services.control.append(block.el);
  const limitsReset = resetButton('Reset command limits', () => saveLimits({ commandLimits: null }));
  limits.append(limitsReset.el);

  const approvals = card(panel, 'Command allow-list', commandAccessText()
    + ' A rule applies to its project and matches the first arguments. An empty prefix matches any arguments eligible for approval. Shells, inline code, package launchers, and arguments that can change the project or toolchain still ask.');
  const list = el('ul', 'folder-list');
  const empty = el('p', 'set-help', 'No command approvals. Commands ask each time.');
  const actions = el('div', 'set-bar');
  const add = button('Add approval', 'btn btn-small btn-primary');
  const reset = resetButton('Clear command approvals', () => apply([]));
  actions.append(add, reset.el);
  const form = el('form', 'command-rule-form');
  form.hidden = true;
  const project = el('select', 'set-select');
  const executable = el('input', 'set-input');
  executable.required = true;
  executable.placeholder = 'cargo';
  const prefix = el('input', 'set-input');
  prefix.required = true;
  prefix.placeholder = '["test"]';
  for (const [title, input] of [['Project', project], ['Executable name or resolved path', executable], ['Argument prefix (JSON list)', prefix]]) {
    const label = el('label', 'set-label', title);
    label.append(input);
    form.append(label);
  }
  const submit = button('Save approval', 'btn btn-small btn-primary');
  submit.type = 'submit';
  const cancel = button('Cancel', 'btn btn-small');
  form.append(submit, cancel);
  approvals.append(list, empty, actions, form);
  const feedback = note(approvals);
  let editing = -1;
  let expected = [];
  let busy = false;
  let listKey = null;
  let workspaceKey = null;
  let settingsBusy = false;

  function currentRules() {
    return settings.current?.commandRules ?? [];
  }

  function showEditor(index) {
    editing = index;
    expected = currentRules();
    const rule = expected[index];
    if (rule && !Array.from(project.options).some((o) => o.value === rule.project)) {
      const option = el('option', null, commandPath(rule.project));
      option.value = rule.project;
      project.append(option);
    }
    project.value = rule?.project ?? project.options[0]?.value ?? '';
    executable.value = commandPath(rule?.executable);
    prefix.value = rule ? JSON.stringify(rule.argPrefix) : '';
    form.hidden = false;
    showNote(feedback, null);
    executable.focus();
  }

  async function apply(next, previous = currentRules()) {
    if (busy) return;
    busy = true;
    sync();
    showNote(feedback, 'Saving approvals…');
    try {
      settings.adopt(await settings.api.permissionCommandRules(previous, next));
      form.hidden = true;
      showNote(feedback, null);
    } catch (err) {
      showNote(feedback, errorText(err), 'error');
    } finally {
      busy = false;
      sync();
    }
  }

  form.addEventListener('submit', (event) => {
    event.preventDefault();
    if (busy || settingsBusy) return;
    let args;
    try {
      args = JSON.parse(prefix.value);
      if (!Array.isArray(args) || !args.every((arg) => typeof arg === 'string')) throw new Error();
    } catch {
      showNote(feedback, 'Enter a JSON list of arguments, such as ["test"].', 'error');
      return;
    }
    const next = [...expected];
    const rule = { project: project.value, executable: executable.value.trim(), argPrefix: args };
    if (editing < 0) next.push(rule);
    else next.splice(editing, 1, rule);
    void apply(next, expected);
  });
  cancel.addEventListener('click', () => { form.hidden = true; showNote(feedback, null); });
  add.addEventListener('click', () => showEditor(-1));

  function sync(saving = settingsBusy) {
    settingsBusy = saving;
    const current = settings.current;
    const disabled = !current || saving || busy;
    for (const { key, input, initial } of inputs) {
      if (document.activeElement !== input) input.value = String(current?.commandLimits?.[key] ?? initial);
      input.disabled = disabled;
    }
    const blocking = current?.commandLimits?.blockServices === true;
    setHidden(services.row, !isLinux());
    block.input.checked = blocking;
    block.input.disabled = disabled;
    limitsReset.show(blocking || inputs.some(({ key, initial }) => (current?.commandLimits?.[key] ?? initial) !== initial));
    limitsReset.el.disabled = disabled;
    const folders = (current?.allowedFolders ?? []).filter((folder) => !(current?.refusedFolders ?? []).some((r) => r.path === folder));
    const folderSignature = JSON.stringify(folders);
    if (folderSignature !== workspaceKey) {
      workspaceKey = folderSignature;
      const selected = project.value;
      project.replaceChildren(...folders.map((folder) => {
        const option = el('option', null, commandPath(folder));
        option.value = folder;
        return option;
      }));
      if (folders.includes(selected)) project.value = selected;
    }
    const rules = currentRules();
    const signature = JSON.stringify([disabled, rules]);
    if (signature !== listKey) {
      listKey = signature;
      list.replaceChildren(...rules.map((rule, index) => {
        const item = el('li', 'folder-item');
        const label = el('div', 'set-path');
        label.append(el('div', null, commandPath(rule.executable) + ' ' + JSON.stringify(rule.argPrefix)), el('div', 'set-help', commandPath(rule.project)));
        const edit = button('Edit', 'btn btn-small');
        const remove = button('Remove', 'btn btn-small');
        edit.disabled = remove.disabled = disabled;
        edit.addEventListener('click', () => showEditor(index));
        remove.addEventListener('click', () => apply(rules.filter((_, i) => i !== index), rules));
        item.append(label, edit, remove);
        return item;
      }));
    }
    setHidden(empty, rules.length > 0);
    reset.show(rules.length > 0);
    add.disabled = disabled || !folders.length || rules.length >= 40;
    reset.el.disabled = disabled;
    submit.disabled = disabled;
  }

  return { sync };
}
