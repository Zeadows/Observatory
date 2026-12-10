// Settings › Developer › "Approving changes" (H2): how the Coding profiles' changes to files are
// approved. Ask before each edit (the default), Ask once per task, or Allow in the workspace
// folders. Moving, deleting and replacing a whole existing file are always asked, whatever this
// says. Saved as Observatory's own `editApproval` key, checked in Rust.
//
// It goes through the permission engine (`permission_set_edit_approval`): asking more applies
// at once; asking less is a raise, so Rust shows a native confirmation first (and refuses it
// while that window isn't available).

import { card, row, note, showNote } from './ui.js';
import { resetLine } from './resetrow.js';
import { toast } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';
import { FALLBACK_EDIT_APPROVALS, isEditRaise } from '../chat/permfmt.js';
import { el } from '../dom.js';

const DEFAULT = 'askEach';

/** Adds the card to the Developer panel. Returns { sync, focus }. */
export function buildEditCard(panel, settings) {
  const box = card(panel, 'Approving changes',
    'In the Coding profiles the model can create, edit, move and delete files inside your workspace folders. '
    + 'Every change is shown with its diff, a checkpoint is kept, and you can undo it from the reply.');
  const r = row(box, 'Edit approval',
    'When a change waits for you. Moving, deleting and replacing a whole existing file always ask, whatever you choose here. '
    + 'Asking less asks you to confirm.');
  r.row.dataset.setting = 'edit-approval';
  const select = el('select', 'set-select');
  select.setAttribute('aria-label', 'Edit approval');
  for (const a of FALLBACK_EDIT_APPROVALS) {
    const o = el('option', null, a.label);
    o.value = a.id;
    o.title = a.summary;
    select.append(o);
  }
  const summary = el('div', 'set-help');
  const problem = note(box);
  let saving = false;

  const current = () => {
    const v = settings.current?.editApproval;
    return FALLBACK_EDIT_APPROVALS.some((a) => a.id === v) ? v : DEFAULT;
  };

  async function setApproval(id) {
    if (saving || id === current()) {
      sync();
      return;
    }
    const raise = isEditRaise(current(), id);
    saving = true;
    sync();
    showNote(problem, raise ? 'Waiting for your confirmation…' : null);
    try {
      const state = await settings.api.permissionSetEditApproval(id, null);
      showNote(problem, null);
      settings.adopt(state?.settings);
    } catch (err) {
      showNote(problem, errorText(err), 'warn');
      toast(errorText(err), { kind: 'error' });
    }
    saving = false;
    sync();
  }

  select.addEventListener('change', () => setApproval(select.value));
  const reset = resetLine('Edit approval', 'Ask before each edit', () => setApproval(DEFAULT));
  r.text.append(summary, reset.el);
  r.control.append(select);

  function sync() {
    const s = settings.current;
    const id = current();
    if (select.value !== id) select.value = id;
    select.disabled = !s || saving;
    const info = FALLBACK_EDIT_APPROVALS.find((a) => a.id === id);
    if (summary.textContent !== info.summary) summary.textContent = info.summary;
    reset.sync(id === DEFAULT);
    r.row.classList.toggle('changed', id !== DEFAULT);
  }
  sync();
  return { sync, focus: () => select.focus() };
}
