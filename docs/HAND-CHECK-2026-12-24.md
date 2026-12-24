# Hand check: the eight stages merged on 2026-12-24

Everything below passed the automated checks on Windows and Linux, and none of it has been seen in
the real window. This is the list I work through, shortest first. Each stage's design note has the
detail and the reasons.

The steps say what should happen; a button's exact name may differ a little from the wording here.
Where it differs enough to confuse, that is a finding too.

## Before starting

- Run from the repo: `cargo run -p observatory-app --release --locked --offline`
- A run from the repo uses the same data folder as the installed 0.6.0. Make a backup first
  (Settings › Data), so the installed version can go back to it.
- Needs a quiet PC: the first build is slow, and a busy CPU makes replies time out.
- For each stage I note: works / rough (what) / broken (what).

## 1. Chat branching and replay (about 5 minutes)

Design: `docs/architecture/2026-12-24-branching-and-replay.md`

1. In a chat with a few replies, edit an earlier question and send: a second version appears and I
   can switch between the two.
2. "Try again" on a reply makes another version of it; switching back shows the first, unchanged.
3. The branch panel lists the versions and opens the one I pick.
4. Close and reopen Observatory: the chat opens on the version I left it on.
5. Replay on a reply shows what was sent for it.

## 2. Project memory (about 10 minutes)

Design: `docs/architecture/2026-12-24-project-memory.md`

1. Library › Memory: all three switches are off, and the empty state reads well.
2. Turn "about me" on, write a note, ask something it bears on: the reply lists the note under
   "Memories used", and "What was sent" shows it.
3. Turn it off: the next reply has no notes.
4. "Remember this" on a reply: the draft shows the exact text; Save puts it in the Library.
5. Export the notes, then import the file: a preview shows every note before anything is saved, and
   says imported notes are not pinned.
6. In a Coding chat with a folder, turn on proposals and ask the model to remember something: an
   approval card shows the exact text and what the model had read. Deny saves nothing.
7. Paste a note with an emoji such as a red heart: check how it shows in the Library (a hidden
   style mark is written out after it; I decide whether that is acceptable).

## 3. Knowledge collections (about 10 minutes)

Design: `docs/architecture/2026-12-24-knowledge-collections.md`

1. Settings › Knowledge: make a collection from a small folder of text or Markdown files; indexing
   shows progress and ends.
2. In a chat, choose the collection with the chip and ask about something in it: the reply shows
   the passages used, and they open.
3. Change a file, re-index, ask again: the new text is found.
4. Delete the collection: it is gone from the chip and from Settings › Data.

## 4. Plug-ins (about 15 minutes; needs one real MCP server)

Design: `docs/architecture/2026-12-09-d20-mcp-design.md`, HANDOFF "MCP"

1. Settings › Plug-ins: add a local plug-in; the confirmation shows the exact program and arguments.
2. Start it: its tools are listed. Stop it: the state says stopped.
3. Turn it on for a chat and ask for something it does: an approval card names the plug-in and the
   tool. Approve once: the result shows as a plug-in result.
4. In Bypass mode the first plug-in tool still asks once.
5. Remove the plug-in: it is gone from chats and from Settings.

## 5. Quick ask and the tray (about 20 minutes)

The 14 steps are in `docs/architecture/2026-12-24-quick-ask-and-tray.md`, "What I need to check by
hand". Two to watch, because their fixes could only be tested with stand-ins:

- Close to the tray while Explorer is restarting or busy: the window must not hide without an icon.
- In a full-screen game with Game mode on: the box must not stay on top while its question waits.

## 6. Workflows (about 30 minutes)

Design: `docs/architecture/2026-12-24-workflows.md`

1. Labs › Workflows: the empty canvas shows its hint. Open each of the five starters: boxes,
   settings and the first note are readable without zooming.
2. Feel: pan (drag, Space-drag, middle button), zoom (wheel, Ctrl+wheel, fit), drag a box, drag a
   wire, drop a wire on empty space to search, double-click to add. Text stays sharp at 125 % and
   150 % scaling.
3. Undo and redo across: moving, wiring, typing in a prompt, renaming a `{{name}}` that has a wire,
   editing the description, pasting, deleting. Undo never gets stuck.
4. Zoom far out and click boxes: no setting changes, no dialog opens.
5. Run a starter with a small local model: the consent question lists exactly what it will read and
   write; boxes show their state; streamed text does not jitter; Stop ends it at once.
6. Run it again unchanged: model boxes say the last answer was used again; "Save to file" writes
   again.
7. "Send to chat": the chat shows "From the workflow …" above the text.
8. Copy boxes into a second workflow: a File or Folder box says to choose its path again.
9. Export a workflow, import it: nothing runs on import, and picked paths are gone.

## 7. Compatible local server (about 15 minutes; needs a running llama-server or similar)

Design: `docs/architecture/2026-12-24-compatible-server-connection.md`

1. Settings › Model: add the server by its local address; its models are listed.
2. Chat with one: the reply streams, Stop works, "What was sent" names the server.
3. An address outside this PC and the home network is refused with a reason.
4. Turn the server off mid-reply: a readable error, and the chat is still usable.

## 8. Linux command sandbox (needs a Linux PC; one of my testers)

Design: `docs/architecture/2026-12-24-linux-command-sandbox.md`

1. In a Coding chat, run a build or test command: it works, and the command's details say which
   limits applied.
2. Ask for a command that writes outside the workspace: it is refused by the system, and the
   details say so.
3. Settings › Developer › Command limits: "Block local connections" is off; turning it on stops a
   command reaching a local port.
4. The first AppImage contains no `libayatana-*` files.

## On Windows, for now

Commands on Windows run with approvals only. The opt-in "stronger protection" (a separate Windows
account) is planned and on hold until this hand check is done; see HANDOFF.
