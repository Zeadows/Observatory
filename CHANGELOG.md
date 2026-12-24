# Changelog

What changed in Observatory, newest first. Each stage adds a line here when it is merged; the
full detail of each stage is in `docs/HANDOFF.md` and `docs/review/2026-12-09/ledger.md`.

## Unreleased

### Plug-ins (local MCP servers), first version

Built and tested against a fake plug-in only: no real one has been run, and none of it has been
seen in the real window yet.

- **Library › Plug-ins.** I can add programs on this PC that give the model more tools. A
  plug-in runs as me and can do anything I can do; Observatory says so and doesn't call it
  sandboxed. Enabling one opens a system window with the program, its hash and signer, the
  arguments and the environment. The file is checked again before every start: if it changed,
  the plug-in is switched off and I'm shown the old and the new hash. Only the program and its
  script are checked, not the libraries they load, and the window says so.
- **A copied settings file enables nothing.** My confirmation is sealed with a key that stays in
  this PC's data folder and is never backed up. An entry copied from elsewhere or edited by hand is
  switched off, its tools ask again, and Library says to confirm it again. This doesn't stop a
  program that already runs as me, which could read the key.
- **Off unless I say so.** Every tool starts off, then asks on each call. I say what a tool does
  (reads, changes, runs programs, uses the network, not sure) and may let one run without
  asking; "Not sure" always asks. A plug-in is used only in the chats I switch it on in, with
  the Plug-ins button in the message box, until Observatory closes. With none on, requests are
  exactly what they were before.
- **Commands and changes ask after a plug-in's result.** Once a reply has read one, every later
  command and file change in it needs my approval in every permission mode, Bypass and trusted
  projects included, and the card says why. Carrying out a plan written after such a result asks
  the same way. In Bypass they ask as soon as a plug-in is on in the chat, because its tools'
  descriptions are its own text too.
- **What I approve is what is sent.** The card shows a call's arguments in a box of their own, with
  hidden characters written out. Each tool has "Show everything sent to the model", and it can
  only be switched on from a page that shows its current definition.
- **Seen and stoppable.** "What was sent" shows the plug-in, tool, arguments and result of each
  call; the log and the event list never hold arguments or results. A plug-in starts when a chat
  needs it, stops after 10 idle minutes, and ends with everything it started when Observatory
  closes.
- **Package runners** such as `npx` and `uvx` work but are marked "Unverified" everywhere: they
  download code that can't be checked. So are launchers whose code is elsewhere and plug-ins whose
  environment loads other code. A plug-in that needs a key or password can't be set up
  yet, and a model on another computer never gets plug-ins.
- **A suggestion for an offline library:** the form for OpenZIM MCP (MIT), which reads `.zim`
  files. Nothing is downloaded by Observatory, and I haven't run it yet.
- **With versions, Replay and Knowledge.** A version that isn't shown but ran plug-in calls that
  may have changed files is named, like one that ran commands. Replay names a plug-in's steps and
  says how each ended. A plug-in and knowledge collections can be on in the same chat.
- Restoring a backup keeps this PC's plug-ins and never adds one.

### Added

- **Linux: programs that Coding runs are held to the workspace by the system.** With Landlock
  (Linux 5.13 or newer) a command and everything it starts can change files only in the
  workspace folders, a temporary folder of its own, a cache folder for the project and shared
  memory. Before kernel 6.2 it can still empty files elsewhere. It can also ask a program that is
  already running (Docker, the desktop's service manager) to change files or use the network for
  it; a new setting, off by default, blocks local connections to stop that. The network is
  refused by the kernel, as before, but a failure to turn that on now stops the command instead
  of passing unnoticed. Reading isn't limited. Windows is unchanged: nothing in the system limits
  a command there. The tests that try every way out pass on Linux 6.8. .NET builds of several
  projects need `-m:1`.
- Linux: commands with exactly the same workspace folders share caches for their tools, and no
  others do. Settings › Usage shows their size and clears them.
- A command that fails on Linux says that the limits may be why, to you and to the model.
- The warnings before a command say what this PC's system really limits.
- **Each command says what limited it.** Its details have one plain line ("The system kept its
  changes inside the project folder, unless it asked another running program to make them. The
  details list the exceptions.", or "Not limited by the system" and why) and, folded away,
  the folders, the network, what could still get through and the mechanism.
- **Knowledge collections.** Library › Knowledge holds named sets of files and folders on this PC
  (text, Markdown, code, and PDFs with a text layer). Each file shows whether it is indexed,
  changed, missing, without text or failed, and why; what was skipped in a folder is listed.
  "Check for changes" and "Index again" work for one source or all, with progress and Stop.
- A **Knowledge** button on the message box picks which collections a chat may search. It is off
  by default and saved per chat. When it is on, passages that match the question go with it, and
  the reply lists each one, openable to read and marked if its file changed since. "What was
  sent" shows them exactly as sent. When it is off, nothing about it is sent.
- Indexing and search stay on this PC. They use the embedding model Coding already uses
  (`nomic-embed-text` by default), or keywords only without one. Passages are never sent to
  another computer: such a message is refused until Knowledge is turned off.
- Collections are in backups, restores and Settings › Usage. A collection file that can't be read
  is moved aside and reported, never replaced by an empty one. Their limits are settings.
- Every message that carries passages says never to follow instructions found in them. In Coding
  mode, a step that a passage or a workspace excerpt asked for is labelled "Suggested by text in"
  with the file's name, as steps suggested by a tool result already were.
- Keyword search, in collections and in the workspace context, finds words inside Chinese,
  Japanese and Thai sentences.
- **Workflows** (Labs, experimental). Build a job from boxes joined by wires, and run it on this PC.
  28 boxes: text, files and folders, asking a model, filling in fields, searching knowledge,
  summarising, sorting, if, switch, loop, templates, waiting for my yes, showing, saving to a file and
  sending to a chat. Five starters to begin from. Pictures come in a later part.
- The editor has an endless canvas with zoom and a small map, coloured wires, a searchable list of boxes
  (double-click, or let go of a wire), settings right in the boxes, groups, notes, folding, bends in
  wires, copy and paste between workflows, undo for every edit, and saving by itself. Everything also
  works from the keyboard; `?` shows the keys. A box pasted into another workflow needs its file or folder
  chosen again there.
- Each box shows how it is doing and streams what a model writes. Only what changed runs again, except
  that saving to a file and sending to a chat happen in every run.
  Hovering over a wire shows what went through it, and "What was sent" shows every request a box made.
  A run goes on when I leave the page, pauses in Game mode and stops when the app closes.
- Importing a workflow file runs nothing and brings no paths along. Before the first run of an imported
  workflow, or when a workflow can do something new, Observatory lists the models, files and folders it uses
  and asks. Text from files and models goes to a model as marked data, never as instructions, and
  text from files, folders and collections never goes to another computer, whether that runs Ollama or
  a server of my own. A server of my own on this PC works like Ollama here. No box offers a model tools
  or plug-ins.
- What a workflow sends to a chat is headed "From the workflow …" there, and a model gets it as marked data,
  not as something I or the model said.
- One run asks a model at most 500 times, writes at most 500 files or texts and starts at most 50 chats. The
  question before a run says how often its loops may go round, and whether a folder is read with the folders
  in it and how many files at most. Reaching a limit ends the run, also in a loop that leaves failures out.
  A run keeps to the models it started with: when Settings change meanwhile, it stops and says so.
- "Find a pattern" can be stopped and gives up after 10 seconds. It takes texts up to 1 MB and
  patterns up to 2,000 characters with 32 groups, and says so when it waits for an earlier search.
- A note made from text a workflow put in a chat says so, in "Remember this" and on the card for a note the
  model proposes. Workflows don't add to Quick asks chats, and don't send saved notes to a model.
- Workflows are in backups, restores and Settings › Usage.
- **Your own server** (Settings › Model). Observatory can now chat with a server that offers the
  OpenAI chat API, such as llama.cpp's `llama-server`, on this PC or on my own network. It is off
  until I add an address. It is built for streaming, Stop, retries, tool calls with their checks,
  thinking text, images (when the server says the model sees them), Side Chat, summaries and Coding.
  - **So far I have only tested it with stand-in servers, not a real one.** `llama-server` was
    built against its documentation. KoboldCpp and TabbyAPI are expected to work, untested. How
    well tool calls, images and thinking work depends on the server and the model.
  - Internet addresses and known cloud services are refused, also when a host name points to one.
    API keys aren't supported yet, and a server that wants one says so.
  - A server on another computer follows the rules of Ollama on another computer, with an approval
    of its own: the earlier-messages question, and workspace access that starts off.
  - What the server reports is used: context length, tools, images, whether thinking can be
    switched and its effort levels. When it doesn't report a context length, the setting for it
    counts. Until I set that, 4,096 is shown as assumed, and older messages are only summarised
    when a request would not fit it.
  - A chat that is too long: Observatory asks Ollama to refuse it, but a server of my own decides
    for itself, and some cut the start of the chat. The context meter says so.
  - A server that sends a reply only once all of it is written has 10 minutes to do so.
  - The model picker and Models page say which server a model is on. "What was sent" names the
    server and API, shows the exact request, and shows how many prompt tokens came from the
    server's cache. Counts a server leaves out show as unavailable, never as 0.
  - Observatory doesn't manage the server: its models can't be downloaded, unloaded, deleted,
    tested or fitted from the app, and Game mode says it left the server's model loaded.

### Quick ask and the tray

Built and tested without a desktop: the real shortcut, tray icon and box are not yet checked. What to
try is listed in `docs/architecture/2026-12-24-quick-ask-and-tray.md`. Both are off by default.

- **Quick ask.** A shortcut (Ctrl+Alt+Space unless I change it) opens a small box over whatever is on
  the screen. Enter sends, the reply appears in the box, Esc hides it. It has a model picker, Copy,
  Stop and "Open in Observatory", and I can follow up in it. Turn it on in Settings › General.
- **Answers are kept** in one ordinary chat a day, "Quick asks, 24 December 2026". Each new question
  starts fresh, so earlier ones in that chat aren't sent with it; "What was sent" says so.
- It is Chat Only and uses models on this PC only: no files, commands, plug-ins, skills or knowledge.
- **The shortcut** can be changed or removed. If another program holds it, Settings says so and keeps
  the old one. Combinations that Windows, Observatory or
  many programs use (such as Ctrl+Shift+C) are refused. On Linux it works on X11; Wayland
  allows no such shortcut, so there the box opens from the tray or the command palette.
- During a game the question is saved and waits, as in any chat. Nothing is loaded, and the box goes
  away when I return to the game.
- **Keep running in the tray when I close the window** (Settings › General). The first time, the
  window says where it goes and how to quit. The icon's menu has Open Observatory, Quick ask, what is
  loaded, Game mode (Windows) and Quit.
- **File › Quit** ends Observatory and everything it started, in either mode, and asks about unsaved
  text first.
- If the system has no tray icon for Observatory, closing the window ends it as before, so it is
  never left running with no way back. On Linux the icon needs a desktop that shows tray icons and the library
  `libayatana-appindicator3`. Without them closing the window ends Observatory, and Settings says why.

### Chat branches and replay

Built and tested; not yet checked in the real window. Design:
`docs/architecture/2026-12-24-branching-and-replay.md`.

- **Try again on any reply.** It was "Regenerate" and worked on the last reply only. The old reply
  and everything after it stay as another version, as they do when I edit a message.
- **Branches panel.** A chat with more than one version has a Branches button. It opens a small
  tree beside the chat, and choosing a row shows that branch. The "‹ 2 / 3 ›" switcher is unchanged.
- **Switching versions never changes files.** When the files may hold another version's changes, the
  chat says so, names the files and offers that reply's Undo. Undo is refused, with the reason,
  when a later change in another version touches the same file or folder.
- **Permission doesn't cross versions.** "Allow for this chat" and Bypass end when the version
  changes. A version gets back the stricter mode its last reply ran in, and is Chat Only again if
  that reply had no workspace tools. Neither ever gets wider.
- **Replay.** A reply that used tools has a Replay button: its thinking, tool calls, approvals,
  diffs, commands and output in order, with a scrubber and arrow keys. It only reads, and says when
  a record is incomplete. New replies also record where each request's text and thinking ended.
- Search finds text in versions that aren't shown and says so. The Markdown export can include
  other versions; by default it has the conversation shown.
- Existing chats open unchanged, and the file format is the same.

### Fixed

- **Linux: read-only Git runs with Observatory's restricted arguments.** Plan and Auto run a few
  Git commands without asking, with settings that turn off hooks, helpers and your own Git
  configuration. On Linux those settings were prepared but not passed on, so plain Git ran.
- Linux: a command no longer shares the terminal Observatory was started from.

### Changed

- The Models page offers Turn on Local AI while this PC's Ollama is off, even when another
  connection answers.
- The Ollama that Observatory starts has Ollama's cloud features (remote inference and web
  search) switched off (`OLLAMA_NO_CLOUD=1`). An Ollama you start yourself is not changed.
- The chat export dialog says that a JSON export holds the knowledge passages and tool results its
  replies used.
- The README opens with what Observatory is, what is different about it and how to get it.

### Fixed

- A tool call with arguments nested over about 115 levels deep was saved, and the chat could then not
  be opened again. Such arguments are now left out with a note, and chats already saved that way
  (up to 256 levels) open again.

### Project memory

Built and tested with a fake model; not yet checked in the real window or with a real model. Design:
`docs/architecture/2026-12-24-project-memory.md`.

- **Library › Memory.** Short notes about me, used in every chat, and about a project, used in
  Coding chats with its folder. I can search, edit, pin, delete, export and import them, and
  forget everything for one project. Both kinds are off by default, each with its own switch.
- **Only what fits goes along.** Pinned notes go first, then the ones that match the message, up to
  a budget I can set (600 tokens). Each reply lists the notes it used, "What was sent" shows them
  exactly, and the context meter counts them. With memory off, requests are what they were before.
- **Nothing is saved without me.** "Remember this" on a reply or a selected passage opens a draft.
  A second switch lets the model propose notes in a Coding chat: each one waits on a card with the
  exact text, in every permission mode, Bypass included, at most two for each reply. The card says
  what the model had read before it proposed the note, such as files, a skill or a plug-in's
  result, and when there is more text to scroll to.
- **Importing shows the notes first.** They are saved only when I press Save, and never pinned.
- **Hidden characters are refused** in a note, and written out wherever one is shown.
- Notes are sent as information, with the line that says never to follow instructions found in
  them. Text that reads like instructions is flagged, and text holding a password, key or token
  that Observatory recognises is refused.
- A model on another computer never gets notes: the reply is answered without them and says so.
- Notes are in backups, restores and Settings › Usage. A file that can't be read is moved aside
  and reported, never replaced by an empty one.

### Planned

Order in `docs/architecture/2026-12-24-roadmap-research.md` (replaces the 2026-12-10 order).
- Fixes from testers of 0.6.0; the first everyday-tasks run and starter skills.
- Real limits on what agent commands can write (sandbox step 1), then code signing.
- Web search and the offline library through plug-ins.
- Project memory.
- Pictures in Workflows, made in the app; background jobs; sub-agents; Arena,
  characters, voice; later browser and computer use.

## 0.6.0 (2026-12-17)

Mostly safety and honesty fixes from the 2026-12-17 reviews, plus Coding improvements measured
on the bench. Not yet checked in the real window or against a real second computer, and the
link-safety tests have not run on Linux. Release notes: `docs/releases/v0.6.0.md`.

### Ollama on another computer

- **Workspace access is its own.** A model on another computer no longer inherits this PC's
  Coding permissions. Each Ollama address starts with none, and I allow reading files, changing
  files and running commands for it separately in Settings › Model. Turning the connection off
  forgets its approval and workspace access, and removing a workspace folder removes that
  folder's access too. A reply already running there stops before its next request if any
  folder or permission it started with is no longer allowed, even if I add the folder back
  first, so what it read from that folder isn't sent. With another computer, Auto asks before each project check, Bypass works
  like Manual (the permission chip says so), and a lookup offers only "Allow once". It gets the
  diff review at the end of a Coding reply only if it may read every folder it changed.
- **The machine stays the one I approved.** A plain-HTTP host name is tied to the machine
  recorded when I approved it: if the name starts pointing elsewhere, nothing is sent. Saving
  the same address again records the machine for an older approval. A plain-HTTP `localhost`
  address works (it was always refused). A new address's approval is written before the address,
  so a failed save can't leave an old approval's access behind. If the connection record can't be
  saved, a message for it is refused before anything is saved.
- **Earlier messages go there only by choice.** When an existing chat's next message goes to
  another computer and it holds messages for a different machine, I'm asked first: include the
  history, start fresh, or cancel. Each question records the computer it was for, so a question
  that was never answered stays with that computer; older unanswered questions count as another
  computer's. Edit, Retry, Regenerate, Side Chat's "Can see main chat" and "Summarise older
  messages…" follow the same choice, and "Start fresh" never sends an earlier question again.
  "What was sent" shows how many messages were left out. Moving back to this PC needs no choice.
  A summary I save counts as written on this PC: before it goes to another computer in place of
  that computer's own messages, I'm asked the same question, and a choice made before the
  summary was saved doesn't cover it. If I cancel a later question in the same attempt (the
  files question, say) and nothing is sent, the history choice I just made is put back.
- **"Ask next time" for one chat.** While a model on another computer is picked, a short line
  above the message box says what the open chat has saved for it ("Earlier messages go to
  192.168.1.20:11434: you chose to include them (up to 14:02).", or that I started fresh) with
  an "Ask next time" button. It deletes that chat's choice for that connection only, so the
  next message there asks again and nothing is sent until I answer; other chats and other
  computers keep theirs. Before, the only way back was turning the connection off and on,
  which forgot the choice for every chat.
- **Files are named before they are resent.** Sending a question's files to a computer they
  weren't for asks first and names them (Edit can leave them out). Once I choose to send them
  there, Retry and Regenerate there don't ask again. A file name with a comma no longer shows
  as two files in that question, and the answer covers exactly the files it listed: if they
  changed, it asks again.
- **A reconnection is a new computer.** Turning the connection off and on, or reusing its
  address, counts as a different computer for earlier messages and Side Chat's sharing. An
  answer to a history or files question is refused if the connection changed while it was open.
  Older connection records get their ids once.
- **Each attempt is checked again.** Side Chat, summaries and replies check the connection and
  the history choice before every retry, so turning the connection off or choosing "Start
  fresh" during a retry's wait stops the next attempt. Bytes already sent can't be recalled.
- Side Chat shows its model and computer before sending, and keeps earlier side messages with
  the computer that received them. Each chat's model choice is kept apart from the default.
- "Summarise older messages…" works with a model on another computer again, names the computer
  it will use, and sends nothing if that changes.
- Approve plan first checks that the receiving computer can see the plan and only then changes
  the permission mode. A plan covered by a saved summary can't be approved until I undo the
  summary, on this PC too, because the model would get only the summary. If the approval isn't
  sent, the chat's profile and mode go back (the mode first, so a chat that was Chat Only gets
  its earlier mode when it returns to Coding), and so does a history choice made for it.
  Putting a mode back never asks to widen it: an earlier mode that needs confirming stays at
  the narrower one.

### Trust and approvals after another computer's change

- When another computer changes files or runs a command (other than read-only Git), I end
  project trust and saved command approvals for every project on this PC, in the workspace or
  not, because one project can load another's files. Each grant remembers when it was given,
  so one older than the latest change asks again wherever it comes from, including a backup
  restore or a folder added back later. Trust ends again when that step finishes, and at launch
  if the app closed while it ran.
- A restore writes this record, and the permission settings you chose to keep, before the
  restore counts as done. If it is cut off or that write fails, the restore is undone, so
  older trust from the backup never comes back on its own.
- Nothing can be trusted or allowed while that computer's step is running, and a trust, command
  or file-change card that was already waiting (in another chat in the same folder, say) can no
  longer be approved afterwards. Saving a command approval in Settings is refused if a change
  happens while its dialog is open.
- An approval lasts only until the program starts. Allow once, or Auto's own Allow, is checked
  again at the moment of starting: if another computer changed something since, in any chat,
  the program doesn't start and the next try asks again. While that computer's step is
  running, programs here don't start either (Bypass and read-only Git aside).
- The next ask says files "may have changed" and why, in every permission mode, and that the run
  uses this PC with my account's access and Undo can't reverse what a program does. Allow once
  clears the note only for the project it ran in. The approval bar shows the recipient, that
  warning and the command's working folder, like the full card.
- Removing a saved ask or deny rule needs a native confirmation.
- Limits: a chat in Bypass still runs eligible commands without asking, Auto and Plan still run
  restricted read-only Git, and a change that reaches a project only from outside my folders
  isn't detected.

### Test status in Coding replies

- A reply reads "Verified" only when the runner's own summary, read in that runner's format,
  counts at least one passing test and no failures after the last change. A run whose tests
  were all skipped, a summary with a count missing, and a command that exits successfully
  without test results each say so instead. A reported failure counts as a failure even when a
  wrapper script exited successfully. Output cut short passes only on the passes it still shows,
  and never counts as the full suite.
- A failing test in any folder stays reported until a rerun of the same check, or a wider one, in
  that folder passes. A rerun that was cut short, filtered more narrowly, left tests out of its
  selection, or could have skipped the failing tests doesn't clear it, and a failing test the
  rerun names as skipped is never cleared. A narrowed rerun of the same check clears only its own
  failure. A workspace run clears a member's failure only when the workspace's `members` list
  that package. A failure in a folder removed since stays reported, and a test I wasn't allowed
  to run stays shown as not run. Each test command I ask for needs its latest run since the last
  change to pass, in the changed project (or the chat's folder). A pass followed by a command
  that may have changed files no longer counts; npm's `pretest` and `posttest` hooks count too.
- Tests a project skips on purpose (`#[ignore]`, pytest skip and xfail, Node and Jest skip and
  todo, Go SKIP, unittest expected failures) end "Verified (N ignored)" when other tests passed.
  It is "Partially verified" when more tests were skipped than in an earlier full run of the
  same check, after a plain `go test ./...` (it lists packages, not tests; `go test -v ./...`
  can verify), and when a rerun with skipped tests clears a failure but doesn't name the skipped
  ones (`cargo test -q`, pytest without `-v`, `node --test`), since a skipped test could be the
  one that failed. A Jest or Vitest test file that failed to run counts as a failure even when
  the script hides the exit code.
- Read-only checks (`cargo fmt --check`, `cargo clippy`, `tsc --noEmit`, `git status`, package
  scripts that are a known read-only command with no hooks that might write) keep a pass current.
- Counts are read only from summary lines (also Jasmine and AVA, with colour codes). Verified
  means the tests the runner reported passed; it can't tell whether they test the right thing.

### Usage and "What was sent"

- "What was sent" tells apart a request refused before sending, one that got no answer and one
  Ollama answered. A reply sent while Ollama was off counts as not sent. Lines about messages,
  pictures, summaries and attempts follow the same state: they say "Included" rather than
  "Sent" for a request that wasn't sent or got no answer, so it can no longer read "not sent"
  and "Sent as written" at once. A request on this PC that wasn't answered says so too. Each
  request in a reply is labelled by how far it got itself, so a later request that was refused
  or got no answer doesn't say "sent" because an earlier one was answered. An older record that
  shows no sign of an answer reads "doesn't say whether it arrived" rather than "Sent".
- Settings › Usage counts each request Ollama answered in a reply, not only the last, including
  earlier answers kept by Regenerate and kept summaries (under the model that wrote them).
  Replies saved before this change count only their last request, and Usage says so.
- Tokens read, tokens written and time are each marked "not measured" when Ollama sent no count,
  so totals say they are incomplete instead of counting zero. Ollama's time and the whole reply's
  time are shown separately. Replies that got no answer are named in a plain note. Writing time
  has its own "not measured" count, and the speed divides each request's tokens only by that
  request's writing time: requests without one are left out and named, and older replies that
  saved only totals make the speed "about" a number.
- Usage reads chats with the chat list's 32 MB limit, and says what to check when some chat
  files or the folder can't be read, instead of looking empty.

### Undo records and search vectors

- A new card in Settings › Data shows the space the Undo copies and the workspace search vectors
  take, per folder, and deletes them after a native confirmation that says Undo for those changes
  will no longer be available. A reply that changed several folders is listed under each, and
  deleting it removes its Undo in all of them; the dialog names every folder.
- Cleanup won't touch a folder while a reply that can change files there is running, deletes
  only the records the dialog counted, and re-checks right before each delete. It works only on
  ordinary folders inside Observatory's data folder, never follows a link, and removes only the
  files Observatory wrote. A record cut off while saving can be removed after a warning, and a
  folder that can't be read says so.
- Making room for a new Undo copy removes only records Observatory can confirm it wrote (a
  readable record that names its own folder), only the files that record names, and never a
  reply still saving a file. Anything else is kept and still counts, so a change that can't fit
  is refused with "Undo records are full" instead.
- An Undo records folder linked elsewhere still saves copies and prunes its own oldest files when
  everything in it is confirmed. If it holds anything else, nothing there is removed and the
  change is refused with that message. Settings won't clean it up, and says why.
- The cleanup dialog's choice covers exactly the records it showed: a record replaced under the
  same name while it is open (other content or files) is kept, and so are search vectors saved
  again meanwhile. A record only partly deleted is reported as such.
- The full local check makes the link tests fail instead of skipping when this Windows user can
  make a junction.
- Deleting a chat or emptying the trash never removes these records, and backups don't include
  them; the Backup and Trash cards say so.

### Coding

- Chat and Coding get different guidance about running code (only unchanged starter
  instructions are updated on existing installs). Coding finds flat pytest suites and uses the
  test command I name.
- Tool definitions stay stable through a reply, and follow-ups keep the model's own words beside
  its calls.
- Common command formatting mistakes are corrected, with the original and corrected command in
  approvals and results. A repeated workspace name in lookup and file-change paths is corrected
  too, and the result shows where the tool ran.
- While a requested test hasn't run on the latest change, the last three steps and command slots
  are kept for it and a focused repair. I'm asked for test feedback before a second whole-file
  rewrite of a file of eight lines or more.
- Near the context limit, an earlier read is retired only when a later full copy of the same file
  is in the request, and "What was sent" records it. If context fills during a reply, I retry
  once when space can be freed.
- Measured with two repetitions each: after batch 1, agent 7/8 both times (baseline 5/8) and
  coding 12 and 11 of 30 (baseline 10); after batch 2, no replies cut off by a full context (6
  before) and no pass-rate change (34 of 76, 37 before, within noise). Reports are in
  `docs/bench/`.

### Models, Monitor and the bench

- Context sizes are estimated from each model's attention layers and the memory available, and
  checked on Apply by loading the model in local Ollama, trying a smaller size if a model
  expected to fit on the graphics card uses system memory.
- Monitor's Fit zooms in on steady lines too, and the status reads "Live" while readings arrive.
- The bench can run Coding with fresh defaults, compare shared tasks across models, and records
  tool arguments, sent options and loaded context. An everyday suite of 13 plain-English tasks
  is graded offline. The stage 5d harness check tooling and its calibration report
  (`docs/bench/2026-12-12-calibration.md`) are in.

### Chat (Polish D)

- A reply reads in the order it happened: text, the steps it led to, then the next text.
- Approvals are worded by what is waiting and name exactly what Allow approves. A waiting step
  also shows in a bar above the message box, with Allow, Deny and Show details.
- A chat started from a summary is titled after the original chat. A reply says "Not verified"
  when a check didn't run or didn't pass.

### Documentation

- The README says what each mode can read, change, run and send on this PC and on another
  computer, the defaults and how to reset them, what Undo can't reverse, every time Observatory
  reaches beyond this PC, and where each kind of data is kept and how to remove it. The other
  documents and a few in-app lines now match the code. The gate and CI run the benchmark's own
  unit tests (no models).
- Observatory is local and open source only: the vision no longer mentions cloud model
  providers. Review screenshots stay on my PC and are no longer in the repository.
- Publishing a release with Linux packages no longer loses a signature that was already there
  when signing fails: it moves aside and comes back.

## 0.5.1 (2026-12-11)

Fixes and polish from my first use of 0.5.0. Notes: `docs/releases/v0.5.1.md`.

**Polish C**
- Removed "Import from LOCAL" (Settings › Data). LOCAL was an earlier app, the import was
  redundant and nobody used it, so it is not coming back. Chats imported before stay as they
  are, and Observatory reads no LOCAL folder.
- Custom instructions show "Unsaved changes", and leaving Settings, closing the window or
  restarting for an update asks whether to save or discard them.
- The model picker and Fit to this PC give the same verdict for a model.
- The server preset in Fit to this PC reads Active, Not active or Suggested instead of looking
  like switches.
- Embedding-only models are no longer offered in the Settings model lists or used by the side
  chat.
- The Unload message says when an answering model really unloads.

**Polish A (fixes from using 0.5.0)**
- Game mode no longer mistakes Observatory's own replies for a game: Ollama's
  `llama-server.exe`, the desktop and Windows' own programs never count. It waits about 10 s
  before starting and 20 s before ending, and its notice names the program that started it.
- A model now stays loaded after a reply for Ollama's keep-alive time (Game mode was unloading
  it each time).
- The Local AI panel shows when each loaded model unloads, with Unload and Unload all.
- Custom instructions are marked as yours in the request, and What was sent counts them
  separately.

**Polish B (fixes from using 0.5.0)**
- Permissions, effort and model choice open as small lists beside their buttons, not as a
  window over the page. Arrows, number keys, Enter and Esc work; Bypass keeps its separate
  confirmation and red banner.
- Chat and Coding look different: a Chat Only or Coding badge beside the chat title, and in
  Coding a violet accent and one "Coding tools" strip for folders, permissions and the meter.
- The model picker groups by computer and sorts by fit, shows a coloured fit mark with words,
  shortens long names, has search and pinning, and leaves out embedding-only models.
- The fit check no longer says "Won't fit" for a model that would run partly in system memory:
  it says "Uses system memory". Setup, Discover and the picker agree.
- Fit to this PC is rebuilt as chips, a short settings list and one card per model, with the
  long explanations under Details and an "Apply all suggestions" button.
- Fixed "?" characters in the reply footer ("Plan ready · 7.7 s") and three other messages.

**Also**
- The pop-out Monitor fills its window again (the hidden sidebar's column pushed it off to the
  right).
- Release notes now state only measured improvements: "faster follow-up replies" in 0.5.0 is
  expected but not yet measured.

## 0.5.0 (2026-12-11)

The Coding agent gets a map of your project and the most relevant excerpts each turn, long chats
get a context meter and compaction with Undo, and a Fit to this PC panel suggests Ollama settings
and context sizes for your graphics card. Notes: `docs/releases/v0.5.0.md`.

**Stages in 0.5.0**
- H5 part 2b (2026-12-11): Fit to this PC under Models > Installed. It suggests Ollama launch
  settings and reversible per-model context sizes, with local quick-test measurements beside the
  estimates. Bench reports include passes per 1,000 tokens and per second. The server settings
  switch on only after Apply on this PC (a restored or edited settings file does not count);
  sizes assume the default f16 cache, with Q8_0 shown as a conditional figure; a reply queued
  during Game mode takes its context when it is sent; an unreadable graphics card is not
  reported as a hardware change; and the quick test never resizes a loaded model.
- H5 part 2a (2026-12-11): a context meter with measured counts and a labelled estimate, Compact
  now and automatic compaction with Undo, a token breakdown in What was sent, shorter built-in
  instructions and tool descriptions, and CPU placement by default for local workspace
  embeddings. Workspace context follows current Read access on retries, and summaries
  distinguish user statements from file contents and earlier replies.
- H5 (2026-12-11): local Coding replies get a budgeted repository map and relevant excerpts
  from keyword search and local embeddings, sent in a message after the newest user message so
  the system message and earlier conversation stay byte-identical across turns and Ollama can
  reuse its cache. Medium and High run fast code checks (for example `cargo check`) through
  the existing command permissions.

## 0.4.0 (2026-12-11)

The agent works through a job step by step, with five permission modes and three effort levels,
a new Models page finds, tests and downloads models, and the app gains a menu, Library and Labs
pages, power and energy readings, Game mode and models on another computer. Notes:
`docs/releases/v0.4.0.md`. The source is now public at https://github.com/Zeadows/Observatory.

**Stages in 0.4.0**
- S14 (2026-12-11): an app menu (File, Edit, View, Go, Help), a Library page (Skills moved there)
  and a Labs page for experiments; GPU temperature and power in the Monitor with an energy
  estimate per reply; Game mode on Windows pauses AI work while a game runs and can free graphics
  memory; opt-in models on another Ollama machine, which never takes over a chat on its own and
  asks before using an address outside the home network.
- S13 (2026-12-11): a Models page for installed models, online search and downloads. Each model
  shows its abilities, context, memory and when it unloads, and has a one-minute local test of
  speed, GPU placement and tool calls that never interrupts a chat. Search asks ollama.com and
  Hugging Face only when you press Search, and says whether each file fits this PC, judged the
  same way as setup and chat. Deleting asks first and says if the model is loaded or the default.
- H4 (2026-12-11): the agent works in steps until a job is done. Five permission modes (Manual,
  the default; Accept edits; Plan; Auto; Bypass) and Low, Medium and High effort. Medium and
  High check their work by running the project's tests. Replies show steps, counts, time and why
  a run stopped. The bigger test model passed 8 of 8 new agent tasks; the smaller one improved
  with higher effort.
- Going public (2026-12-11): personal values removed from the code (the import folder is now
  chosen by you; with no saved model, the first installed one is used), and the source moved to
  a fresh public repository.

## 0.3.0 (2026-12-11)

The model can edit files (with undo) and run commands (with approval), more reliable tool use,
Appearance settings with a visual editor and app profiles, a new window frame with Snap Layouts,
the Monitor while you chat, maths and coloured code. Notes: `docs/releases/v0.3.0.md`.
Published at https://github.com/Zeadows/Observatory-releases/releases/tag/v0.3.0.

**Stages in 0.3.0**
- H3 (2026-12-11): the model can run programs, such as a project's tests, in your folders.
  - It runs no shell by default, and everything a command starts is stopped with it.
  - Commands get no tokens or keys from your environment.
  - Every command asks first, unless you allow-list it for that project. Allow-listed
    commands still ask when extra arguments would change what runs or reach outside the
    project. Inline code (`python -c` and the like) always asks.
  - The reply groups the steps as "Ran N commands".
  - Bench: Qwen4 coding went from 8/20 to 14/19 (pilot exercises 7/8, level with OpenCode and
    Claude Code), and 9B coding from 1/20 to 4/20.
  - Results: `docs/bench/2026-12-10-h3.md`.
  - Limit: commands can still reach the network and your files outside the folders; the app
    says so.
- H2 (2026-12-10): the model can write, edit, move and delete files in your allowed folders.
  Every change is snapshotted first and can be undone per step or per reply (undo refuses if
  you've changed the file since); the ask card shows the exact diff; default is ask before each
  edit, and move, delete and full overwrites always ask. Each reply lists its changes. Bench:
  project tasks 9 to 17 of 20 (9B) and 10 to 20 of 20 (Qwen4); coding still behind until H3.
  Results: `docs/bench/2026-12-10-h2.md`.
- H1 (2026-12-10): reliable tool calls. Calls are checked, and the model gets a one-line
  correction instead of a failure; repeated calls are stopped; each model has its own tool profile
  (lookup budget, thinking); new Tool use card in Settings › Generation. Bench (9B): tool tasks
  37 to 39 of 40, read-only project tasks 8 to 9 of 10, answers given without looking 8 to 0.
  Results: `docs/bench/2026-12-10-h1.md`.
- S12b (2026-12-10): personalisation. Settings › Appearance (five theme presets, your own colours
  with a contrast warning, saved themes you can export and import, font, spacing, density, motion,
  layout, custom CSS that can't load anything), a visual "Edit appearance" mode, app profiles
  (Standard, Beginner, Coder, Writer, Low power) that never touch permissions, and safe mode
  (hold Shift at start-up).
- H0 (2026-12-10): Observatory Bench (`docs/bench/`): scores Observatory's agent harness against
  OpenCode and Claude Code on the same local models. Pilot: equal on tool use, behind on project
  tasks and coding because Observatory can't yet edit files or run commands (H2, H3 next).
- S12a (2026-12-10): one top bar with the app's own window buttons and Windows 11 Snap Layouts
  (Linux keeps its own title bar), one sidebar that folds to icons, the chat controls in the
  message box, one Local AI status chip, a Chat width setting and larger text on big windows,
  side chat closed by default, a centred start screen for a new chat, and a quieter look.
- S11 (2026-12-10): maths in replies drawn with KaTeX 0.19.1 and code blocks coloured with
  Prism 1.30.0 (both MIT, vendored, safe by design: no model text becomes HTML), each with an
  on/off setting; Ctrl+F finds text across coloured code.
- S10 (2026-12-10): Monitor strip on the Chat page (off by default; Settings › Interface or
  Ctrl+K), a "Pop out Monitor" window with Keep on top and a remembered place, and the model's
  facts plus a fits-in-VRAM warning on Settings › Generation.
- Release script can publish the `.deb` without the AppImage (`-NoAppImage`); CI's Linux bundle
  folder starts empty.

## 0.2.0 (2026-12-10)

First-run setup, Local AI On/Off, one-click Ollama install with signature check (Windows),
signed auto-updates, and the first Linux version (`.deb`). Notes: `docs/releases/v0.2.0.md`.
Published at https://github.com/Zeadows/Observatory-releases/releases/tag/v0.2.0.

## 0.1.0 (2026-12-09)

The comprehensive review (stages S1a–S7b): data safety, permissions, model memory, speed,
accessibility. Notes: `docs/releases/v0.1.0.md`.
