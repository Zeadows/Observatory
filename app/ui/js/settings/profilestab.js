// S12b: Settings › Profiles. Whole-app presets: the built-in Standard, Beginner, Coder, Writer
// and Low power, and the owner's own (saved from the current settings, renamed, deleted,
// exported and imported as files). Before a profile is applied the page shows what it changes
// (the Rust core works the list out); applying it can be undone in one step.
//
// Never weaker: a profile holds only the theme, "Show reasoning", the interface and appearance
// choices and custom colours. Permissions, Developer mode and its folders, lookups, the model,
// custom instructions, Local AI and updates are not part of profiles at all (the core refuses
// them in a saved or imported profile), so a profile can't raise anything.

import { el, setText, setHidden } from '../dom.js';
import { button, card, note, showNote } from './ui.js';
import { changeLines, profileFromSettings, freeName } from './appearancefmt.js';
import { toast, confirmDialog, promptDialog } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';
import { announce } from '../announce.js';

/**
 * Builds the tab in `panel`. Returns { sync, actions, preview(key) } where `key` is
 * "builtin:<id>" or "saved:<name>".
 */
export function buildProfilesTab(panel, settings, { openTab = () => {} } = {}) {
  const api = settings.api;
  const current = () => settings.current;
  let builtIn = [];
  let undo = null; // { name, undo } of the last profile applied

  const main = card(panel, 'Profiles',
    'A profile changes many settings at once: the theme, text, layout, the message box and custom colours. You see what changes before anything is applied, and you can undo it. Profiles never change permissions, Developer mode or its folders, the model or your custom instructions.');
  main.id = 'profiles-card';

  const undoBar = el('div', 'profile-undo');
  undoBar.setAttribute('role', 'status');
  const undoText = el('span', 'profile-undo-text');
  const undoBtn = button('Undo', 'btn btn-small');
  undoBar.append(undoText, undoBtn);
  undoBar.hidden = true;
  main.append(undoBar);
  undoBtn.addEventListener('click', async () => {
    if (!undo) return;
    undoBtn.disabled = true;
    try {
      await settings.save(undo.undo);
      toast(`Undone: your settings are as they were before “${undo.name}”.`);
      undo = null;
      setHidden(undoBar, true);
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
    } finally {
      undoBtn.disabled = false;
    }
  });

  const builtHead = el('h4', 'set-subhead', 'Built in');
  const builtList = el('ul', 'profile-list');
  builtList.setAttribute('aria-label', 'Built-in profiles');
  const yoursHead = el('h4', 'set-subhead', 'Yours');
  const yoursList = el('ul', 'profile-list');
  yoursList.setAttribute('aria-label', 'Your profiles');
  const yoursEmpty = el('p', 'set-help', 'None yet. Save your current settings as a profile, or import one.');
  const bar = el('div', 'set-buttons');
  const saveBtn = button('Save current settings as a profile…');
  const importBtn = button('Import a profile…');
  bar.append(saveBtn, importBtn);
  const listNote = note(main);
  main.append(builtHead, builtList, yoursHead, yoursList, yoursEmpty, bar);
  main.append(listNote);

  const saved = () => current()?.appearance?.profiles ?? [];
  const items = new Map(); // key -> { li, previewBox, ref, name, applyBtn }

  async function showPreview(key, { focusApply = false } = {}) {
    const item = items.get(key);
    if (!item) return;
    for (const [k, other] of items) if (k !== key) setHidden(other.previewBox, true);
    const box = item.previewBox;
    box.replaceChildren(el('p', 'set-help', 'Working out what would change…'));
    setHidden(box, false);
    let plan;
    try {
      plan = await api.profilePreview(item.ref);
    } catch (err) {
      box.replaceChildren(el('p', 'set-note set-note-error', errorText(err)));
      return;
    }
    const lines = changeLines(plan.changes);
    const title = el('p', 'profile-diff-title', lines.length
      ? `Applying “${item.name}” changes ${lines.length === 1 ? 'one setting' : `${lines.length} settings`}:`
      : `Nothing would change: your settings already match “${item.name}”.`);
    const list = el('ul', 'profile-diff');
    list.append(...lines.map((l) => el('li', '', l)));
    const parts = [title];
    if (lines.length) parts.push(list);
    if (plan.tip) parts.push(el('p', 'set-note set-note-info', `Tip: ${plan.tip}`));
    const actions = el('div', 'set-buttons');
    const apply = button(`Apply “${item.name}”`, 'btn btn-primary');
    apply.disabled = !lines.length;
    const cancel = button('Cancel');
    cancel.addEventListener('click', () => {
      setHidden(box, true);
      item.previewBtn.focus();
    });
    apply.addEventListener('click', async () => {
      apply.disabled = true;
      try {
        const r = await api.profileApply(item.ref);
        settings.adopt(r.settings);
        undo = { name: item.name, undo: r.undo };
        setText(undoText, `Applied “${item.name}” (${changeLines(r.changes).length} changes).`);
        setHidden(undoBar, false);
        setHidden(box, true);
        undoBtn.focus();
        announce(`Applied the profile ${item.name}. Undo puts your settings back.`);
      } catch (err) {
        apply.disabled = false;
        box.append(el('p', 'set-note set-note-error', errorText(err)));
      }
    });
    actions.append(apply, cancel);
    parts.push(actions);
    box.replaceChildren(...parts);
    if (focusApply && !apply.disabled) apply.focus();
    else if (focusApply) cancel.focus();
  }

  function profileItem(key, { name, description, tip }, ref, extra = []) {
    const li = el('li', 'profile-item');
    const head = el('div', 'profile-head');
    const text = el('div', 'profile-text');
    text.append(el('span', 'profile-name', name));
    if (description) text.append(el('span', 'set-help', description));
    const previewBtn = button('Preview and apply…', 'btn btn-small');
    previewBtn.setAttribute('aria-label', `Preview and apply the profile ${name}`);
    previewBtn.addEventListener('click', () => showPreview(key, { focusApply: true }));
    const actions = el('div', 'profile-actions');
    actions.append(previewBtn, ...extra);
    head.append(text, actions);
    const previewBox = el('div', 'profile-preview');
    previewBox.setAttribute('role', 'region');
    previewBox.setAttribute('aria-label', `What ${name} changes`);
    previewBox.hidden = true;
    li.append(head, previewBox);
    items.set(key, { li, previewBox, ref, name, previewBtn, tip });
    return li;
  }

  function renderBuiltIn() {
    builtList.replaceChildren(...builtIn.map((p) => profileItem(`builtin:${p.id}`, p, { builtIn: p.id })));
  }

  let savedKey = '';
  function renderSaved() {
    const list = saved();
    const key = JSON.stringify(list);
    if (key === savedKey) return;
    savedKey = key;
    for (const k of [...items.keys()]) if (k.startsWith('saved:')) items.delete(k);
    setHidden(yoursEmpty, list.length > 0);
    yoursList.replaceChildren(...list.map((p) => {
      const exp = button('Export…', 'btn btn-small');
      exp.setAttribute('aria-label', `Export the profile ${p.name} as a file`);
      exp.addEventListener('click', async () => {
        try {
          const r = await api.appearanceExport('profile', p);
          if (!r?.cancelled) showNote(listNote, `Saved ${r.name} in ${r.folder}.`, 'info');
        } catch (err) {
          showNote(listNote, errorText(err), 'error');
        }
      });
      const ren = button('Rename…', 'btn btn-small');
      ren.setAttribute('aria-label', `Rename the profile ${p.name}`);
      ren.addEventListener('click', async () => {
        const next = (await promptDialog({ title: 'Rename the profile', label: 'Profile name', value: p.name, confirmLabel: 'Rename', maxLength: 60 }))?.trim();
        if (!next || next === p.name) return;
        save(saved().map((x) => (x.name === p.name ? { ...x, name: next } : x)), `Renamed to “${next}”.`);
      });
      const del = button('Delete…', 'btn btn-small');
      del.setAttribute('aria-label', `Delete the profile ${p.name}`);
      del.addEventListener('click', async () => {
        if (!(await confirmDialog({ title: `Delete the profile “${p.name}”?`, message: 'Only the saved profile goes; your current settings stay as they are.', confirmLabel: 'Delete', danger: true }))) return;
        save(saved().filter((x) => x.name !== p.name), `Deleted the profile “${p.name}”.`);
      });
      return profileItem(`saved:${p.name}`, p, p, [exp, ren, del]);
    }));
  }

  async function save(profiles, done) {
    try {
      await settings.save({ appearance: { profiles } });
      if (done) toast(done);
      return true;
    } catch (err) {
      toast(errorText(err), { kind: 'error' });
      return false;
    }
  }

  saveBtn.addEventListener('click', async () => {
    const name = (await promptDialog({
      title: 'Save as a profile', label: 'Profile name', confirmLabel: 'Save', maxLength: 60,
      value: freeName('My profile', [...saved().map((p) => p.name), ...builtIn.map((p) => p.name)]),
    }))?.trim();
    if (!name) return;
    if (saved().some((p) => p.name.toLowerCase() === name.toLowerCase())
      && !(await confirmDialog({ title: 'Replace the profile?', message: `A profile called “${name}” exists. Replace it with your current settings?`, confirmLabel: 'Replace' }))) return;
    const profile = { name, description: 'Saved from my settings', settings: profileFromSettings(current()) };
    save([...saved().filter((p) => p.name.toLowerCase() !== name.toLowerCase()), profile], `Saved the profile “${name}”.`);
  });

  importBtn.addEventListener('click', async () => {
    showNote(listNote, null);
    let got;
    try {
      got = await api.appearanceImport('profile');
    } catch (err) {
      showNote(listNote, errorText(err), 'error');
      return;
    }
    if (!got || got.cancelled) return;
    const name = freeName(got.item.name, [...saved().map((p) => p.name), ...builtIn.map((p) => p.name)]);
    if (await save([...saved(), { ...got.item, name }], `Imported the profile “${name}”. Preview it to see what it changes.`)) {
      renderSaved();
      showPreview(`saved:${name}`, { focusApply: true });
    }
  });

  api.appearanceProfiles().then((r) => {
    builtIn = Array.isArray(r?.builtIn) ? r.builtIn : [];
    renderBuiltIn();
  }).catch((err) => showNote(listNote, `The built-in profiles could not be read. ${errorText(err)}`, 'error'));

  function sync() {
    renderSaved();
    saveBtn.disabled = !current();
    importBtn.disabled = !current();
  }
  sync();

  const ids = ['standard', 'beginner', 'coder', 'writer', 'low-power'];
  const names = { standard: 'Standard', beginner: 'Beginner', coder: 'Coder', writer: 'Writer', 'low-power': 'Low power' };
  const actions = [
    { id: 'settings:profiles', label: 'Settings: profiles', hint: 'Switch many settings at once, save your own',
      route: 'settings', run: () => openTab('profiles', () => saveBtn.focus()) },
    ...ids.map((id) => ({
      id: `profile:${id}`, label: `Profile: ${names[id]}`, hint: 'See what it changes, then apply it (undo is one click)',
      route: 'settings', run: () => openTab('profiles', () => showPreview(`builtin:${id}`, { focusApply: true })),
    })),
  ];
  return {
    sync,
    actions,
    preview: showPreview,
  };
}
