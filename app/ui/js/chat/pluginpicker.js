// The Plug-ins chip in the message box (D20): which plug-ins the chat on screen may use. It is
// only there once a plug-in is set up in Library, and off for every chat until you switch one
// on. The choice is kept in Rust for this session, per chat, and never written to a chat file.
//
// Live-view rule: built once; `render()` only rewrites what changed.

import { pluginChipView, menuNote, menuOption } from './pluginfmt.js';
import { toolIcon } from './toolchips.js';
import { openPopover } from '../popover.js';
import { toast } from './dialog.js';
import { errorText } from './chatfmt.js';
import { el, setText, setHidden } from '../dom.js';

/**
 * Starts the chip. `ctx`: { api, parent, busy() → a reply is being written, remote() → the
 * picked model is on another computer }. Returns { chip, setChat(id), refresh(), render() }.
 */
export function startPluginPicker({ api, parent, busy, remote = () => false }) {
  let chatId = null;
  let state = null;
  let token = 0;
  let saving = false;
  let picker = null;

  const chip = el('button', 'perm-chip plugin-chip');
  chip.type = 'button';
  chip.hidden = true;
  chip.setAttribute('aria-haspopup', 'listbox');
  chip.setAttribute('aria-expanded', 'false');
  const icon = el('span', 'perm-icon');
  icon.append(toolIcon('plug'));
  const label = el('span', 'perm-label');
  chip.append(icon, label);
  parent.append(chip);
  chip.addEventListener('click', () => (picker?.isOpen() ? picker.close() : open()));

  function render() {
    const view = pluginChipView(state, remote());
    setHidden(chip, !view.shown);
    if (!view.shown) picker?.close({ focus: false });
    setText(label, view.text);
    chip.title = view.title;
    chip.setAttribute('aria-label', `${view.text}. ${view.title}`);
    // The accent look is for a plug-in that is on, like the permission chip's for Coding.
    chip.dataset.profile = view.on ? 'on' : 'chatOnly';
  }

  async function refresh() {
    const mine = ++token;
    try {
      const next = await api.plugins(chatId);
      if (mine !== token) return;
      state = next;
      render();
      if (picker?.isOpen() && !saving) picker.update(groups());
    } catch {
      // Kept as it was; Rust decides every call either way.
    }
  }

  function setChat(id) {
    if (id === chatId && state) return;
    picker?.close({ focus: false }); // it was about the chat shown before
    chatId = id;
    refresh();
  }

  const groups = () => [{
    options: (state?.servers ?? []).map((s) => ({
      id: s.id, main: s.name, sub: menuOption(s).sub, selected: s.onHere === true, lead: toolIcon('plug'),
    })),
  }];

  function open() {
    if (saving) return;
    const target = chatId;
    const setUp = el('button', 'btn btn-small', 'Set up plug-ins');
    setUp.type = 'button';
    setUp.addEventListener('click', () => {
      picker?.close({ focus: false });
      location.hash = '#/library';
    });
    picker = openPopover({
      anchor: chip,
      label: 'Plug-ins for this chat',
      heading: 'Plug-ins',
      note: menuNote(state, remote()),
      className: 'perm-popover',
      multiple: true,
      groups: groups(),
      footer: () => [setUp],
      onPick: async (id, list) => {
        const server = state?.servers?.find((s) => s.id === id);
        if (saving || target !== chatId || !server) return;
        const { blocked } = menuOption(server);
        if (blocked) {
          list.setStatus(blocked);
          return;
        }
        saving = true;
        list.setBusy(true);
        let failure = null;
        try {
          const next = await api.pluginChat(target, id, !server.onHere);
          if (target === chatId) {
            token += 1; // an answer still on its way is older than this one
            state = next;
          }
          if (busy()) toast('A reply being written keeps its tools. Switching a plug-in on counts from the next one; off, at once.');
        } catch (err) {
          failure = errorText(err);
        }
        saving = false;
        list.setBusy(false);
        render();
        if (list.isOpen()) {
          list.update(groups());
          list.setStatus(failure);
        } else if (failure) toast(failure, { kind: 'error' });
      },
    });
    refresh(); // a plug-in may have been changed in Library since
  }

  render();
  refresh();
  // Library says when a plug-in was added, removed or changed.
  document.addEventListener('observatory:plugins', refresh);
  return { chip, setChat, refresh, render };
}
