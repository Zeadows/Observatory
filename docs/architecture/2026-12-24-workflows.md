# Workflows, part 1 (Labs)

A node graph built into Observatory: boxes joined by wires, run on this PC. The canvas is
litegraph.js (MIT), so it handles the way people who use node graphs expect. The boxes, their
rules, the engine, the menus and the page are my own. ComfyUI and its frontend are GPL-3.0: I
looked at how they behave, and copied no code, styles, node definitions or text.

Part 1 is text work: models, knowledge, logic, asking me, files and chats. Part 2 adds images.

## Where things are

| Part | Place |
|---|---|
| Document, limits, reading and writing the format | `app/src-tauri/src/workflows/model.rs` |
| Box catalogue: sockets, settings, defaults, help | `workflows/catalogue.rs` |
| Socket types, wires, loops, order | `workflows/graph.rs` |
| Engine: order, cache, loops, pauses, live state | `workflows/run.rs` |
| What each box does | `workflows/boxes/` |
| Files on disk | `workflows/store.rs` |
| What a workflow can do, and the question before its first run | `workflows/review.rs` |
| Starter workflows | `workflows/templates/*.json` |
| Page and editor | `app/ui/js/workflows/`, `app/ui/css/workflows.css` |
| Canvas library | `app/ui/vendor/litegraph/` |

A box is three things: an entry in the catalogue (data), a small Rust function, and at most a small
piece of drawing. The page gets the catalogue from Rust, so sockets, settings and limits are written
once.

## The file format

One JSON object, the same on disk and in an export:

```
{ "format": "observatory-workflow", "version": 1,
  "id", "name", "description", "createdAt", "updatedAt",
  "boxes":  [{ "id", "type", "x", "y", "w", "h", "title", "collapsed", "color", "settings": {} }],
  "wires":  [{ "id", "from": ["<box>", "<socket>"], "to": ["<box>", "<socket>"], "point" }],
  "points": [{ "id", "x", "y", "parent" }],
  "groups": [{ "id", "title", "color", "x", "y", "w", "h" }],
  "view":   { "x", "y", "zoom", "snap", "minimap" } }
```

- Sockets are named, not numbered, so a new socket in a later version moves no wire.
- `points` are the bends I put in wires. They change nothing about the run.
- A half-finished graph can be saved. It is checked when it runs, and the boxes at fault are marked.
- A box of an unknown type is kept as it was read and shown as "Not available here". It can't run,
  and nothing about it is lost by saving. That is how a file from part 2 opens in part 1.
- A newer `version` is shown in the list and never changed.
- Limits: 5 MiB, 2,000 boxes, 8,000 wires, 500 groups, 200,000 characters in one setting, 8 levels
  of nesting. Numbers must be finite, ids short and plain. A file over a limit is refused whole.

### Values and socket types

`text`, `number`, `toggle`, `list`, `data` (JSON), and `any`. A text input accepts anything and
shows it as text. A data input accepts a list. `any` joins with everything, and is checked when the
value arrives. Everything else must match.

Some boxes have sockets that depend on their settings: `{{name}}` in a template or a prompt makes
an input called `name`, a switch has one output per case, structured output has one per field. The page
works those out as I type, with a small copy of the Rust rule. One fixture tests both, and Rust
decides.

## Running

- **Run** works from the output boxes backwards. Boxes that lead to no output are not run.
- Order follows the wires. One box runs at a time: one graphics card holds about one model.
- **Cache.** Each box has a key: its type, its settings and the hashes of what came in. The same key
  gives the same outputs without running. File and Folder look again in every run, and
  when they find the same, what follows them is reused. Search knowledge also counts when its
  collections last changed, and a model box which model it asks and, for Ollama, that model's digest, so a
  model pulled again under the same name is asked again. A server of my own gives no digest. It is kept in memory, bounded, and gone when the app closes. A
  box that asks me something is never cached. Nor is one that writes: Save to file and Send to chat do
  so in every run, also when nothing changed, because what they wrote before may be gone.
- **Run from here** runs that box and what follows it again. What comes before it uses the cache.
- **Branches.** A box after If, Switch or Classify whose branch was not taken is *skipped*, and so
  is all that needs it. Merge takes the first input that arrived.
- **Loop.** Wires may not go in a circle, except back into a Loop box's `result`. What is reachable
  from its `item` is its body, and runs once per item, up to its limit (20 unless changed). Loops can
  nest. Two loops that share boxes without one being inside the other are refused.
- **Limits for one run**, so a loop that got out of hand ends by itself: 500 requests to models (an answer
  used again is none), 50 new chats, 500 files written or texts added to a chat I chose, 50,000 boxes
  started, 256 MB on the wires. They are fixed numbers in `run.rs`, not settings.
  Reaching one ends the whole run (`Fail::Limit`), also in a loop set to leave failed items out.
- **Patterns.** "Find a pattern" and If use Rust's `regex`, which never backtracks: one match takes at most
  the length of the text times the size of the pattern. Finding every match can take that long for each
  of them. So the text may be 1 MB at most, the pattern's program too, and the search runs on its own
  thread: Stop ends the box at once, and so does a limit of 10 seconds. One search that was given up may
  go on for the match it is at; the next search waits for it, says so on the box and gives
  up after 10 seconds too, so there is never more than one. A pattern may have 2,000 characters and 32 groups.
- One run at a time. It has its own thread and does not need the page. Coming back shows its state.
  Closing the app stops it. Game mode pauses it before the next request, as it does the agent.
- Each box shows waiting, running, done, reused, skipped or failed. Text streams into the box.

## The editor

- The library's graph is the live state, drawn by my own subclasses (`wfgraph.js`). A document is
  read from it after each edit; undo keeps whole documents, so a step back is exactly what was there.
  While I type a `{{name}}` that has a wire, the wire stays on the canvas but in no document, and the
  step stays open until I am done. After a step back, that step is what was really loaded.
- Settings are drawn in the box. A click puts a real control over the drawn one (`wfinline.js`), so
  hundreds of boxes stay smooth. The side panel has the same settings as ordinary controls, the rarer
  ones, and a list for each input to choose what goes in: that is how to wire with the keyboard.
- Numbers and sliders take a drag; a drag anywhere else moves the box, a drag on empty canvas the view.
- The canvas is drawn when something changed, once per frame. An idle page draws nothing.
- Zoomed far out, a box is its name and a strip in the colour of how its run went.
- The Show box draws simple Markdown on the canvas; "Read all of it" shows it formatted.
- Large type scales the canvas with it; 100% is 100% of the chosen text size.
- A workflow opens whole if that is at least 60% zoom, else at a readable zoom where it begins. The
  starters stand in two rows and fit a canvas 700 px wide.
- Pasting into another workflow wires nothing to the boxes there, and a chosen file or folder has to be
  chosen again: a choice counts for the workflow it was made in.
- Saving follows an edit by 0.8 s, and never waits longer than 5 s. Looking around is saved too, without changing the date. When
  saving fails, the bar says so with "Try again", and leaving asks first.

## Safety

A workflow file is data from somewhere I may not trust.

- **Opening or importing runs nothing.** Importing drops every chosen file and folder: a path never
  comes from a workflow file.
- **Before the first run** of a workflow that was imported, or whose abilities changed, the app says
  what it can do: which models and on which computer, which files, folders and collections it reads,
  where it writes, whether it adds to chats, and how often its loops may do that. For a folder it says
  whether the folders in it count and which file endings. I say yes once. The answer is kept on this PC outside
  the workflow, covers exactly that list, and is not in backups or exports. Changing words in
  a prompt asks nothing; reading another folder, more of the same one, or going round more often does.
- **The model I agreed to.** Every model is looked up once before the question, and each request checks that
  it would still go to that model on that computer. If Settings changed meanwhile, the run stops there.
- **Paths.** A box stores the id of a choice. The system dialog runs in Rust, and the path stays there
  (`picks.json`). The workspace rules check it when chosen and again at each use: no secrets files,
  links, hard links, system or network folders, cloud placeholders. Reads and writes go through checked handles.
- **Save to file** writes only to the file I chose for that box. Each run replaces it, adds to it, or makes a
  numbered copy beside it. "Replace" empties the file and then writes it, through the one handle that was
  checked: a power cut in between can leave it empty or cut short. Writing beside it and swapping would avoid that,
  but the new file would not keep the old one's permissions and streams, and the shared file code
  never renames over a file that is there. Use numbered copies for something I can't lose.
- **Send to chat** adds a question in fixed words and the text as a reply, both marked with the workflow's name.
  A Quick asks chat is refused before the run starts, because a follow-up in the quick ask box is sent with what
  its chat holds. The box itself may call no Workflows command.
  The chat shows "From the workflow …" above it. A model gets the text and the name as marked data, since
  either may come from a file or from whoever wrote the workflow. Links in it ask before they open.
- **Memory.** "Remember this" on such a text says it was copied from a workflow, and a note a model proposes later
  in that chat lists "text from a workflow" as something it had read. Saved notes are never added to a
  workflow's model requests.
- **Text that came through a wire is data, not instructions.** Every value knows whether I typed it.
  Typed text is put into the prompt. Text from a file, a collection or a model is not: the prompt
  names it, and the text follows in one marked block, in the same words the chat uses for passages.
- **Another computer.** Boxes use the connections approved in Settings, to Ollama or to a server of
  my own, through the same check as the chat, made again before every attempt. Text from files, folders and collections is never sent there. A workflow that would is
  refused before anything runs, by following its wires, and again at the request by the value's
  own mark. Consent for files goes by folder and capability in a chat, and does not fit a graph yet.
  A server of my own on this PC counts as this PC.
- **No tools.** A box never offers a model tools, so no plug-in can be called from a workflow.
- **What was sent.** Every request is kept with its exact text, model, computer and counts, and can
  be read from the box that made it. After 12 MB in one run the texts are kept shortened, and say so.
- Nothing goes online.

## Stored on this PC

`<data>/workflows/<id>/workflow.json`, `run-<id>.json` for the last runs (20, bounded in size),
and `<data>/workflows/picks.json`. Atomic writes; a file that can't be read is renamed to
`*.damaged-<time>.json` and never replaced by an empty one. In backups, restores and Settings › Usage. The
page has "Delete all workflows". The answers to the first-run question are in
`<data>/workflow-reviews.json`, which is not in a backup. A restore on the same PC leaves that file and
my answers as they are; on another PC, or without the file, every workflow asks again.

The Show boxes of one run hold 8 MB of text together; after that they show the start of theirs. A record over
32 MB is shortened before it is written, so a backup, which takes files up to 64 MB here, never fails on one.
An import takes what can be saved, 5 MiB.

## Not in part 1

- **The coding agent as a box.** The agent's loop is part of a chat turn: its checkpoints, approval
  cards, undo and records all name a chat and a message. Running it from a box needs a chat of
  its own for each run, with the cards shown in both places. That is a stage of its own, and a
  shortcut would weaken the approvals. The engine is ready for it: a box may wait for an
  answer, stream, and list "runs the coding agent" as an ability.
- **PDFs in File and Folder.** The page's PDF reader does that work for Knowledge, and a run must not
  need the page. Put PDFs in a collection and use Search knowledge.
- Script, MCP, OSC and ComfyUI boxes, sub-agents, and running on a timer.

## What part 2 adds

A socket type `image` (a file in the run's folder, never bytes in JSON), boxes for stable-diffusion.cpp,
a picture in the Show box, and the MIT templates mapped to those boxes. The catalogue, wires,
cache and page need no change for that: a new type name, new entries, new functions.

## The canvas library

`@comfyorg/litegraph` 0.17.2, the last release of the MIT library before its work moved into a
GPL program. Later versions are not usable here. It loads when a workflow is opened, not before. Its own search
box, context menu, dialogs, panels and clipboard are not used: they build HTML from strings, use
`eval` for numbers or browser storage. The page replaces them.
