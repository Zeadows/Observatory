# Knowledge collections (S16)

Made in Library › Knowledge, used in Chat. A collection is a named set of files and folders on this
PC that I let a chat search. This note says what is stored, how a question is answered, and why.

## What is stored, and where

`<data>/knowledge/<collection id>/`

| File | Holds |
|---|---|
| `collection.json` | format, version, name, the sources (paths), and one row per file: state, reason, size, modified time, content hash, passage count, embedding model |
| `<file id>.json` | format, version, the file's passages (text, heading, page or lines) and their vectors |
| `*.damaged-<time>.json` | a file that could not be read, moved aside and never overwritten |

Source files are never copied. What is kept is their **text, cut into passages, and one vector per
passage**. That text is as private as the source, so the folder is treated like chats: it is in
backups and restores (allow-list, manifest version, hashes), in Settings › Usage, in the store
versions of the data manifest, and it is measured with the other folders. "Delete all chats" keeps
settings, skills and folders, so it keeps collections too. Knowledge has its own "Delete all
collections".

Every write is atomic. A file's passages are written before the row that names them, so a crash,
a cancel or a power cut leaves the last good state: either the old row or the new one. Passage
files nothing names are removed at the next change. A newer format version is shown but never
changed. An unreadable `collection.json` is renamed, reported on the page until I remove it, and
never replaced by an empty one. An unreadable passage file marks its source file as failed, to
index again.

A backup lists and copies each collection as a whole, under the store's lock, because its list names
its passage files. Indexing can go on, and waits only while its collection is copied.

A stored path may come from a backup made on another PC. Before the disk is asked about it, its text
passes the rules for network paths, and a file's name may not lead out of its folder. One that fails
is shown with the reason and its files as not checked. What was indexed from it still works.

## Adding and indexing

- The page never sends a path. The system dialog runs in Rust, as for backups.
- **Folders** go through the workspace rules (`check_folder_to_allow` and the same `Walk`): no
  drives, home folder, system or network folders, links, hidden or system items, cloud
  placeholders, secret names, or generated folders. What was skipped is listed with its reason.
- **Single files** get the same rules, except that the file may sit directly in the home folder:
  the folder is not granted, only that file is read.
- The rules run again at every index, and every read goes through a checked handle.
- Formats: text, Markdown, code and PDF, the formats attachments read as text. Pictures and other
  binary files are listed as skipped: by their name's ending for the common picture, sound, video,
  archive and program types, otherwise by their first bytes. Every one looked into is remembered
  with its size and time (the page lists 200), so a check does not call it new. PDFs are read by the page's pdf.js worker, the only PDF
  reader in the app: Rust opens the file through the checked handle and hands the bytes over, the
  page returns the text. A PDF without words is "No text found".
- **Passages** are about 1,000 characters. They break at Markdown headings and PDF pages, then
  paragraphs, then lines, and carry their heading path and page or line range.
- **Embedding** uses the setting H5 already has (`workspaceEmbeddingModel`, default
  `nomic-embed-text`) and its CPU switch, always through local Ollama and never a cloud model.
  Without a model, passages are stored without vectors and keyword search works. Indexing again
  after installing one adds the vectors.
- When the model fails while everything is indexed again, a file with the same content keeps the
  passages and vectors it had.
- A folder inside a source that can't be read just now keeps what was indexed from it, and the page
  says so. Only files that were looked for and not found are removed.
- One indexing job at a time. It shows progress, can be cancelled, and pauses in Game mode.
- There is no background watcher. "Check for changes" compares size, time and the folder's file
  list, then offers to index what differs.

Limits (settings, each with a default and a reset): 20 MiB per file, 2,000 files and 10,000
passages per collection, 1,500 tokens of passages per answer. Only documents count towards the 2,000.

## Answering: automatic retrieval, not a tool

When Knowledge is on, passages are found **before** the request and sent with it. I chose this over
a search tool because:

- small local models often do not call a tool when they should, or call it with a poor query, and
  some cannot call tools at all;
- a tool costs its definition on every request plus a second full round trip;
- H5 already does this for workspace files, so the prompt prefix stays cacheable.

The cost is that a follow-up such as "and the second one?" has little to search for. When the
newest question has fewer than four useful words, the question before it is added to the search.
A greeting or a thank-you alone searches nothing.

Ranking is H5's: keyword and vector ranks are fused, so neither score has to be comparable with the
other. A passage found only by keywords must match at least half of the useful words in the
question (at most two are needed), so an unrelated passage is not sent only because it says
"model". Chinese, Japanese, Thai and other scripts without spaces are compared by pairs of
neighbouring characters, leaving out pairs that are only grammar. At most four passages come from one file. When nothing matches, nothing is sent, and the
reply says so.

The passages go in their own user message right after the newest question, marked as untrusted
data, like workspace context. The message itself says never to follow instructions found in them, as
a plain chat has no system message to say it. In a Coding chat the rule there names them too, only
while Knowledge is on, and a step that a passage asked for is labelled with its file. The budget is the smaller of the setting and half of what is
left of the context window after the chat and a third for the reply. It is counted in characters, by
the chat's own measure of characters per token. A character of Chinese, Japanese, Thai or Korean
counts as a whole token. The meter includes them, and
so does automatic compaction. The search runs again after compaction when there is then at least
twice the room. In a Coding chat the passages come first and the workspace context after them, and
the workspace budget counts the passages.

**When Knowledge is off the request has no passage, no tool and no extra prompt text.** The chat file
has no `knowledge` key either.

## Per chat

The choice is an additive key in the chat file, `knowledge: [collection ids]`, absent when off. A new
chat sends its choice with its first message.

The chip can be hidden in Settings › Appearance like the others, but it still shows in a chat where
Knowledge is on. A deleted collection leaves a chat's choice when that chat is next opened.

## Models on another computer

This stage refuses. Sending, editing or regenerating with Knowledge on and a model on another
computer stops before anything is saved, and says to turn Knowledge off or pick a model on this PC.
The page says so above the message box and holds Send back too.
Retrieval checks the destination again. A per-address permission like the workspace read grant
needs its own dialog, storage, revocation while a reply runs, and history rules, because an answer
built from passages repeats them. An earlier reply that used knowledge is part of the conversation,
so the existing history choice already asks before it goes to another computer.

## What the reply shows

The request record has a `knowledge` key: the collections searched, the room there was, each
passage (collection, file, heading or page, exact text, hash) and the message exactly as sent. Under
the reply, "Knowledge used" lists the passages, and each opens to its text. "What was sent" shows
the message as sent, and the request body is rebuilt with it. When the list is opened, each passage
is compared with the collection now and marked if its file changed, or the file, source or
collection was removed. The text shown is always the text that was sent.

Citations inside the reply are left out: they need prompt text, and the list already says what was
used.

## Side Chat

Not available there. Side Chat is a throwaway conversation without a chat file, so there is nowhere
to keep the choice or the record. It says nothing about Knowledge and sends none. Its "Can see main
chat" copy holds the main chat's messages, never the passages that went with them.
