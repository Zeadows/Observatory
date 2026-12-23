# Chat branching and agent replay (stage S15)

2026-12-24. This note settles the design before the build. The per-command details are in
[the chat contract](2026-12-09-phase2c-chat-contract.md).

## What was there already

Review stage S6a already kept the old version when I edited a question or regenerated the last
reply, and the message had a "‹ 2 / 3 ›" switcher. This stage builds on that data. It adds the
branch tree, "Try again" on every reply, per-branch undo rules, safety state that does not cross
branches, and replay.

## Data model

A chat is a tree. A message's parent is the message before it.

- `messages` is the **active path**: the conversation shown now. This has not changed.
- `branches` is a list of `{ parent, message }` with every message that is not shown.
- The versions of a message are the messages with the same parent, oldest first.
- When a tail is hidden, its entries go to the end of the list. The **newest entry for a parent**
  is therefore the continuation shown last. That is how the chat remembers the active branch at
  each branch point, with no extra field to keep in step.

Nothing is ever deleted by branching. Only Delete chat removes messages.

## Storage and migration

**The format does not change, and neither does its version number.** `branches` is an additive key
that builds since S6a read and write. Older readers keep keys they don't know and show the active
path. A chat that never branched has no such key, so its file stays byte for byte what it was.
Because of this there is no migration step to go wrong: the tests open chats in the current format,
save them, branch them and switch back, and compare the bytes.

Saves use the existing store: atomic replacement, the backup copy, the guard for damaged files and
the read-only guard for chats from a newer build.

Replay adds two optional numbers to each request in the request record (`textTo`, `thinkingTo`,
below). Older builds ignore them.

## What each feature does with branches

| Feature | What it does |
|---|---|
| Request to the model | Built from `messages`, so only the active path is sent. |
| What was sent | The record belongs to its reply and moves with it. A rebuilt body uses the active path. |
| Summaries / compaction | A summary applies only when every message it covers is shown. Otherwise it is kept, unused, until that branch is shown again. Edit and Try again inside a summarised part ignore it, also when deciding what a remote model may get. |
| Context meter | Counts the active path only. |
| History choice (remote models) | Bound to a message id. If that message isn't on the shown path, the choice doesn't apply and I am asked again. |
| Side Chat | "See this chat" sees the active path only. |
| Find in this chat | Searches the conversation shown. |
| Chat search | Also finds text in hidden versions, and the result says "In another version". |
| Export | Markdown writes the active path. The dialog offers "Include other versions" only when there are some. JSON is the whole file, so it always has every branch. |
| Import | Already kept `branches`; unchanged. |
| Delete chat, trash, backups | Work on the whole file, so every branch goes with it. |
| Usage | Counts every reply that ran, shown or not, once. |
| Attachments | Belong to the chat, so a file used only in a hidden branch is kept. |

## Files on disk and undo

**Switching never changes a file.** Files are shared by every branch, because there is only one
folder on disk.

Checkpoints are kept per reply, so each branch already has its own. New here:

- The chat shows a notice when a reply that is *not shown* made changes that are still on disk. It
  names the files and offers that reply's Undo, or the reason it can't be used. It comes from the
  Undo records, not from comparing the disk, so it says "may include".
- When a hidden version only ran commands, the notice comes once for each reply that ran them, not
  every session. The page remembers which replies it mentioned.
- Undo works by reply id, shown or hidden, and marks the reply wherever it is stored.
- **A change is refused** when a later change that is still on disk, made by a reply on *another
  branch line*, touches the same path or a folder around or inside it. The other change must be
  undone first. Two replies are on the same line when one comes before the other in the tree.
- This check is added in front of the existing ones. Proved records only, the hash comparison, and
  never removing a folder that holds files its record doesn't name all still apply, unchanged.
- When the other change's Undo record is gone, the change its saved reply lists still counts, and the
  refusal says it can't be undone safely.
- Undo of a hidden reply takes the chat's turn lock, so it can't run beside a reply that is changing
  files. Undo of a shown reply keeps the rules it had.
- A reply that never reached the chat file (its save failed) has no known branch, so only the checks
  on the disk apply to it.
- Commands an agent ran may have changed files that no checkpoint covers. The notice says so.

## Safety state

One rule: **when the shown branch changes, permission given in the conversation ends.**

| State | On a new or switched branch |
|---|---|
| "Allow for this chat" approvals | Cleared. I am asked again. |
| Bypass mode | Ends; the chat goes back to Manual. |
| Permission mode | Never becomes wider. Switching goes by the last reply shown, and only by that one: a stricter mode it ran in comes back, and a reply that names no mode counts as Manual. |
| Profile (Chat Only, Coding) | Never becomes wider. Switching to a branch whose last reply had no workspace tools makes the chat Chat Only again. Going back to Coding is my choice, with its confirmation. |
| Pending approval card | Edit, Try again and switching are refused while a reply is running, so a card can't outlive its branch. Answers are matched by the unique id of the step. |
| Plan approval | Works only when that plan is the last reply shown. |
| Remote history choice | See the table above. |
| Remote consent and workspace access | Belong to the address, not to a chat, so branches can't widen them. |
| "Always allow" rules and project trust | Belong to a folder and are visible in Settings; unchanged. |

The page says when approvals, a mode or the workspace tools ended.

A reply doesn't record *why* it had no tools. One written in Coding by a model that can't use tools
looks the same as a Chat Only one, so switching to it also gives Chat Only. That is the strict side.

"Allow for this chat" is stored only when the waiting card gets the answer, before its reply can go
on or end. So it can't turn up after another branch cleared the approvals.

If Edit or Try again is refused after the new branch was saved, the page reads the chat again and
shows what the file has.

## Try again and edit

- **Edit** works on any of my messages, as before.
- **Try again** (it was "Regenerate") is on every reply, not only the last. It keeps that reply and
  everything after it as a branch and answers the same question again.
- Both are refused while a reply is running in the chat.

## The branch tree

A panel on the right, in the same place as Side Chat (one at a time). The tree lists *branches*, not
messages: a run of messages without a choice in it is one row. Each row shows its first words, how many
messages it has, whether it is shown, and how many file changes it still has on disk. Choosing a row
shows that branch, including one several choices away. A chat with one branch has no button and no
switcher; if the panel is open it says there is one version.

## Replay

"Replay" on an agent reply opens its timeline in the same panel. It is built from:

- the saved message (thinking, text, steps, diffs, command output, verification),
- its request record (each request, the tools it called, the permission verdicts), and
- its checkpoints (which changes are recorded and which were undone).

Steps are in order, with a scrubber and Back / Next, and arrow keys, Home and End. It is read-only:
no command it uses can run a tool or change a file.

**Added to the record:** the saved reply joined the text and thinking of all its requests, so it was not
possible to say which thinking came before which tool call. Each request in the record now has
`textTo` and `thinkingTo`, the lengths of the reply's text and thinking when that request ended (in
JavaScript string units). They are
written when the request offered tools or was not the first, and left out otherwise.

Replay says so when a record is incomplete: no request record, a record that was trimmed to fit, no
per-request marks (older replies: thinking is shown once, at the start), and checkpoints that were
cleaned up.
