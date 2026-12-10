// The chat's permission indicator and profile picker (S2b), in the message box (S12a; it was in the chat header). The indicator
// is always visible: it names what the chat on screen may do (Chat Only, Coding…) and opens
// the picker, which lists every profile with a plain description; profiles that need something
// Observatory doesn't have yet are greyed out with the reason.
//
// The page only asks: Rust decides. Choosing a broader profile shows a native confirmation in
// Rust first; choosing a narrower one applies at once. A change made while a reply is being
// written applies from its next tool call. Nothing a model, a file or a web page produces can
// reach these commands.
//
// Live-view rule: built once; `render()` only rewrites what changed.

import {
  profileList, chatProfile, profileIcon, indicatorText, pickerWhere, isRaise, confirmNote,
  settingsForChat,
} from './permfmt.js';
import { previewShell, toolIcon } from './toolchips.js';
import { toast } from './dialog.js';
import { errorText } from './chatfmt.js';
import { el, setText, setHidden } from '../dom.js';

/**
 * Starts the indicator. `ctx`: { settings, headTools, busy() → a reply is being written,
 * onChange() → the permission state changed }. Returns { setChat(id), refresh(), state(),
 * chatSettings(), adopt(state) }.
 */
export function startPermissions({ settings, headTools, busy, onChange }) {
  const api = settings.api;
  let chatId = null;
  let perm = null;
  let token = 0;
  let saving = false;

  const chip = el('button', 'perm-chip');
  chip.type = 'button';
  chip.setAttribute('aria-haspopup', 'dialog');
  const icon = el('span', 'perm-icon');
  const label = el('span', 'perm-label');
  chip.append(icon, label);
  headTools.append(chip); // S12a: after the attach button, in the message box
  chip.addEventListener('click', openPicker);
  let iconKey = null;

  function render() {
    const p = chatProfile(perm);
    if (iconKey !== p.id) {
      iconKey = p.id;
      icon.replaceChildren(toolIcon(profileIcon(p.id)));
      chip.dataset.profile = p.id;
    }
    const { label: text, title } = indicatorText(perm);
    setText(label, text);
    chip.title = title;
    chip.setAttribute('aria-label', `Permissions: ${title}`);
    chip.disabled = saving;
  }

  /** Takes a state from a permission command (and its settings, for the rest of the page). */
  function adopt(next, { settingsToo = true } = {}) {
    if (!next || typeof next !== 'object') return;
    const same = JSON.stringify(next.chat) === JSON.stringify(perm?.chat)
      && JSON.stringify(next.workspace) === JSON.stringify(perm?.workspace)
      && next.askFirst === perm?.askFirst;
    perm = next;
    render();
    if (settingsToo && next.settings) settings.adopt(next.settings);
    if (!same) onChange?.();
  }

  async function refresh() {
    const mine = ++token;
    try {
      const next = await api.permissions(chatId);
      if (mine === token) adopt(next, { settingsToo: false });
    } catch {
      // Kept as it was; the engine in Rust decides every call either way.
    }
  }

  function setChat(id) {
    if (id === chatId && perm) return;
    chatId = id;
    refresh();
  }

  function openPicker() {
    const { dlg, body, close } = previewShell('What this chat may do', pickerWhere(perm), { className: 'perm-dialog' });
    const list = el('div', 'perm-options');
    list.setAttribute('role', 'radiogroup');
    list.setAttribute('aria-label', 'Profile');
    const status = el('p', 'set-note');
    status.setAttribute('role', 'status');
    status.hidden = true;
    const say = (text, kind = 'info') => {
      setHidden(status, !text);
      if (!text) return;
      setText(status, text);
      status.className = `set-note set-note-${kind}`;
    };
    const current = chatProfile(perm);
    const options = profileList(perm).map((p) => {
      const b = el('button', 'perm-option');
      b.type = 'button';
      b.setAttribute('role', 'radio');
      b.setAttribute('aria-checked', String(p.id === current.id));
      b.disabled = p.available !== true;
      const text = el('span', 'perm-option-text');
      text.append(el('strong', null, p.label), el('span', 'perm-option-summary', p.summary || ''));
      if (p.available !== true && p.reason) text.append(el('span', 'perm-option-reason', p.reason));
      else if (p.id !== current.id && isRaise(current, p)) text.append(el('span', 'perm-option-reason', 'Gives the model more access: you’ll be asked to confirm.'));
      b.append(toolIcon(profileIcon(p.id)), text);
      b.addEventListener('click', () => choose(p));
      return b;
    });
    list.append(...options);
    const note = confirmNote(perm);
    const foot = el('p', 'set-help', 'Changing the profile while a reply is being written applies from its next lookup. Lowering it also ends this chat’s “Allow for this chat” answers.');
    body.append(list, status, foot);
    if (note) say(note, 'warn');

    async function choose(p) {
      if (saving || p.available !== true) return;
      if (p.id === chatProfile(perm).id) {
        dlg.close();
        return;
      }
      saving = true;
      render();
      for (const o of options) o.disabled = true;
      say(isRaise(chatProfile(perm), p) ? 'Waiting for your confirmation…' : 'Saving…');
      try {
        adopt(await api.permissionSetProfile(chatId, p.id, 'chat'));
        if (busy()) toast('The reply being written follows the new profile from its next lookup.');
        saving = false;
        render();
        dlg.close();
        return;
      } catch (err) {
        say(errorText(err), 'error');
      }
      saving = false;
      render();
      const list2 = profileList(perm);
      options.forEach((o, i) => { o.disabled = list2[i]?.available !== true; });
    }

    dlg.showModal();
    (options.find((o) => o.getAttribute('aria-checked') === 'true') ?? close).focus();
  }

  render();
  refresh();
  // Settings changed (here or on the Settings page): folders, "Ask before each lookup", the
  // default profile. Only re-read; adopting settings here would call this again.
  settings.onChange(() => refresh());
  return {
    setChat,
    refresh,
    adopt,
    state: () => perm,
    /** The settings as the Developer wording should read them for the chat on screen. */
    chatSettings: () => settingsForChat(settings.current, perm),
  };
}
