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

import { chatProfile, profileIcon, pickerWhere, settingsForChat } from './permfmt.js';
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
  const banner = el('div', 'bypass-banner', 'Bypass permissions is on. Commands can access outside files and the network.');
  banner.setAttribute('role', 'status');
  headTools.closest('form')?.prepend(banner);
  let iconKey = null;

  function render() {
    const p = chatProfile(perm);
    if (iconKey !== p.id) {
      iconKey = p.id;
      icon.replaceChildren(toolIcon(profileIcon(p.id)));
      chip.dataset.profile = p.id;
    }
    const mode = perm?.permissionModes?.find((entry) => entry.id === perm.chat?.permissionMode);
    const isCoding = p.id === 'coding';
    const text = isCoding ? mode?.label ?? 'Manual' : p.label;
    const title = isCoding ? mode?.summary ?? text : 'Chat Only ? no tools';
    chip.dataset.mode = isCoding ? mode?.id ?? 'manual' : 'chat-only';
    setHidden(banner, !isCoding || mode?.id !== 'bypass');
    setText(label, text);
    chip.title = title;
    chip.setAttribute('aria-label', `Permissions: ${text}. ${title}`);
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

  async function setMode(id, target = chatId) {
    let result = perm;
    if (id === 'chat-only') {
      result = await api.permissionSetProfile(target, 'chatOnly', 'chat');
    } else {
      if (chatProfile(result).id !== 'coding') {
        result = await api.permissionSetProfile(target, 'coding', 'chat');
        if (target === chatId) adopt(result);
      }
      result = await api.permissionSetMode(target, id);
    }
    if (target === chatId) adopt(result);
    return result;
  }

  function openPicker() {
    const target = chatId;
    const { dlg, body, close } = previewShell('Permissions', pickerWhere(perm), { className: 'perm-dialog' });
    const list = el('div', 'perm-options');
    list.setAttribute('role', 'radiogroup');
    list.setAttribute('aria-label', 'Permission mode');
    const status = el('p', 'set-note');
    status.setAttribute('role', 'status');
    status.hidden = true;
    const coding = chip.dataset.mode !== 'chat-only';
    const current = coding && !perm?.chat?.permissionModeOverridden ? 'default' : chip.dataset.mode;
    const modes = [...(perm?.permissionModes ?? []),
      { id: 'default', label: 'Use default', summary: 'Follow the default Coding permission mode in Settings.' },
      { id: 'chat-only', label: 'Chat Only', summary: 'Answer without tools.' },
    ];
    const options = modes.map((mode) => {
      const button = el('button', 'perm-option');
      button.type = 'button';
      button.setAttribute('role', 'radio');
      button.setAttribute('aria-checked', String(mode.id === current));
      if (mode.key) button.setAttribute('aria-keyshortcuts', String(mode.key));
      const text = el('span', 'perm-option-text');
      text.append(el('strong', null, mode.label), el('span', 'perm-option-summary', mode.summary));
      button.append(mode.key ? el('kbd', null, String(mode.key)) : toolIcon(profileIcon('chatOnly')), text);
      button.addEventListener('click', async () => {
        if (saving || target !== chatId) return;
        if (mode.id === current) {
          dlg.close();
          return;
        }
        saving = true;
        render();
        options.forEach((option) => { option.disabled = true; });
        setHidden(status, false);
        setText(status, 'Saving permission mode?');
        try {
          await setMode(mode.id, target);
          if (busy()) toast('The new permissions apply from the next tool call.');
          dlg.close();
        } catch (err) {
          setText(status, errorText(err));
        } finally {
          saving = false;
          render();
          options.forEach((option) => { option.disabled = false; });
        }
      });
      return button;
    });
    dlg.addEventListener('keydown', (event) => {
      const index = modes.findIndex((mode) => String(mode.key) === event.key);
      if (index < 0 || event.altKey || event.ctrlKey || event.metaKey) return;
      event.preventDefault();
      options[index].click();
    });
    list.append(...options);
    body.append(list, status);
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
    setMode,
    refresh,
    adopt,
    state: () => perm,
    /** The settings as the Developer wording should read them for the chat on screen. */
    chatSettings: () => settingsForChat(settings.current, perm),
  };
}
