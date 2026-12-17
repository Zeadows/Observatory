# Changelog

What changed in Observatory, newest first. Each stage adds a line here when it is merged; the
full detail of each stage is in `docs/HANDOFF.md` and `docs/review/2026-12-09/ledger.md`.

## Unreleased

- When another computer changes files or runs a command, I now end project trust and saved
  command approvals for every project, not only the one it touched, because one project can
  load another's files. That includes projects outside the workspace (a folder added back later
  asks again) and trust a backup restore brings back: each grant remembers when it was given,
  and one older than the latest change asks again. Trust is ended again when that step
  finishes, and at launch if the app closed while it ran; a restore can't undo that record.
  Nothing can be trusted or allowed while that computer's step is still running. A trust,
  command or file-change card that was already waiting (in another chat in the same folder,
  say) can no longer be approved afterwards, and the next ask says files "may have changed",
  including for projects that were never trusted. Allow once clears that note for the project
  it ran in, not for the whole workspace folder. Saving a command approval in Settings says so
  too, and is refused if another computer changes something while its dialog is open. The approval bar
  above the message box now shows the recipient, that warning and the command's working folder,
  like the full card. A lookup for another computer no longer offers "Allow for this chat",
  which was always refused, and the permission chip shows Manual (and why) when a chat set to
  Bypass uses a model on another computer.
- Each question now records which computer it was for when it is saved, so a question still
  waiting for its answer, or whose answer was never saved, stays with that computer: a Side
  Chat or a later Send to another computer asks before including it or its files. Older
  questions with no answer count as another computer's.
- Edit, Retry and Regenerate on another computer go through the same history choice, and
  sending a question's files again to a computer they weren't for asks first and names the
  files (Edit can leave them out). "Start fresh" never sends an earlier question again.
- Turning the other computer's connection off and on again, or reusing its address, counts as a
  different computer for earlier messages and for Side Chat's sharing. Older connection records
  get their ids once.
- "Summarise older messages…" names the computer the model list has for the model right now
  (never "this computer" for one it can't reach), and Rust sends nothing if that changes.
- Side Chat, summaries and replies to another computer check the connection and the history
  choice again before every retry, so turning the connection off or choosing "Start fresh"
  during a retry's wait stops the next attempt. Bytes already sent can't be recalled.
- Approve plan first checks that the computer receiving it can see the plan, and changes the
  permission mode only then. If the approval isn't sent, or the mode is only half saved, the
  chat's profile and mode both go back. The check alone never creates a chat.
- "Summarise older messages…" works again with a model on another computer (it always said to
  choose an available model).
- A history or files answer is for the connection the question named: if the other computer's
  connection is turned off and on while the question is open, nothing is saved or sent and you
  are asked again. Once you choose to send a question's files to a computer, Retry and
  Regenerate there don't ask again.
- If the other computer's connection record can't be saved, a message for it is refused before
  anything is saved, instead of being saved and then refused with its files marked sent.
- A plain-HTTP `localhost` address for Ollama on another computer works (it was always refused).
  Saving the same plain-HTTP host name again re-confirms it when its record never stored the
  computer, and the refusal now says to do that.
- Settings › Data checks that the Undo records and search vector folders are ordinary folders
  inside Observatory's data folder (not links) before listing or deleting anything, never
  follows a link, and removes only the files it wrote. A reply that changed several folders is
  listed under each, and deleting it names every folder that loses Undo. A record cut off while
  saving can now be removed after a warning, and replies that can't change files no longer
  block cleanup. A folder that can't be read says so instead of looking empty.
- "What was sent" now tells a request refused before sending, one that never got an answer,
  and one Ollama answered apart, and Usage counts only requests Ollama answered. Tokens read,
  tokens written and time are each marked "not measured" when Ollama sent no count, so totals
  say they are incomplete instead of counting those as zero; Ollama's time and the whole
  reply's time are shown separately.
- A reply sent while Ollama was off now counts as not sent, and older records that say a
  request was never tried no longer mark Usage incomplete. Replies Ollama never answered are
  named in a plain note instead of an "Incomplete" warning.
- An Undo records folder you linked elsewhere no longer blocks edits: copies are still saved
  there and only Observatory's own oldest files are removed to make room. Settings › Data still
  won't clean it up, and says why. Each delete re-checks the folders right before it happens.
- The Undo cleanup dialog no longer names other folders for records it is keeping because
  they are still being written.
- Coding's test status now needs real evidence. A test command that exits successfully but
  shows no test results says so ("succeeded, but its output did not show any test results")
  instead of Verified. A failing test in any folder stays reported until a full rerun of the
  same check in that folder passes; a rerun that skipped tests or was cut short, a default run
  after a failing named test file, and Node discovery after `node run-tests.mjs` no longer
  clear it. Every test command you ask for needs its own pass. `npm run lint` and similar
  scripts count as possibly changing files unless the script in package.json is a known
  read-only command. A reply no longer shows a warning next to "Verified": it has one final
  label, and older saved replies match passes by runner and folder.
- Follow-up to the test status fix. A rerun that names a few files (`pytest tests/test_a.py`)
  no longer clears a failure of the whole suite (`pytest`); only the same or a wider run does.
  A narrowed rerun of the same check (`cargo test parser`, `pytest -k one`) now clears its own
  failure, and a rerun with ignored tests clears one when the failing tests cannot be among
  them. A test command you ask for counts as done when that same command, or a wider one,
  passes. `npm run lint` counts as possibly changing files when its `prelint` or `postlint`
  hook might. Test counts are read only from the runner's summary lines (now also Jasmine and
  AVA, and with colour codes), so a log line like "2 passed validation" no longer counts.
  Older saved replies compare folders the way Windows does and accept `cargo test --workspace`
  above a member folder.
- Tests a project skips on purpose no longer stop a reply from reading Verified. A full test run
  whose only gap is ignored or skipped tests (`#[ignore]`, pytest skip and xfail, Node and Jest
  skip and todo, Go SKIP) now ends "Verified (1 ignored)", so this project's own `cargo test`
  can verify. It is "Partially verified" instead when more tests were skipped than in an earlier
  full run ("2 more tests were skipped than before"). Failures still need a rerun in which the
  failing tests could not have been skipped, and filtered or cut-short runs still do not count.
  A quiet `cargo test -q` that failed and then passed on a rerun now clears the failure when each
  test binary that ran before ran again with the same tests and no more ignored.
- Closed ways a test that was turned off could still read Verified. Plain `go test ./...` does
  not list skipped tests, so after a failure it now ends "Partially verified: go test doesn't
  list skipped tests; run go test -v ./... to confirm"; `go test -v ./...` counts as a full run
  and lists each test. A cargo test binary that crashed after it started is no longer taken for
  a build error. unittest's expected failures and unexpected successes count as ignored. Reruns
  that only add `-q`, `--offline`, `--locked`, `--color`, reporters and similar options are the
  same check, so they cannot reset the "more skipped than before" count, and one clean variant
  no longer hides a run that skipped more. Only a pass on the same files as the failure counts
  as its skip baseline. A test command you ask for now has to pass in the changed project, or in
  the chat's folder.
- Monitor: Fit now zooms in on steady lines too, so memory and VRAM show their small changes
  instead of looking the same. The status reads "Live" while readings arrive (the exact age is
  in its tooltip) instead of flicking between 0 and 1 s; it still says when readings go stale.
- The README now says plainly what each mode can read, change and run, on this PC and on
  another computer, what is sent, the defaults, how to reset them, what Undo can't reverse,
  every time Observatory reaches beyond this PC, and where each kind of data is kept and how to
  remove it. The architecture, roadmap and vision documents and a few lines in the app that
  still called Coding read-only now match what it does. CI also runs the benchmark's own unit
  tests (no models).
- When an existing chat moves to a model on another computer, I ask before sending its earlier
  messages there: include the history, start fresh with only new messages, or cancel. Earlier
  replies can hold file contents, folder paths and command output from another machine. The
  choice is checked where the request is built, and "What was sent" shows how many messages I
  left out. Moving back to this PC needs no choice.
- When another computer changes files or runs a command in a project, I also remove the saved
  command approvals for that project (and for programs inside the changed folders), so the
  next run on this PC asks. The trust-again card says that the run uses this PC with your
  account's access and that Undo cannot reverse what a program does.
- Saving a new Ollama address writes its approval before the address, so a failed save can no
  longer leave an old approval's workspace access behind to return without a confirmation.
- Side Chat's "Can see main chat" and "Summarise older messages…" follow the same history
  choice. With no choice yet, Side Chat leaves those messages out and offers the choice in
  its panel. Turning the Ollama connection off forgets the choices made for that address.
- After another computer changes a project, the next command on this PC says why it asks
  again in every permission mode, and it says "since you allowed this command" when the
  project only had a saved approval.
- Known limit: projects outside the changed folders (a sibling or linked project) keep their
  trust after a change from another computer.
- A Coding reply says "verified" only when the tests really passed after the last change.
  A failed test run stays in the reply's note until a rerun of the same tests in the same folder
  that covers at least as much passes, even if another test runner passed in between. Only
  `cargo test --workspace` at the workspace root also clears a failure in a member folder.
  A run that found no tests, a narrower run than the test I asked for, and a pass followed by a
  command that may have changed files no longer count. Read-only checks such as
  `cargo fmt --check`, `cargo clippy`, `tsc --noEmit`, `npm run lint` and `git -C <dir> status`
  keep a pass current. The warning in the chat uses the same result.
- Settings › Usage now counts every request a reply made, not only the last one, so a Coding
  reply that read files three times counts all three. Earlier answers kept by Regenerate count
  too, and stopped or failed replies are listed apart from finished ones. Replies saved before
  this change still count only their last request, and Usage says so. A request that never
  reached Ollama isn't counted. Summaries written to compact a chat count too, under the model
  that wrote them, while they are kept. Usage reads chats with the same 32 MB limit as the chat
  list, and when it can't read some chat files (damaged, too large or blocked) or the folder, it
  says the totals are incomplete and what to check, instead of looking empty.
- Settings › Data has a new card, Undo records and search vectors. It shows how much space the
  copies kept for Undo and the workspace search vectors take, per project folder, and can delete
  them one folder at a time after a Windows confirmation that says Undo for those changes will no
  longer be available. It won't delete a folder's records while a reply that can change files
  there is still running, and it only deletes the records the confirmation counted. Deleting a
  chat or emptying the trash never removes them, and backups don't include them; the Backup and
  Trash cards now say so.
- A model on another computer no longer inherits this PC’s Coding permissions. Each Ollama
  address starts with no workspace access, and I approve reading files, changing files and
  running commands for it separately in Settings › Model. Turning the connection off forgets
  its approval and workspace access. With another computer, Auto asks before each project
  check and Bypass works like Manual. Removing a saved ask or deny rule now needs a native
  confirmation. A plain-HTTP name stays tied to the machine I approved: if it starts pointing
  elsewhere, I send nothing. When another computer changes files or runs a command in a
  project, this PC asks again before running that project’s tests. Another computer gets the
  diff review at the end of a Coding reply only if it may read the folders it changed.
  Removing a workspace folder also removes its access for other computers.
- I keep each chat's model choice separate from the default. Side Chat shows the model and
  computer before you send. If the computer changes, I ask you to turn main-chat sharing on
  again and keep earlier side messages with the computer that received them.
- I use each model’s attention layers and the memory available on this PC to estimate context
  sizes. When you apply a size, I check it by loading the model in local Ollama when available
  and try a smaller size if a model expected to fit on the graphics card uses system memory.
- I can bench Coding with fresh Observatory defaults and compare shared tasks across models.
  The bench records tool arguments, sent sampling options and loaded context. I see both
  all-tasks and scored everyday pass rates, and shared comparisons flag differing run settings
  and unreliable intervals.
- In Coding, I correct an unambiguous repeated workspace name in lookup and file change paths
  and show where the tool ran.
- I measure everyday Coding with 13 plain-English tasks and independent offline grading.
  The loose calculator now needs evidence of a GUI and all four operations. A missing
  model-added dependency counts as a failed attempt.

**5e batch 2**
- In Coding, I correct common command formatting mistakes and show the original and corrected
  command in approvals and results, written as plain commands. A change that only fixes a
  value's type, or would leave nothing to run, is not shown as a correction.
- While files have changed and the requested test has not run on the latest revision, I keep the
  last three steps and the last command slots for that test and a focused repair. Once the full
  test has run on the latest revision, the hold ends. It comes back if another change happens.
  With no change and no requested test, no command slot is held back.
- I ask for test feedback before a second whole-file rewrite of a file with at least eight lines.
  Edits to small files are never counted as rewrites.
- Near the context limit, I retire an earlier read or file payload only when a later full read or
  whole-file write of the same file is in the request, so a small edit never removes the only full
  copy. What was sent records the retirements. If context fills during a reply, I retry once when
  I can free space.
- Measured with two repetitions: no replies cut off by a full context (6 before), and no change in
  pass rate (34 of 76 attempts, 37 before, within noise). Report: `docs/bench/2026-12-12-after-5e-batch2.md`.

**5e batch 1**
- Chat and Coding give different guidance about running code. Only the unchanged starter
  instructions are updated on existing installs.
- Coding finds flat pytest suites and uses named test commands. The reply reports whether
  the latest tests passed, failed, ran only part of the suite or never ran after the edit.
- Tool definitions stay stable through a reply, and follow-ups keep the model's own words
  alongside its calls.
- Bench results include the Ollama settings visible to the bench, the run's stop reason,
  the full last model response and changes to protected tests.
- Measured with two repetitions: agent 7/8 both times (baseline 5/8), coding 12 and 11 of 30
  (baseline 10). No run was marked verified while failing, and 86% of prompt tokens came from
  Ollama's cache. Report: `docs/bench/2026-12-12-after-5e-batch1.md`.

- Prepared the stage 5d harness check with native cache and first-token capture, task-level
  reliability, a verified 30-exercise Polyglot sample, run manifests and interleaved
  effort comparisons.
- Ran the harness check calibration (Medium, one repetition, 82 minutes): tool 19/20, project
  10/10, agent 3/8, coding 11/30. Most coding failures hit the step ceiling; seven claimed
  success over failing tests. Report: `docs/bench/2026-12-12-calibration.md`.

**Polish D**
- A reply reads in the order it happened: text, the steps it led to, then the next text.
- Step chips no longer stretch beside an approval card.
- Approvals are worded by what is waiting: a change, a command or a lookup.
- A waiting step also shows in a bar above the message box, with Allow, Deny and Show details.
- A chat started from a summary is titled after the original chat, not the summary text.
- A reply says "Not verified" when a check didn't run or didn't pass.
- The approval bar names exactly what Allow approves: the full path, and a move's destination.

**Planned** (order in `docs/architecture/2026-12-10-roadmap-and-placement.md`)
- S15, S16, then MCP plug-ins; harness stages for model routing, project memory, web search,
  sub-agents, browser use and computer use.
- Chat branching, knowledge collections, agent replay, Arena, quick-ask hotkey with background
  jobs; later characters, voice, Workflows.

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
