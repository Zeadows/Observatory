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

import { commandAccess } from '../platform.js';
import { bypassText, chatProfile, profileIcon, pickerWhere, settingsForChat, effectiveMode, REMOTE_BYPASS_NOTE } from './permfmt.js';
import { toolIcon } from './toolchips.js';
import { openPopover } from '../popover.js';
import { toast } from './dialog.js';
import { errorText } from './chatfmt.js';
import { el, setText, setHidden } from '../dom.js';

/**
 * Starts the indicator. `ctx`: { settings, headTools, busy() → a reply is being written,
 * remote() → the picked model is on another computer, onChange() → the permission state
 * changed }. Returns { setChat(id), refresh(), render(), state(), chatSettings(), adopt(state) }.
 */
/** Modes Rust asks you to confirm before a chat uses them. */
const WIDER = new Set(['accept-edits', 'auto', 'bypass']);

export function startPermissions({ settings, headTools, busy, remote = () => false, onChange }) {
  const api = settings.api;
  let chatId = null;
  let perm = null;
  let token = 0;
  let saving = false;

  const chip = el('button', 'perm-chip');
  chip.type = 'button';
  chip.setAttribute('aria-haspopup', 'listbox');
  chip.setAttribute('aria-expanded', 'false');
  const icon = el('span', 'perm-icon');
  const label = el('span', 'perm-label');
  chip.append(icon, label);
  headTools.append(chip); // S12a: after the attach button, in the message box
  let picker = null;
  chip.addEventListener('click', () => (picker?.isOpen() ? picker.close() : openPicker()));
  const banner = el('div', 'bypass-banner', bypassText(commandAccess()));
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
    // The mode replies actually get (Bypass runs as Manual for another computer).
    const mode = effectiveMode(perm, remote());
    const isCoding = p.id === 'coding';
    const text = isCoding ? mode?.label ?? 'Manual' : p.label;
    const title = isCoding ? mode?.summary ?? text : 'Chat Only: no workspace tools';
    chip.dataset.mode = isCoding ? mode?.id ?? 'manual' : 'chat-only';
    setHidden(banner, !isCoding || mode?.id !== 'bypass');
    setText(label, text);
    chip.title = title;
    chip.setAttribute('aria-label', `Permissions: ${text}. ${title}`);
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
    picker?.close({ focus: false }); // it was about the chat shown before
    chatId = id;
    refresh();
  }

  /**
   * Sets the chat's permission mode (a Coding mode switches the profile to Coding first). If
   * the profile changed but the mode could not be saved, the error has `partial: true`.
   */
  async function setMode(id, target = chatId) {
    let result = perm;
    if (id === 'chat-only') {
      result = await api.permissionSetProfile(target, 'chatOnly', 'chat');
    } else {
      if (chatProfile(result).id !== 'coding') {
        result = await api.permissionSetProfile(target, 'coding', 'chat');
        if (target === chatId) adopt(result);
        try {
          result = await api.permissionSetMode(target, id);
        } catch (err) {
          throw Object.assign(new Error(errorText(err)), { partial: true });
        }
      } else {
        result = await api.permissionSetMode(target, id);
      }
    }
    if (target === chatId) adopt(result);
    return result;
  }

  /** The chat's profile and permission mode now, for `restore` (Approve plan's undo). */
  function snapshot() {
    return {
      profile: chatProfile(perm).id,
      mode: perm?.chat?.permissionModeOverridden ? perm.chat.permissionMode : 'default',
    };
  }

  /**
   * Puts back a profile and mode from `snapshot`. F12: Rust keeps the mode separately from the
   * profile, so the mode goes back first, while the chat is still Coding; a later switch back
   * to Coding then finds the earlier mode. Putting things back never asks to widen them: an
   * earlier mode that would need confirmation stays at the narrower one in use now.
   */
  async function restore(before, target = chatId) {
    let result = perm;
    // Only the chat on screen is known here: for another chat the mode stays as it is, which
    // never widens it (the approved plan's mode is Manual or Accept edits).
    const here = target === chatId;
    const now = result?.chat?.permissionMode;
    const setting = result?.chat?.permissionModeOverridden ? now : 'default';
    const wanted = before.mode === 'default' ? result?.defaultPermissionMode : before.mode;
    const widens = WIDER.has(wanted) && wanted !== now;
    let modeError = null;
    if (here && before.mode !== setting && !widens) {
      try {
        result = await api.permissionSetMode(target, before.mode);
        if (target === chatId) adopt(result);
      } catch (err) {
        modeError = err; // the profile still goes back below
      }
    }
    if (before.profile !== 'coding') {
      result = await api.permissionSetProfile(target, before.profile, 'chat');
      if (target === chatId) adopt(result);
    }
    if (modeError) throw modeError;
    return result;
  }

  /** The anchored list of permission modes. Rust decides: this only asks. */
  function openPicker() {
    if (saving) return;
    const target = chatId;
    const coding = chip.dataset.mode !== 'chat-only';
    // The list marks the chat's setting; the chip shows what applies.
    const set = effectiveMode(perm, remote());
    const current = !coding ? 'chat-only' : !perm?.chat?.permissionModeOverridden ? 'default' : set?.configured ?? chip.dataset.mode;
    const downgraded = coding && set && set.id !== set.configured;
    const modes = [...(perm?.permissionModes ?? []),
      { id: 'default', label: 'Use default', summary: 'Follow the default Coding permission mode in Settings.' },
      { id: 'chat-only', label: 'Chat Only', summary: 'Answer without tools.' },
    ];
    picker = openPopover({
      anchor: chip,
      label: 'Permission mode',
      heading: 'Permissions',
      note: downgraded ? `${pickerWhere(perm)} ${REMOTE_BYPASS_NOTE}` : pickerWhere(perm),
      className: 'perm-popover',
      groups: [{ options: modes.map((mode) => ({
        id: mode.id,
        main: mode.label,
        sub: mode.summary,
        key: mode.key,
        selected: mode.id === current,
        tone: mode.id === 'bypass' ? 'danger' : undefined,
        lead: mode.key ? el('kbd', null, String(mode.key)) : toolIcon(profileIcon(mode.id === 'chat-only' ? 'chatOnly' : 'coding')),
      })) }],
      onPick: async (id, list) => {
        if (saving || target !== chatId) return;
        if (id === current) {
          list.close();
          return;
        }
        saving = true;
        chip.setAttribute('aria-busy', 'true');
        list.setBusy(true);
        list.setStatus('Saving permission mode…');
        let failure = null;
        try {
          await setMode(id, target);
          if (busy()) toast('The new permissions apply from the next tool call.');
        } catch (err) {
          failure = errorText(err);
        }
        saving = false;
        chip.removeAttribute('aria-busy');
        list.setBusy(false);
        render();
        if (!failure) list.close();
        else if (list.isOpen()) list.setStatus(failure);
        else toast(failure, { kind: 'error' });
      },
    });
  }

  render();
  refresh();
  // Settings changed (here or on the Settings page): folders, "Ask before each lookup", the
  // default profile. Only re-read; adopting settings here would call this again.
  settings.onChange(() => refresh());
  return {
    chip,
    setChat,
    setMode,
    snapshot,
    restore,
    refresh,
    render,
    adopt,
    state: () => perm,
    /** The settings as the Developer wording should read them for the chat on screen. */
    chatSettings: () => settingsForChat(settings.current, perm),
  };
}
