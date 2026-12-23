// Library › Plug-ins (D20): the local tool servers (MCP) you set up. Adding one stores it
// switched off; Enable shows a native window with everything that would run, and its tools stay
// off until you switch each one on. Which chat uses a plug-in is chosen in the message box.
//
// Live-view rule: a plug-in's card is built once and rewritten in place; it is rebuilt only when
// its set of tools changes.

import { el, setText, setHidden } from '../dom.js';
import {
  button, card, row, toggle, note, showNote, resetButton, formDialog, field, input, textarea,
} from './ui.js';
import {
  KIND_LABEL, SETTING_LABEL, UNVERIFIED, statusView, toolsLine, toolCounts, commandText, changedFileText, unsealedText,
  visible, argsFromText, envFromText, envToText, checkPluginForm,
} from '../chat/pluginfmt.js';
import { toast, confirmDialog } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';
import { previewShell } from '../chat/toolchips.js';

const REFRESH_MS = 5000; // while the page is open: a plug-in starts and stops on its own

function select(label, options) {
  const s = el('select', 'set-select');
  s.setAttribute('aria-label', label);
  s.append(...Object.entries(options).map(([id, text]) => new Option(text, id)));
  return s;
}

/** Builds the section in `panel`. Returns { setActive(on), focusFirst(), add() }. */
export function buildPluginsTab(panel, settings) {
  const { api } = settings;
  let data = null; // the core's plug-in state
  let loadError = null;
  let busy = null; // { id, text } while an action runs
  let token = 0;
  let timer = 0;
  const cards = new Map(); // id → { key, el, sync(server) }
  const problems = new Map(); // id → the last action's error
  const opened = new Set(); // ids whose tool list is open

  const top = card(panel, 'Your plug-ins',
    'Programs on this PC that give the model more tools (MCP servers). A plug-in runs as you and can do anything you can do on this PC; Observatory doesn’t confine it. It is started only for a chat you switch it on in.');
  const rules = el('ul', 'plugin-rules');
  rules.append(
    el('li', null, 'Enabling one shows exactly what runs, and asks again if its program or script changes. Only these files are checked, not the libraries or scripts they load.'),
    el('li', null, 'Every tool starts off, and asks each time once it is on. You decide which may run without asking.'),
    el('li', null, 'After a plug-in’s result, commands and changes in that reply always ask, in every permission mode. So does carrying out a plan written after one. In Bypass they ask as soon as a plug-in is on in the chat.'),
    el('li', null, 'Plug-ins that need a key, token or password can’t be set up in this version. Don’t put one in the arguments or environment: they are stored as plain text, and Observatory only notices the common names.'),
  );
  const bar = el('div', 'set-bar');
  const countEl = el('span', 'set-help');
  const addBtn = button('Add a plug-in', 'btn btn-small btn-primary');
  bar.append(countEl, addBtn);
  const status = note(top);
  const confirmNote = note(top);
  const listEl = el('div', 'plugin-list');
  top.append(rules, bar, status, confirmNote, listEl);
  addBtn.addEventListener('click', () => edit(null));

  const presetCard = card(panel, 'Suggestions',
    'Observatory only fills in the form. You install the program yourself, and nothing is downloaded from here.');
  const presetList = el('div', 'plugin-presets');
  presetCard.append(presetList);
  presetCard.hidden = true;
  let presetKey = null;

  // ---- calls ----------------------------------------------------------------------------------

  function adopt(next) {
    token += 1; // an answer still on its way is older than this one
    data = next;
    loadError = null;
    render();
  }

  async function refresh() {
    const mine = ++token;
    try {
      const next = await api.plugins(null);
      if (mine !== token) return;
      data = next;
      loadError = null;
    } catch (err) {
      if (mine !== token) return;
      loadError = errorText(err);
    }
    render();
  }

  /** Runs one change of plug-in `id`; its error stays on the card. */
  async function act(id, text, run, done = null) {
    if (busy) return false;
    busy = { id, text };
    problems.delete(id);
    render();
    let ok = false;
    try {
      const next = await run();
      busy = null;
      adopt(next);
      if (next?.notice) toast(next.notice, { kind: 'error', timeout: 7000 });
      else if (done) toast(done);
      ok = true;
    } catch (err) {
      busy = null;
      problems.set(id, errorText(err));
      await refresh();
    }
    document.dispatchEvent(new CustomEvent('observatory:plugins'));
    return ok;
  }

  // ---- one tool ---------------------------------------------------------------------------------

  /** The name, description and input exactly as each request carries them. */
  async function showDefinition(id, name, from) {
    from.disabled = true;
    let sent = null;
    try {
      sent = await api.pluginDefinition(id, name);
      problems.delete(id);
    } catch (err) {
      problems.set(id, errorText(err));
    }
    await refresh();
    from.disabled = false;
    if (!sent) return;
    const { dlg, body, close } = previewShell(`Sent to the model about ${visible(name)}`,
      'With every request while the tool is on. All of it is the plug-in’s own text. Characters you couldn’t see are written as \\u{…}.');
    const part = (title, text) => {
      const pre = el('pre', 'preview-text', visible(text, { lines: true }) || 'none');
      pre.tabIndex = 0;
      pre.setAttribute('aria-label', title);
      body.append(el('p', 'preview-note', title), pre);
    };
    part('Name', sent.name);
    part(sent.cutFrom ? `Description (the first part; it is ${sent.cutFrom.toLocaleString('en-GB')} characters long)` : 'Description', sent.description);
    part('Input it takes (JSON schema)', sent.parameters);
    part('SHA-256 of the definition, as the confirmation window shows it', sent.fingerprint);
    dlg.addEventListener('close', () => from.focus());
    dlg.showModal();
    close.focus();
  }

  function toolRow(server, name) {
    const current = () => data?.servers?.find((s) => s.id === server.id) ?? server;
    const r = el('div', 'set-row plugin-tool');
    const text = el('div', 'set-row-text');
    const label = el('div', 'set-label');
    const tag = el('span', 'tag tag-warn');
    label.append(el('span', 'plugin-tool-name', visible(name)), tag);
    const desc = el('div', 'set-help');
    const warn = el('div', 'set-help plugin-tool-warn');
    const all = button('Show everything sent to the model', 'btn btn-link plugin-tool-all');
    all.setAttribute('aria-label', `Show everything sent to the model about ${visible(name)}`);
    all.addEventListener('click', () => showDefinition(server.id, name, all));
    text.append(label, desc, warn, all);
    const control = el('div', 'set-control');
    const kind = select(`What ${name} does`, KIND_LABEL);
    const setting = select(`When ${name} may run`, SETTING_LABEL);
    control.append(kind, setting);
    r.append(text, control);
    let shown = null;
    const change = (what) => act(server.id, 'Saving…', () => api.pluginTool(server.id, name, { ...what, fingerprint: shown?.fingerprint ?? null }));
    kind.addEventListener('change', () => change({ kind: kind.value }));
    setting.addEventListener('change', () => change({ setting: setting.value }));
    return {
      el: r,
      sync(t, locked) {
        shown = t;
        setHidden(tag, !t.changed);
        setText(tag, 'Changed: switched off');
        setText(desc, shown.description || 'The plug-in gives no description.');
        const notes = [];
        if (t.tooBig) notes.push('Its definition is too big or too deeply nested to send, so it can’t be switched on.');
        else if (t.setting !== 'off' && t.kind === 'notSure') notes.push('Say what it does before it may run without asking.');
        if (t.saysChanges && (t.kind === 'read' || t.kind === 'network')) notes.push('The plug-in itself says this changes things, so it is treated as changing files or data.');
        else if (t.saysNetwork && t.kind === 'read') notes.push('The plug-in itself says this reaches other systems, so it is treated as using the network.');
        if (!t.tooBig) notes.push(`About ${t.tokens} tokens in each request while it is on.`);
        setText(warn, notes.join(' '));
        if (!locked) {
          // What is stored, also after a change that was refused.
          if (kind.value !== t.kind) kind.value = t.kind;
          if (setting.value !== t.setting) setting.value = t.setting;
        }
        all.disabled = locked || !current().enabled || t.tooBig;
        all.title = t.tooBig ? 'It is never sent.' : current().enabled ? '' : 'Enable the plug-in first: it says this itself when it runs.';
        kind.disabled = locked;
        setting.disabled = locked || t.tooBig;
        const allow = [...setting.options].find((o) => o.value === 'allow');
        allow.disabled = t.kind === 'notSure';
        r.classList.toggle('is-off', t.setting === 'off');
      },
    };
  }

  // ---- one plug-in ------------------------------------------------------------------------------

  const keyOf = (s) => JSON.stringify([s.id, (s.tools ?? []).map((t) => t.name)]);

  function pluginCard(server) {
    const { id } = server;
    const root = el('section', 'plugin-card');
    root.dataset.id = id;
    const current = () => data?.servers?.find((s) => s.id === id) ?? server;
    const head = el('div', 'plugin-head');
    const title = el('h4', 'plugin-name');
    const tag = el('span', 'tag tag-warn', UNVERIFIED);
    const state = el('span', 'plugin-state');
    state.setAttribute('role', 'status');
    const on = toggle(`Enable ${server.name}`, (want) => {
      act(id, want ? 'Waiting for your confirmation, then starting it…' : 'Switching it off…',
        () => api.pluginAction(id, want ? 'enable' : 'disable'));
    });
    head.append(title, tag, state, on.el);
    const command = el('p', 'set-path plugin-command');
    const changed = note(root);
    const unsealed = note(root);
    const unverified = note(root);
    const failed = note(root);
    const problem = note(root);
    const buttons = el('div', 'set-bar plugin-actions');
    const editBtn = button('Edit', 'btn btn-small');
    const checkBtn = button('Start it now', 'btn btn-small');
    const stopBtn = button('Stop', 'btn btn-small');
    const removeBtn = button('Remove', 'btn btn-small');
    editBtn.addEventListener('click', () => edit(current()));
    checkBtn.addEventListener('click', () => act(id, 'Starting it…', () => api.pluginAction(id, 'check')));
    stopBtn.addEventListener('click', () => act(id, 'Stopping it…', () => api.pluginAction(id, 'stop')));
    removeBtn.addEventListener('click', () => remove(current()));
    buttons.append(checkBtn, stopBtn, editBtn, removeBtn);

    const tools = el('details', 'plugin-tools');
    tools.open = opened.has(id);
    tools.addEventListener('toggle', () => (tools.open ? opened.add(id) : opened.delete(id)));
    const summary = el('summary');
    const toolBar = el('div', 'set-bar');
    const reset = resetButton('Reset tools', async () => {
      const ok = await confirmDialog({
        title: `Reset the tools of ${current().name}?`,
        message: 'Every tool is switched off and marked “Not sure” again.',
        confirmLabel: 'Reset tools',
      });
      if (ok) act(id, 'Resetting…', () => api.pluginAction(id, 'resetTools'), 'Every tool is off again.');
    });
    toolBar.append(el('span', 'set-help', 'Default: every tool off and “Not sure”. A tool marked “Not sure” always asks.'), reset.el);
    const rows = new Map();
    const box = el('div', 'plugin-tool-list');
    for (const t of server.tools ?? []) {
      const r = toolRow(server, t.name);
      rows.set(t.name, r);
      box.append(r.el);
    }
    tools.append(summary, toolBar, box);
    root.append(head, command, changed, unsealed, unverified, failed, problem, tools, buttons);

    return {
      key: keyOf(server),
      el: root,
      sync(s) {
        const mine = busy?.id === id ? busy.text : null;
        const locked = Boolean(busy);
        setText(title, s.name);
        on.input.setAttribute('aria-label', `Enable ${s.name}`);
        const view = mine ? { text: mine, tone: 'muted' } : statusView(s);
        setText(state, view.text);
        state.dataset.tone = view.tone;
        if (!mine) on.input.checked = s.enabled;
        on.input.disabled = locked;
        setText(command, commandText(s));
        setHidden(tag, !s.unverified);
        showNote(changed, changedFileText(s.changedFile), 'warn');
        showNote(unsealed, unsealedText(s), 'warn');
        showNote(unverified, s.unverified ? `${UNVERIFIED}. ${s.unverified}` : null, 'warn');
        showNote(failed, s.status?.state === 'failed' ? s.status.reason || 'It could not be started.' : null, 'error');
        const said = problems.get(id);
        showNote(problem, said && said !== s.status?.reason ? said : null, 'error');
        const n = toolCounts(s);
        setHidden(tools, !n.total && !s.enabled);
        setText(summary, n.changed ? `${toolsLine(s).replace(/\.$/, '')}. ${n.changed} changed.` : toolsLine(s));
        setHidden(toolBar, !n.total);
        reset.show((s.tools ?? []).some((t) => t.setting !== 'off' || t.kind !== 'notSure'));
        reset.el.disabled = locked;
        for (const t of s.tools ?? []) rows.get(t.name)?.sync(t, locked);
        const running = s.status?.state === 'running' || s.status?.state === 'starting';
        setHidden(checkBtn, !s.enabled || running);
        setHidden(stopBtn, !running);
        for (const b of [checkBtn, stopBtn, editBtn, removeBtn]) b.disabled = locked;
      },
    };
  }

  async function remove(server) {
    const ok = await confirmDialog({
      title: `Remove ${server.name}?`,
      message: `It is stopped, and its settings and its own folder (${server.folder}) are deleted. The program itself stays on this PC. This cannot be undone.`,
      confirmLabel: 'Remove',
      danger: true,
    });
    if (!ok) return;
    const done = await act(server.id, 'Removing it…', () => api.pluginAction(server.id, 'remove'), `${server.name} was removed.`);
    if (done) addBtn.focus();
  }

  // ---- the form ---------------------------------------------------------------------------------

  /** `server`: the plug-in to edit, or null. `preset`: fills in a new one. */
  function edit(server, preset = null) {
    const limits = data?.timeout ?? {};
    const { dlg, form, fields, count, error, ok } = formDialog(server ? `Edit ${server.name}` : 'Add a plug-in',
      server ? 'A change to what runs switches the plug-in off until you confirm it again.'
        : 'It is saved switched off. Nothing runs until you enable it.');
    count.remove();
    if (preset) {
      const steps = el('ol', 'plugin-steps');
      const code = (text) => el('code', null, text);
      const one = el('li');
      one.append('Install ', preset.project, ' yourself, for example with ', code(preset.install), '. It is free (', preset.licence, '): ', code(preset.source));
      const two = el('li');
      two.append('Choose its program below: ', code(preset.program), '.');
      const three = el('li', null, `Add ${preset.folder}.`);
      steps.append(one, two, three);
      fields.append(steps);
    }
    const name = field(fields, 'Name', input(server?.name ?? preset?.name, 60));

    /** A file chosen in the system's window: the page can't name one itself. */
    const file = (label, kind, help, value, clearable) => {
      const f = el('div', 'dialog-field');
      const line = el('div', 'plugin-file');
      const path = input(value, 4000);
      path.readOnly = true;
      path.setAttribute('aria-label', label);
      path.placeholder = clearable ? 'None' : 'Nothing chosen yet';
      const choose = button('Choose…', 'btn btn-small');
      choose.setAttribute('aria-label', `Choose: ${label}`);
      line.append(path, choose);
      if (clearable) {
        const clear = button('Clear', 'btn btn-small');
        clear.setAttribute('aria-label', `Clear: ${label}`);
        clear.addEventListener('click', () => { path.value = ''; });
        line.append(clear);
      }
      choose.addEventListener('click', async () => {
        choose.disabled = true;
        try {
          const r = await api.pluginPick(kind);
          if (r?.path) path.value = r.path;
          showNote(error, null);
        } catch (err) {
          showNote(error, errorText(err), 'error');
        }
        choose.disabled = false;
        choose.focus();
      });
      f.append(el('span', null, label), line, el('span', 'set-help', help));
      fields.append(f);
      return { path, choose };
    };
    const program = file('Program', 'program', 'The plug-in itself, or the interpreter that runs it (such as node or python). Its own file, not a command prompt or a batch file. A renamed one isn’t noticed.', server?.path, false);
    const script = file('Script (only for an interpreter)', 'script', 'The file the interpreter runs. It is checked like the program.', server?.script?.path, true);
    const args = field(fields, 'Arguments, one per line', textarea((server?.args ?? []).join('\n'), 20000, 3), 'Passed on exactly as written, without a shell.');
    const folderBtn = button(preset ? `Add ${preset.folder}` : 'Add a folder as an argument', 'btn btn-small plugin-add-folder');
    folderBtn.addEventListener('click', async () => {
      folderBtn.disabled = true;
      try {
        const r = await api.pluginPick('folder');
        if (r?.path) args.value = [...argsFromText(args.value), r.path].join('\n');
      } catch (err) {
        showNote(error, errorText(err), 'error');
      }
      folderBtn.disabled = false;
      folderBtn.focus();
    });
    args.closest('.dialog-field').after(folderBtn);
    const env = field(fields, 'Environment, NAME=value, one per line', textarea(envToText(server?.env), 20000, 2),
      'A plug-in gets an almost empty environment. List only what it needs. No keys, tokens or passwords: this is stored as plain text, and not every secret is noticed.');
    const timeout = field(fields, 'Time limit for one call, in seconds', input(String(server?.timeoutSecs ?? limits.default ?? 20), 3),
      `From ${limits.min ?? 5} to ${limits.max ?? 120}. Default: ${limits.default ?? 20}.`);
    timeout.inputMode = 'numeric';
    for (const t of [args, env]) t.spellcheck = false;
    const controls = { name, path: program.choose, timeoutSecs: timeout };

    form.addEventListener('submit', async (e) => {
      e.preventDefault();
      const parsed = envFromText(env.value);
      if (parsed.error) {
        showNote(error, parsed.error, 'error');
        env.focus();
        return;
      }
      const seconds = /^\d+$/.test(timeout.value.trim()) ? Number(timeout.value.trim()) : NaN;
      const value = { name: name.value.trim(), path: program.path.value, timeoutSecs: seconds };
      const wrong = checkPluginForm(value, limits);
      if (wrong) {
        showNote(error, wrong.message, 'error');
        controls[wrong.field]?.focus();
        return;
      }
      ok.disabled = true;
      try {
        const next = await api.pluginSave({
          ...value,
          ...(server ? { id: server.id } : {}),
          ...(script.path.value ? { script: script.path.value } : {}),
          args: argsFromText(args.value),
          env: parsed.env,
        });
        const off = server?.enabled && !next?.servers?.find((s) => s.id === server.id)?.enabled;
        if (server) problems.delete(server.id);
        dlg.close();
        adopt(next);
        document.dispatchEvent(new CustomEvent('observatory:plugins'));
        toast(!server ? `${value.name} was added. Enable it when you are ready.`
          : off ? `${value.name} was saved and switched off: what it runs changed. Enable it again to confirm.` : `${value.name} was saved.`);
      } catch (err) {
        showNote(error, errorText(err), 'error');
        ok.disabled = false;
      }
    });
    dlg.showModal();
    name.focus();
  }

  // ---- drawing ----------------------------------------------------------------------------------

  function renderPresets() {
    const presets = data?.presets ?? [];
    setHidden(presetCard, !presets.length);
    const key = JSON.stringify(presets);
    if (key === presetKey) return;
    presetKey = key;
    presetList.replaceChildren(...presets.map((p) => {
      const r = row(presetList, p.name, `${p.summary} ${p.project}, ${p.licence} licence.`);
      r.text.append(el('div', 'set-path', p.source));
      if (p.unverified) r.text.append(el('div', 'set-help', `${UNVERIFIED}. ${p.unverified}`));
      const use = button('Set up', 'btn btn-small');
      use.setAttribute('aria-label', `Set up ${p.name}`);
      use.addEventListener('click', () => edit(null, p));
      r.control.append(use);
      return r.row;
    }));
  }

  function render() {
    const servers = data?.servers ?? [];
    if (loadError) showNote(status, `Couldn't read your plug-ins: ${loadError}`, 'error');
    else if (!data) showNote(status, 'Reading your plug-ins…');
    else if (!servers.length) showNote(status, 'No plug-ins yet, and nothing about them is sent to a model. Add one, or start from a suggestion below.');
    else showNote(status, null);
    showNote(confirmNote, data?.confirm?.available === false ? data.confirm.note || 'Enabling a plug-in needs a confirmation window, which isn’t available here.' : null, 'warn');
    const max = data?.maxServers ?? 0;
    const full = max > 0 && servers.length >= max;
    setText(countEl, full ? `${servers.length} of ${max} plug-ins. Remove one to add another.`
      : servers.length ? 'Switch a plug-in on for a chat with the Plug-ins button in the message box.' : '');
    addBtn.disabled = !data || full || Boolean(busy);

    const nodes = servers.map((s) => {
      let c = cards.get(s.id);
      if (!c || c.key !== keyOf(s)) {
        c = pluginCard(s);
        cards.set(s.id, c);
      }
      c.sync(s);
      return c.el;
    });
    for (const id of [...cards.keys()]) if (!servers.some((s) => s.id === id)) cards.delete(id);
    if (nodes.length !== listEl.children.length || nodes.some((n, i) => listEl.children[i] !== n)) listEl.replaceChildren(...nodes);
    renderPresets();
  }

  render();
  return {
    setActive(on) {
      clearInterval(timer);
      if (!on) return;
      refresh();
      timer = setInterval(() => { if (!busy && !document.hidden) refresh(); }, REFRESH_MS);
    },
    focusFirst: () => (listEl.querySelector('input') ?? addBtn).focus(),
    add: () => edit(null),
  };
}
