// Settings › Developer › "Saved permissions" (S2b): the "Always for this folder" answers the
// owner gave on ask cards, saved in settings.json (`permissionRules`). Each can be removed, or
// all at once (the default is none). Removing an ask or deny rule can widen what the model
// may do, so Rust asks for confirmation. Removal applies to the next call, even mid-reply.
//
// Live-view rule: built once; `sync()` rebuilds the list only when the rules change.

import { el, setText, setHidden } from '../dom.js';
import { button, card, note, showNote } from './ui.js';
import { ruleList, ruleText, ruleKey } from '../chat/permfmt.js';
import { confirmDialog, toast } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';

/** Adds the card to the Developer panel. Returns { sync, refresh, focus }. */
export function buildPermRulesCard(panel, settings) {
  const box = card(panel, 'Saved permissions',
    'Rules for workspace lookups. Always-allow rules apply to this PC’s Ollama. Ask and deny rules also protect remote chats.');
  const list = el('ul', 'folder-list perm-rules');
  list.setAttribute('aria-label', 'Saved permissions');
  const empty = el('p', 'set-help', 'None saved. Choose “Always for this folder” on a lookup’s ask card to add one.');
  const bar = el('div', 'set-bar');
  const count = el('span', 'set-help num');
  const resetAll = button('Reset all', 'btn btn-small');
  resetAll.title = 'Remove every saved permission (back to the default: none)';
  bar.append(count, resetAll);
  box.append(list, empty, bar);
  const problem = note(box);
  let perm = null;
  let token = 0;
  let key = null;
  let busy = false;

  async function run(call) {
    if (busy) return;
    busy = true;
    sync();
    try {
      const next = await call();
      perm = next ?? perm;
      showNote(problem, null);
      settings.adopt(next?.settings);
    } catch (err) {
      showNote(problem, errorText(err), 'error');
      toast(errorText(err), { kind: 'error' });
    }
    busy = false;
    sync();
  }

  resetAll.addEventListener('click', async () => {
    // Removing an ask or deny rule gets Rust's native confirmation, so it is not asked twice.
    if (ruleList(perm).some((r) => r.effect !== 'allow')) {
      run(() => settings.api.permissionRulesReset(null));
      return;
    }
    const ok = await confirmDialog({
      title: 'Remove every saved permission?',
      message: 'This clears your saved always-allow rules. Lookups go back to what each chat’s profile and “Ask before each lookup” say.',
      confirmLabel: 'Reset all',
    });
    if (ok) run(() => settings.api.permissionRulesReset(null));
  });

  function item(rule) {
    const t = ruleText(rule);
    const li = el('li', 'folder-item');
    li.title = t.title;
    const text = el('span', 'perm-rule-text');
    text.append(el('span', 'perm-rule-head', t.head), el('span', 'set-path', t.where));
    const rm = button('Remove', 'btn btn-small');
    rm.setAttribute('aria-label', `Remove: ${t.title}`);
    rm.addEventListener('click', () => run(() => settings.api.permissionRuleRemove(rule, null)));
    li.append(text, rm);
    return li;
  }

  function sync() {
    const rules = ruleList(perm);
    const k = rules.map(ruleKey).join('\n');
    if (k !== key) {
      key = k;
      list.replaceChildren(...rules.map(item));
    }
    setHidden(list, !rules.length);
    setHidden(empty, rules.length > 0 || !perm);
    setText(count, perm ? `${rules.length} saved` : 'Loading…');
    resetAll.disabled = busy || !rules.length;
    for (const b of list.querySelectorAll('button')) b.disabled = busy;
  }

  async function refresh() {
    const mine = ++token;
    try {
      const next = await settings.api.permissions(null);
      if (mine === token) {
        perm = next;
        sync();
      }
    } catch (err) {
      if (mine === token) showNote(problem, `Couldn’t read the saved permissions. ${errorText(err)}`, 'error');
    }
  }

  sync();
  refresh();
  return { sync: refresh, refresh, focus: () => (list.querySelector('button') ?? resetAll).focus() };
}
