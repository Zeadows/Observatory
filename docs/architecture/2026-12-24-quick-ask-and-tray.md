# Quick ask and the tray (stage S18a)

2026-12-24. Two features, both off until I turn them on in Settings › General:

- **Quick ask**: a shortcut that works in any program opens a small box over whatever is on the
  screen. I type a question and the answer streams into the same box.
- **Keep running in the tray**: closing the window hides it and leaves an icon in the tray.

While both are off nothing new runs: no shortcut is registered (the plugin that registers one is
not even added), there is no icon, no extra window and no polling. The per-command details are in
[the chat contract](2026-12-09-phase2c-chat-contract.md).

## Quick ask

### Where the answers go

Quick asks use the Chat page's own engine (`ChatService`), so an answer is saved, listed under
"What was sent", held back while a game runs and stopped at exit like any other. Side Chat was the
other candidate, but it is never saved by design, and I want nothing lost.

- **One ordinary chat a day**, "Quick asks, 24 December 2026": in the list, searchable,
  exportable, and mine to rename, continue or delete. One endless chat would grow until it is slow
  to open; one chat per question would bury the list. Its id is kept in `settings.json`
  (`quickAsk.chat`). A chat that was deleted is replaced by the next question.
- **Each new question starts fresh.** Its message carries `quickAsk: true`, and what came before it
  is left out of requests to a model on this PC, so the tenth question of the day costs no more than
  the first. A follow-up in the open box, or in the main window, continues from the last such
  question. "What was sent" lists the messages left out and why. Summaries keep to the same limit.
- A model on another computer, chosen later in the main window, still follows the older rule: I am
  asked what it may see.

### What it may do

- **Chat only**, whatever the default permissions say: no file tools, commands, skills, plug-ins or
  collections, and `/name` is plain text. My custom instructions and the model's own settings apply.
- **Models on this PC only**, in Ollama or in a server of mine on this PC. A model on another
  computer is not listed, the other computer is not contacted to build the list, and Rust refuses
  one that is named anyway. The box starts with my default chat model when it is local, else with
  the first one that can chat.
- It does not use up the permission profile, plug-ins or effort waiting for "the next new chat".

### The box

One small frameless window, made on first use, then hidden and shown again so that the shortcut
answers at once. It opens near the top centre of the screen the pointer is on and grows with its
content, up to 62 % of the screen's height.

- Enter sends, Shift+Enter makes a new line, Ctrl+N starts a new question.
- Esc hides it, always. A running reply goes on and is there when the box opens again.
- Losing the focus hides it, except while a reply is running. During a game it hides even then: the
  question waits, and the box must not wait on top of the game.
- It appears only when asked for. A reply that finishes never shows it.
- It is destroyed when quick ask is turned off and when Observatory ends.

### The shortcut

Ctrl+Alt+Space by default, changeable, with "No shortcut" as a choice. The value is read and
checked in Rust (`quick_ask/shortcut.rs`), so the page can't take Enter or Ctrl+C away from every
other program: it needs two of Ctrl, Alt and Shift, or a function key with Ctrl or Alt. The Windows
key, Alt+Space, Alt+F4, Observatory's own shortcuts and very common ones (Ctrl+Shift+C, V and T,
Ctrl+F4, selecting with Ctrl+Shift and the arrows) are refused.

- A new shortcut is registered before the old one is released, so a refusal changes nothing.
- When another program holds it, Settings says so. At start the setting is kept, the page says so
  once, and "Try again" tries again.
- Ctrl+Alt with a letter or digit is also AltGr, which types characters on many keyboards. Settings
  warns about it.

### During a game

Game mode treats it as any chat: the question is saved and waits, and the box says that the model
waits for the game. Nothing is loaded into graphics memory, and Stop works. The box over a
full-screen game would look like the end of the game to the detector, so while the box has the focus
a game that was running counts as still running. That ends when no program of that name runs any
more, or after five minutes, so a box left open can't keep every chat waiting.

The shortcut opens the box over a game only because I pressed it. In a game that uses exclusive full
screen, Windows may minimise the game when another window takes the focus.

## The tray

| Setting | Closing the window |
|---|---|
| Off (default) | asks about unsaved text, then ends Observatory, as before |
| On, first time | the window says where it is about to go and how to quit: keep running, quit instead, or cancel |
| On, later | the window hides at once |
| On, but no tray icon could be shown | as when off, and Settings says why |

- A hidden window keeps its page, so unsaved text is not lost and nothing is asked. A second close
  while the explanation has not been answered hides the window, so a broken page can't trap it.
- **Is the icon really there?** On Windows, tray-icon 0.27 reports success even when the taskbar
  refused the icon. So Observatory asks again before it hides the window, by setting the icon's
  tooltip, which fails for an icon the taskbar doesn't have. I don't use the icon's rectangle:
  tray-icon's own source says an icon in the closed overflow area, where Windows 11 puts new ones,
  can't be found that way.
- **Quit** is in the tray menu, the File menu and the command palette. It asks about unsaved text,
  then closes the main window for good. From there everything is the existing exit
  (`orderly_shutdown`): replies are saved as stopped, plug-in servers and commands end, and the
  Ollama that Observatory started stops (or stays, if I chose that).
- **Menu**: Open Observatory, Quick ask, one line on what is loaded, Game mode (a tick, on Windows,
  where the setting exists), Quit. A left click opens the window.
- **No polling.** The line asks Ollama once (`/api/ps`) when the pointer reaches the icon, and adds
  the Monitor's graphics memory reading only if it is at most five seconds old. The Monitor rests
  while the window is hidden, so then the line shows what the loaded models take themselves.

Starting with Windows is not part of this stage.

## Security

- The box has its own capability (`capabilities/quick-ask.json`): listen to events, its six
  commands, open a checked web link, log a page error. Those six are granted to no other window, and
  the box gets none of the main window's: no other chat, no settings, no files.
- `quick_ask_send` always goes through the chat-only, this-PC-only path. `quick_ask_stop` and
  follow-ups accept Quick asks chats only.
- No `global-shortcut` permission is granted to any window. The box's page has the same content
  policy and worker policy as the main one.

## Dependency

`tauri-plugin-global-shortcut` 2.4.1 (the Tauri project, MIT or Apache-2.0) with `global-hotkey`
0.8.0 (the same). It fits the pinned Tauri 2.13. No known advisory for them or for what they bring in
(checked against osv.dev on 24 December 2026). The tray is a feature of Tauri itself.

## Linux

- **Shortcut on X11**: works through the same plugin.
- **Shortcut on Wayland**: not offered. Wayland gives ordinary programs no global shortcuts, and
  this plugin has X11 code only. Through XWayland it would seem to register and then react only
  while another X11 window has the keyboard. Settings says so. The box still opens from the
  tray menu and the command palette. Wayland also decides itself where a window goes and may ignore
  "always on top". The desktop portal for global shortcuts could be a later step.
- **Tray**: it needs the AppIndicator library, and a desktop that shows such icons. KDE, Cinnamon,
  Xfce and Ubuntu do; plain GNOME needs an extension. Tauri ends the program if the library is
  missing, so Observatory looks for both first and otherwise behaves as with the setting off. The
  `.deb` recommends the library. The AppImage doesn't carry it: it depends on two GPL-3.0-only
  libraries, and shipping those is a decision I have not made, so the AppImage uses the system's
  library if there is one. That is why `tray-icon` is switched on through the small crate
  `observatory-tray-icon`: tauri-cli bundles the library when the app's own manifest names the
  feature. These icons report no pointer, so there the window opens from the menu, and choosing the
  status line refreshes it.

## Room for later stages

- **"Look at this"** (a picture of the screen) needs a capture library, which I have not approved
  yet. The box would pass the picture's upload id where `quick_ask` now passes none.
- **Background jobs** get their own entries in `tray::entries`, and Quit already ends everything
  in one place.

## What I need to check by hand

The real tray, the real shortcut and the real windows can't be tried without a desktop. The code
that touches them is thin (`tray/bridge.rs`, `quick_ask/window.rs`, `quick_ask/system.rs`); the
decisions around it are tested.

1. Fresh start, both off: no tray icon, Ctrl+Alt+Space does nothing, closing the window ends
   Observatory and its Ollama.
2. Turn quick ask on. In another program press Ctrl+Alt+Space: the box opens near the top centre
   with the cursor in it, and I can type at once.
3. Ask something: the answer streams, the box grows, the text stays sharp. Copy works. Esc hides
   the box. The question is in today's Quick asks chat.
4. Ask something long and click another program: the box stays. When the answer is done, click it
   and then away again: it hides.
5. Press the shortcut twice: it opens, then hides. Ask, press Esc at once, open it again: the answer
   is there.
6. "Open in Observatory" brings the main window forward with that chat.
7. Change the shortcut to one another program holds: a clear message, and the old one still works.
   Choose "No shortcut": nothing opens.
8. With two screens, the box opens on the one with the pointer. Check a screen at 150 % too.
9. Turn "Keep running in the tray" on and close the window: the explanation shows. Choose "Keep
   running": the icon is there, a left click brings the window back, a right click shows the menu,
   and the status line fills in.
10. Leave text unsaved, then choose Quit in the tray: the window comes back and asks.
11. Quit with a reply running and an Ollama that Observatory started: both end (Task Manager), and
    the icon goes.
12. With Game mode on, start a full-screen game, press the shortcut and ask: the box says it waits,
    graphics memory does not fill, and the answer comes after the game. Click the game: the box goes.
13. Pop out the Monitor and close the main window to the tray: the Monitor stays.
14. With the icon in the overflow area (the ^ menu), close the window: it hides. Then end Explorer
    in Task Manager and close the window: Observatory ends.
15. Linux: X11 (as above), a Wayland session (Settings explains), and GNOME without the extension
    (Settings says there is no tray, and closing ends Observatory).
