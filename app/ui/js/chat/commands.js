// The Chat page's Ctrl+K palette commands (pages/chat.js is the coordinator, `ctx` its parts).

import { toast } from './dialog.js';
import { openExportDialog } from './exportdialog.js';
import { openShortcuts } from '../shortcuts.js';

const NEEDS_SAVED_CHAT = 'Open a saved chat first: this one has no messages yet.';

export function chatCommands(ctx) {
  const { api, state } = ctx;
  const { searchEl } = ctx.dom;
  return [
    {
      id: 'chat:new', label: 'Chat: new chat', hint: 'Start a new conversation', keys: 'Ctrl+Shift+O',
      route: 'chat', run: ctx.newChat,
    },
    {
      id: 'chat:search', label: 'Chat: search chats', hint: 'Find a chat by its title or what was said',
      route: 'chat', run: () => { if (!ctx.listShown()) ctx.toggleList(true); searchEl.focus(); searchEl.select(); },
    },
    {
      id: 'chat:side', label: 'Chat: side chat', hint: 'Open the side chat for quick questions', keys: 'Ctrl+Shift+S',
      route: 'chat', run: () => ctx.side.setOpen(true),
    },
    {
      id: 'chat:branches', label: 'Chat: branches', hint: 'The versions of the open chat, as a tree',
      route: 'chat', run: () => ctx.branches.openBranches(),
    },
    {
      id: 'chat:list', label: 'Fold or show the sidebar', hint: 'Fold the sidebar to icons, or bring the chat list back', keys: 'Ctrl+B',
      route: 'chat', run: () => ctx.toggleList(),
    },
    {
      id: 'chat:find', label: 'Chat: find in this chat', hint: 'Highlight words in the open chat (Ctrl+F)',
      route: 'chat', run: () => ctx.find.open(),
    },
    {
      id: 'chat:search-all', label: 'Chat: search all chats', hint: 'Search every chat for words (Ctrl+Shift+F)',
      route: 'chat', run: ctx.searchAll,
    },
    {
      id: 'chat:export', label: 'Chat: export this chat…', hint: 'Save the open chat as Markdown or JSON',
      route: 'chat',
      run: () => {
        const chat = state.current?.chat;
        if (chat?.id) openExportDialog(api, chat.id, chat.title);
        else toast(NEEDS_SAVED_CHAT);
      },
    },
    {
      id: 'chat:pin', label: 'Chat: pin or unpin this chat', hint: 'Keep the open chat at the top of the list',
      route: 'chat',
      run: () => {
        const id = state.current?.chat.id;
        if (!id) return toast(NEEDS_SAVED_CHAT);
        return ctx.pinChat(id, !(ctx.summaryFor(id)?.pinned === true));
      },
    },
    {
      id: 'help:shortcuts', label: 'Keyboard shortcuts', hint: 'Every keyboard shortcut in Observatory',
      run: openShortcuts,
    },
  ];
}
