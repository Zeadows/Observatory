// S18a: the main window's side of quick ask and the tray: the first-close explanation, chats the
// quick ask box changed or wants opened, a setting changed in the tray menu, and the palette
// actions. The core sends the events (src/tray/bridge.rs, src/quick_ask/bridge.rs).

import { trayDialog, toast } from './chat/dialog.js';
import { errorText } from './chat/chatfmt.js';
import { startNotice } from './settings/quicktrayfmt.js';

/** By then the core has tried to register the shortcut. */
const START_CHECK_MS = 3000;

/** `openChat(id)` shows a chat; `chatsChanged(id)` reads the list, and that chat if it is open. */
export function startQuickTray({ api, listen, settings, openChat, chatsChanged, checkAfterMs = START_CHECK_MS }) {
  const fail = (err) => toast(errorText(err), { kind: 'error', timeout: 6000 });
  let explaining = false;
  const on = (name, fn) => Promise.resolve(listen(name, ({ payload } = {}) => fn(payload ?? {}))).catch(() => {});

  on('tray-explain', async () => {
    if (explaining) return;
    explaining = true;
    try {
      const answer = await trayDialog();
      await api.trayFirstClose(answer ?? 'stay').catch(fail);
    } finally {
      explaining = false;
    }
  });
  on('settings-changed', () => settings.load());
  on('quick-ask-chat', ({ chatId }) => { if (chatId) chatsChanged(chatId); });
  on('quick-ask-open-chat', ({ chatId }) => { if (chatId) openChat(chatId); });

  setTimeout(() => {
    api.quickAskSettings().then((q) => {
      const text = startNotice(q);
      if (text) toast(text, { kind: 'error', timeout: 10000 });
    }).catch(() => {}); // Settings says it when it is opened
  }, checkAfterMs);

  return {
    actions: [
      { id: 'quick-ask:open', label: 'Quick ask', hint: 'Open the small question box',
        run: () => api.quickAskOpen().catch(fail) },
      { id: 'app:quit', label: 'Quit Observatory', hint: 'Ends Observatory and everything it started',
        run: () => api.quit().catch(fail) },
    ],
  };
}
