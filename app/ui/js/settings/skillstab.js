// Settings › Skills, ported from LOCAL's public/js/settings/skills.js: the master switch, what
// skills cost per message, CORE.md (view, edit, restore the original), every skill by group
// with its switch, view, edit and delete, a "reset switches" button showing the default,
// problems found in the skills folder and recent activity.
//
// Live-view rule: the tab is built once. A reload rewrites text and switch states in place;
// the skill list is rebuilt only when the set of skills or groups changes.

import { el, setText, setHidden } from '../dom.js';
import { button, card, row, toggle, note, showNote, resetButton } from './ui.js';
import {
  groupSkills, skillsNotes, switchesChanged, auditLine, checkSkillForm, skillCountText, coreCountText,
  formatTokens, MAX_SKILL_CHARS, MAX_CORE_CHARS,
} from '../chat/toolfmt.js';
import { previewShell } from '../chat/toolchips.js';
import { toast, confirmDialog } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';

const AUDIT_SHOWN = 30;

function textView(title, subtitle, text) {
  const { dlg, body, close } = previewShell(title, subtitle);
  const pre = el('pre', 'preview-text', text);
  pre.tabIndex = 0;
  body.append(pre);
  dlg.showModal();
  close.focus();
}

/** A form dialog: fields above, a size line, an error line and Cancel / Save. */
function formDialog(title, sub) {
  const dlg = el('dialog', 'dialog form-dialog');
  const form = el('form', 'dialog-box');
  form.method = 'dialog';
  form.noValidate = true;
  form.append(el('h2', null, title));
  if (sub) form.append(el('p', 'dialog-message', sub));
  const fields = el('div', 'form-fields');
  const count = el('p', 'set-help num form-count');
  const error = el('p', 'set-note set-note-error');
  error.hidden = true;
  error.setAttribute('role', 'alert');
  const actions = el('div', 'dialog-actions');
  const cancel = button('Cancel');
  const ok = el('button', 'btn btn-primary', 'Save');
  ok.type = 'submit';
  actions.append(cancel, ok);
  form.append(fields, count, error, actions);
  dlg.append(form);
  cancel.addEventListener('click', () => dlg.close());
  dlg.addEventListener('close', () => dlg.remove());
  document.body.append(dlg);
  return { dlg, form, fields, count, error, ok };
}

function field(parent, label, control, help) {
  const f = el('label', 'dialog-field');
  f.append(el('span', null, label), control);
  if (help) f.append(el('span', 'set-help', help));
  parent.append(f);
  return control;
}

function input(value, maxLength) {
  const i = document.createElement('input');
  i.type = 'text';
  i.value = value ?? '';
  i.maxLength = maxLength;
  i.spellcheck = false;
  return i;
}

function textarea(value, maxLength, rows) {
  const t = el('textarea', 'set-textarea mono');
  t.value = value ?? '';
  t.maxLength = maxLength;
  t.rows = rows;
  t.spellcheck = true;
  return t;
}

/**
 * Builds the tab in `panel`. `settings` is the shared store. Returns
 * { sync(settings), refresh(), focusSwitch(), addSkill() }.
 */
export function buildSkillsTab(panel, settings) {
  const api = settings.api;
  let data = null; // skills_list
  let audit = [];
  let loading = false;
  let loadError = null;
  let saving = false;

  // ---- skills on/off and cost -------------------------------------------------------------
  const top = card(panel, 'Skills',
    'Short guides, written by you or Observatory, that the model can read when one fits. Skills are guidance only: they never give the model tools, files or permissions.');
  const masterRow = row(top, 'Use skills', 'Off: nothing about skills is sent, and /name does nothing special.');
  const master = toggle('Use skills', (on, el2) => change({ enabled: on }, el2, !on));
  masterRow.control.append(master.el);
  const costNote = note(top);
  const howNote = note(top);
  const problemNote = note(top);
  const resetBar = el('div', 'set-bar');
  const resetHelp = el('span', 'set-help', 'Default: skills on, and every skill and group on.');
  const resetBtn = resetButton('Reset switches', async () => {
    const ok = await confirmDialog({
      title: 'Reset the skill switches?',
      message: 'Skills, every group and every skill are switched back on. No skill files change.',
      confirmLabel: 'Reset switches',
    });
    if (ok) change({ reset: true }, null, null, 'Skill switches reset: everything is on.');
  });
  resetBar.append(resetHelp, resetBtn.el);
  top.append(resetBar);

  // ---- CORE.md ----------------------------------------------------------------------------
  const coreCard = card(panel, 'CORE.md',
    'Your standing rules, sent first with every message while skills are on. Keep it short: every word is sent every time.');
  const coreRow = row(coreCard, 'Size', '');
  const coreView = button('View', 'btn btn-small');
  const coreEdit = button('Edit', 'btn btn-small');
  const coreRestore = button('Restore the original', 'btn btn-small');
  coreRow.control.classList.add('set-buttons');
  coreRow.control.append(coreView, coreEdit, coreRestore);
  coreView.addEventListener('click', () => textView('CORE.md', 'Sent first with every message while skills are on.', data?.core?.text ?? ''));
  coreEdit.addEventListener('click', () => editCore(data?.core?.text ?? ''));
  coreRestore.addEventListener('click', async () => {
    const ok = await confirmDialog({
      title: 'Restore the original CORE.md?',
      message: 'Your CORE.md is replaced with the one Observatory started with. Skills are not touched.',
      confirmLabel: 'Restore',
    });
    if (!ok) return;
    try {
      await api.skillsCore({ text: data?.defaults?.core ?? '' });
      toast('CORE.md restored.');
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
    reload();
  });

  // ---- the skills ---------------------------------------------------------------------------
  const listCard = card(panel, 'Your skills',
    'Switch a skill or a whole group off to stop it being listed or loaded. Start a message with /name to use one yourself.');
  const listBar = el('div', 'set-bar');
  const folderEl = el('span', 'set-help set-path');
  const addBtn = button('Add a skill', 'btn btn-small btn-primary');
  listBar.append(folderEl, addBtn);
  listCard.append(listBar);
  addBtn.addEventListener('click', () => editSkill(null));
  const listStatus = note(listCard);
  const groupsEl = el('div', 'skill-groups');
  listCard.append(groupsEl);
  let listKey = null;
  const groupRows = new Map(); // group → { toggle, help, row }
  const skillRows = new Map(); // name → { toggle, help, row, desc }

  // ---- recent activity ------------------------------------------------------------------
  const auditCard = card(panel, 'Recent activity',
    'Every skill loaded or refused, and every change made here. Kept on this PC; the newest first.');
  const auditList = el('ol', 'audit-list');
  const auditEmpty = el('p', 'set-help', 'Nothing yet.');
  auditCard.append(auditList, auditEmpty);

  function groupRow(g) {
    const r = el('div', 'set-row skill-group-row');
    const text = el('div', 'set-row-text');
    const label = el('div', 'set-label', g.group);
    const help = el('div', 'set-help');
    text.append(label, help);
    const control = el('div', 'set-control');
    const t = toggle(`Group ${g.group}`, (on, i) => change({ group: { name: g.group, on } }, i, !on));
    control.append(t.el);
    r.append(text, control);
    groupRows.set(g.group, { row: r, toggle: t, help });
    return r;
  }

  function skillRow(s) {
    const r = el('div', 'set-row skill-row');
    const text = el('div', 'set-row-text');
    const label = el('div', 'set-label');
    label.append(el('span', 'skill-slash', `/${s.name}`));
    const desc = el('div', 'set-help');
    text.append(label, desc);
    const control = el('div', 'set-control set-buttons');
    const view = button('View', 'btn btn-small');
    const edit = button('Edit', 'btn btn-small');
    const del = button('Delete', 'btn btn-small');
    const t = toggle(`Skill ${s.name}`, (on, i) => change({ skill: { name: s.name, on } }, i, !on));
    view.addEventListener('click', () => {
      const cur = data?.skills?.find((x) => x.name === s.name);
      if (cur) textView(`Skill: ${cur.name}`, `${cur.description} About ${formatTokens(cur.tokens)} tokens. This is exactly the text the model gets.`, cur.text);
    });
    edit.addEventListener('click', () => {
      const cur = data?.skills?.find((x) => x.name === s.name);
      if (cur) editSkill(cur);
    });
    del.addEventListener('click', () => deleteSkill(s.name));
    control.append(view, edit, del, t.el);
    r.append(text, control);
    skillRows.set(s.name, { row: r, toggle: t, desc });
    return r;
  }

  function renderList() {
    const groups = data ? groupSkills(data.skills, data.prefs) : [];
    const key = JSON.stringify(groups.map((g) => [g.group, g.skills.map((s) => s.name)]));
    if (key !== listKey) {
      listKey = key;
      groupRows.clear();
      skillRows.clear();
      const blocks = groups.map((g) => {
        const block = el('div', 'skill-group');
        block.append(groupRow(g));
        const inner = el('div', 'skill-group-skills');
        for (const s of g.skills) inner.append(skillRow(s));
        block.append(inner);
        return block;
      });
      groupsEl.replaceChildren(...blocks);
    }
    const enabled = Boolean(data?.enabled);
    for (const g of groups) {
      const r = groupRows.get(g.group);
      r.toggle.input.checked = g.on;
      r.toggle.input.disabled = saving || !enabled;
      setText(r.help, `${g.skills.length} skill${g.skills.length === 1 ? '' : 's'} · about ${formatTokens(g.tokens)} tokens if all loaded`);
      r.row.classList.toggle('is-off', !g.on || !enabled);
      for (const s of g.skills) {
        const sr = skillRows.get(s.name);
        const off = (data.prefs?.off ?? []).includes(s.name);
        sr.toggle.input.checked = !off;
        sr.toggle.input.disabled = saving || !enabled || !g.on;
        setText(sr.desc, `${s.description} · about ${formatTokens(s.tokens)} tokens`);
        sr.row.classList.toggle('is-off', !s.on);
      }
    }
    setHidden(groupsEl, !groups.length);
    if (!data && loading) showNote(listStatus, 'Reading your skills…');
    else if (loadError) showNote(listStatus, `Couldn't read your skills: ${loadError}`, 'error');
    else if (data && !groups.length) showNote(listStatus, 'No skills yet. Add one, or put SKILL.md files in the folder above.');
    else showNote(listStatus, null);
  }

  function render() {
    const s = settings.current;
    master.input.checked = Boolean(data?.enabled);
    master.input.disabled = !data || saving;
    masterRow.row.classList.toggle('is-off', !data?.enabled);
    if (data) {
      const notes = skillsNotes(data, s?.model);
      showNote(costNote, notes.cost);
      showNote(howNote, data.enabled ? notes.how : null);
      const problems = data.problems ?? [];
      showNote(problemNote, problems.length
        ? `${problems.length} file${problems.length === 1 ? ' was' : 's were'} skipped: ${problems.map((p) => `${p.path} (${p.reason})`).join('; ')}`
        : null, 'warn');
    } else {
      showNote(costNote, null);
      showNote(howNote, null);
      showNote(problemNote, null);
    }
    resetBtn.show(Boolean(data) && switchesChanged(data.prefs));
    resetBtn.el.disabled = saving;
    setText(resetHelp, switchesChanged(data?.prefs)
      ? 'Some switches differ from the default (skills on, every skill and group on).'
      : 'Default: skills on, and every skill and group on. Nothing to reset.');
    // CORE.md
    const core = data?.core;
    setText(coreRow.help, !data ? '…' : core
      ? `${coreCountText(core.text).text}${data.enabled ? '' : ' Not sent while skills are off.'}`
      : 'Empty: nothing extra is sent.');
    coreView.disabled = !core;
    coreEdit.disabled = !data;
    coreRestore.disabled = !data || (core?.text ?? '').trim() === (data?.defaults?.core ?? '').trim();
    coreRestore.title = coreRestore.disabled && data ? 'CORE.md is the original.' : 'Put back the CORE.md Observatory started with';
    setText(folderEl, data?.folder ? `Folder: ${data.folder}` : '');
    addBtn.disabled = !data;
    renderList();
    // Activity
    const shown = audit.slice(0, AUDIT_SHOWN);
    const key = shown.map((e) => `${e.at}|${e.action ?? e.status}|${e.skill ?? ''}`).join('\n');
    if (auditList.dataset.key !== key) {
      auditList.dataset.key = key;
      auditList.replaceChildren(...shown.map((e) => el('li', e.status === 'refused' ? 'is-refused' : null, auditLine(e))));
    }
    setHidden(auditEmpty, shown.length > 0);
  }

  async function reload() {
    if (loading) return;
    loading = true;
    render();
    try {
      const [list, log] = await Promise.all([api.skills(), api.skillsAudit().catch(() => ({ entries: [] }))]);
      data = list;
      audit = Array.isArray(log?.entries) ? log.entries : [];
      loadError = null;
    } catch (err) {
      loadError = errorText(err);
    }
    loading = false;
    render();
  }

  /** Sends one switch change; on failure the switch goes back. */
  async function change(body, input, undoChecked, done) {
    saving = true;
    render();
    try {
      const r = await api.skillsSwitch(body);
      settings.adopt(r?.settings);
      if (done) toast(done);
    } catch (err) {
      if (input) input.checked = undoChecked;
      toast(errorText(err), { kind: 'error' });
    }
    saving = false;
    await reload();
  }

  function editCore(text) {
    const { dlg, form, fields, count, error, ok } = formDialog('Edit CORE.md',
      'Sent first with every message while skills are on. Rules for how the model should work, not facts about you.');
    const area = field(fields, 'CORE.md', textarea(text, MAX_CORE_CHARS, 14));
    const sync = () => {
      const c = coreCountText(area.value);
      setText(count, c.text);
      count.classList.toggle('is-warn', c.warn);
    };
    area.addEventListener('input', sync);
    sync();
    form.addEventListener('submit', async (e) => {
      e.preventDefault();
      ok.disabled = true;
      try {
        await api.skillsCore({ text: area.value });
        dlg.close();
        toast('CORE.md saved. It applies from your next message.');
        reload();
      } catch (err) {
        showNote(error, errorText(err), 'error');
        ok.disabled = false;
      }
    });
    dlg.showModal();
    area.focus();
  }

  function editSkill(skill) {
    const adding = !skill;
    const { dlg, form, fields, count, error, ok } = formDialog(adding ? 'Add a skill' : `Edit /${skill.name}`,
      'A skill is guidance for one kind of task. The model sees its name and "when to use it" in the skill list, and the text only when the skill is loaded.');
    const name = field(fields, 'Name (you type /name to use it)', input(skill?.name, 40), 'Lowercase letters, numbers and dashes.');
    const group = field(fields, 'Group', input(skill?.group ?? 'my-skills', 40), 'Lowercase letters, numbers and dashes. A group can be switched off at once.');
    const desc = field(fields, 'When to use it', input(skill?.description ?? 'Use when ', 300), 'Starts with "Use when". The model reads this to decide.');
    const body = field(fields, 'The skill', textarea(skill?.text ?? '', MAX_SKILL_CHARS, 9));
    const sync = () => {
      const c = skillCountText(body.value);
      setText(count, c.text);
      count.classList.toggle('is-warn', c.warn);
    };
    body.addEventListener('input', sync);
    sync();
    const controls = { name, group, description: desc, body };
    form.addEventListener('submit', async (e) => {
      e.preventDefault();
      const value = { name: name.value.trim(), group: group.value.trim(), description: desc.value.trim(), body: body.value };
      const problem = checkSkillForm(value);
      if (problem) {
        showNote(error, problem.message, 'error');
        controls[problem.field]?.focus();
        return;
      }
      ok.disabled = true;
      try {
        const r = await api.skillsSave({ ...value, ...(adding ? {} : { originalName: skill.name }) });
        dlg.close();
        toast(adding ? `Skill /${r?.skill?.name ?? value.name} added.` : `Skill /${r?.skill?.name ?? value.name} saved.`);
        reload();
      } catch (err) {
        showNote(error, errorText(err), 'error');
        ok.disabled = false;
      }
    });
    dlg.showModal();
    (adding ? name : body).focus();
  }

  async function deleteSkill(name) {
    const ok = await confirmDialog({
      title: `Delete /${name}?`,
      message: 'Its SKILL.md file is deleted from the skills folder. This cannot be undone.',
      confirmLabel: 'Delete',
      danger: true,
    });
    if (!ok) return;
    try {
      await api.skillsDelete({ name, confirm: name });
      toast(`Skill /${name} deleted.`);
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    }
    reload();
  }

  render();
  return {
    sync() { render(); },
    refresh: reload,
    focusSwitch: () => master.input.focus(),
    addSkill: () => editSkill(null),
  };
}
