# Review 02: data integrity, storage, backup, recovery, migration and import

Discovery review, 2026-12-09, branch `phase0-tauri-spike` at `e840e44`. **Nothing here is
implemented.** Line numbers refer to that commit. Experiments ran on synthetic data in
temporary folders (scratch crate depending on `observatory-chats` by path). No real app data and
nothing in LOCAL's own folder was touched. `cargo test -p observatory-chats --locked --offline`
gives 44 passed.

## Current state

### What lives where

`%APPDATA%\com.zead.observatory` (`app.path().app_data_dir()`, `app/src-tauri/src/main.rs:148`):

| Path | Written by | Format / version |
|---|---|---|
| `chats/<24hex>.json` | `ChatStore` (`crates/observatory-chats/src/store.rs`) | LOCAL v1, `version: 1`, written byte for byte; Observatory adds `pinned`, `request` and extra stats keys |
| `settings.json` | `SettingsStore` (`settings.rs:367-442`) | LOCAL v1 keys plus `askBeforeLookup` and `interface` |
| `settings.damaged.json` | `settings.rs:429-431` | the last damaged settings file that was set aside |
| `uploads/<id>.json` + `<id>.<pdf,png,jpg,txt>` | `UploadStore` (`uploads.rs`) | LOCAL layout, `version: 1` in each description |
| `skills/CORE.md`, `skills/<group>/<name>/SKILL.md`, `skills/README.md` | `SkillStore` (`app/src-tauri/src/skills/store.rs`) | Markdown with front matter, no version |
| `skills-audit.jsonl`, `skills-audit.old.jsonl` | `SkillAudit::write` (`skills/session.rs:208-232`) | append-only JSON lines |
| `logs/observatory{,.1,.2}.log` | `applog.rs` (rotation `:149`) | text |
| `exports/*.md`, `*.json` | `chat/service/extras.rs:81-127` | user exports |

The WebView2 profile (localStorage: theme cache, `monitor.fitCharts`) is not in this folder.
It is Tauri's default WebView data folder (I did not verify the exact path).

### Write paths

All writes of JSON or Markdown go through one helper, `write_atomic` (`store.rs:504-527`). It
writes `<name>.<8 hex>.tmp` with `fs::write`, then calls `fs::rename` over the target and retries
up to five times (50 to 250 ms) on access-denied or sharing errors (`store.rs:531-536`). It
**never calls `sync_all`**, so the data is not flushed before the rename. Other write paths:

| Store | Operation | Lock | Evidence |
|---|---|---|---|
| Chats | create, update (send, edit, regenerate, rename, reply save), pin, delete, delete all, import | per-chat `ChatLocks`, **per `ChatStore` instance** | `store.rs:50-147`, `538-576` |
| Settings | `update` (settings save, model save, dev folders, skills switches, import) | one `Mutex` in a shared `Arc<SettingsStore>` | `settings.rs:419-441`, `main.rs:178` |
| Uploads | save (data file, then description), mark sent, delete, clean unsent, import | one `Mutex` **per `UploadStore` instance** | `uploads.rs:405-506`, `552-566` |
| Skills | save (new file, then remove the old one on rename), remove, CORE.md, seeding | `SkillStore` lock; seeding uses a temp folder and a rename | `skills/store.rs:571-620`, `726-749` |
| Audit log | append, rename to `.old` past the cap | own `Mutex` | `skills/session.rs:208-232` |
| Exports | `write_atomic` into `exports/` after an `exists()` loop | none | `extras.rs:108-119` |

Store instances: the chat service opens one `ChatStore` (`chat/bridge.rs:32`), the import
service opens a second (`data/import.rs:487`) and the side chat a third, read-only
(`side_chat/service.rs:192`). `UploadStore::new` runs in `ChatService::new`
(`chat/service/mod.rs:171`) and again in `ImportService::new` (`data/import.rs:488`). Locks are
not shared between these instances. Only `SettingsStore` is a single shared `Arc`.

### Races in one process

These are all safe today:

- Chat save, pin, rename, the reply save at the end of a stream (`turn.rs:475-479`): every one is
  a read-modify-write inside the per-chat lock of the **same** `ChatStore`. A second turn in the
  same chat is refused by `claim` (`chat/service/mod.rs:325-337`).
- Delete during a stream: `stop` runs first, then the delete. The reply save then finds no chat
  and drops the reply on purpose (`turn.rs:488-489`).
- Settings from several tabs: every save is a partial patch applied inside one lock
  (`settings/service.rs:362-377`, `:421-455`; `dev/service.rs:68-118`). No lost update.
- Side chat never writes chats.

### Damaged files

| Store | List / scan | Open | Surfaced to the owner |
|---|---|---|---|
| Chats | skipped silently (`store.rs:224-234`) | error "The chat file … is damaged" (`error.rs:47`) | only as a count on Settings › Usage (`usage.rs:180`, `usage.js:198`) |
| Settings | reads as defaults (`settings.rs:410-415`) | the next save moves the file to `settings.damaged.json`, **overwriting** any earlier one | no |
| Upload description | skipped in `all()` (`uploads.rs:509-528`) | error on `get`. In model input it shows as "no longer on this PC" (`uploads/service.rs:301-308`) | no |
| Chats over 32 MiB | counted as damaged (`store.rs:400`, `480-491`) | error | as above |

### Versions

- Chats: `version` is written as 1 (`chat.rs:29`) and **never checked**. `Chat::from_value`
  (`chat.rs:50-71`) accepts any object that has an id, a title and messages.
- Settings: `version` is copied from the file whenever it is a number (`settings.rs:152-157`).
  Everything else is cleaned to the v1 rules.
- Upload descriptions: `version: 1` is written (`uploads.rs:420`) and never read.
- Skills, the audit log and the `interface` key have no version.
- There is no migration code, no data-folder manifest and no snapshot mechanism.

### Credentials

None are stored. `settings.json` holds no keys, tokens or passwords (`settings.rs:30-41`,
`351-365`). Ollama is loopback with no authentication. Logs exclude message text and settings
values (HANDOFF "Log file"). Sensitive content does exist: chats, custom instructions, uploads
and the list of allowed folders. None of it is encrypted, which is the usual position for a
local app.

### Import from LOCAL (`data/import.rs`)

- **Read-only:** confirmed. The source is only listed and opened through `fs::read`,
  `read_dir`, `symlink_metadata`, `metadata` and `canonicalize`. No write call takes a source
  path. The test `import_copies_merges_is_idempotent_and_never_touches_the_source`
  (`import_tests.rs:224`) compares bytes and modification times.
- **Dry run:** yes (`preview`, `import.rs:531`), the same code with `dry_run`.
- **Duplicates:** detected by id only. An existing id is "already here" (`store.rs:340`,
  `uploads_import.rs:166`).
- **Checks before copying:** each file is checked before it is copied (link, size, parse, inner
  id matching the name). Checking and copying happen in the same pass, with no overall
  "validate, then commit".
- **Concurrency:** one import at a time (`try_lock`, `import.rs:542`). There is **no
  cancellation and no progress**: the command returns only when everything is done.
- **Security review fixes in place:** links refused (folder and files), chats capped at 32 MiB,
  descriptions at 1 MiB, data files at 20 MiB (checked by metadata), mode never imported,
  folders re-checked, `maxLookups` kept in 1–50, prompt preview shown. Ids are checked as 24 hex
  characters before any path is built, so an upload's `name` never becomes a path.
  serde_json's recursion limit (128) turns deep nesting into "damaged" (checked: depth 200 and
  100,000 are refused cleanly).

### Chat list

`list()` and `search()` call `read_all` (`store.rs:224-267`), which reads and fully parses
**every** chat file on each call. That is O(total bytes) per call. The page refreshes the list
several times per turn (`turns.js:83,123,151`) and after imports (`pages/chat.js:379`).
Settings › Usage parses every file again (`usage.rs:158-180`).

### Experiment results (synthetic data, release build)

| Experiment | Result |
|---|---|
| Two `ChatStore` instances on one folder, 2 × 200 appends to one chat | **400 updates reported OK, 202 on disk: 198 silently lost.** One instance: 400 of 400 |
| `list()` on 2,000 chats (163 MiB, 40 messages each) | 11.1 s on the first call (fresh files, most likely antivirus scanning), then 0.52–0.60 s warm. Reading the raw bytes alone took 0.21 s |
| `list()` on 1,000 chats (22 MiB) | 4.9 s first call; search afterwards 0.2 s |
| `<id>.json.deadbeef.tmp` left behind, store reopened | ignored by the list and **never removed** |
| `settings.json` with `version: 2`, `perModel` as an array, `maxLookups: 80`, `mode: "agent"`, then one save | written back as `version: 2`, but `perModel: {}`, `maxLookups: 10` and `mode: "chat"`. **A newer file is silently downgraded and loses data** |
| Chat with `version: 2` and an unknown structure | listed, and pinning rewrites it with no warning |
| Settings damaged twice, each followed by a save | `settings.damaged.json` holds only the second damaged copy |

## Findings

| # | Severity | Finding |
|---|---|---|
| D1 | **High** | **No single-instance guard.** Two app processes each have their own chat and settings locks. Proven: 198 of 400 concurrent chat updates were silently lost. Two processes can also run a turn in the same chat at once (the `running` map is per process), and the later save drops the other reply. Settings saves from two processes overwrite each other. Skills seeding and log rotation can also collide. |
| D2 | **High** | **No backup, no restore, and irreversible bulk deletes.** "Delete all chats" (`extras.rs:130-141`) and chat delete (`mod.rs:302-309`) remove chats and their sent uploads permanently, with no snapshot. If the owner moves to Observatory and LOCAL is retired, there is no second copy of the history. |
| D3 | **High** | **No version check anywhere.** A file from a newer Observatory (or a future LOCAL) is read as v1 and rewritten. Settings lose fields on the first save (proven). Chats are rewritten on pin, rename or a turn. There is no migration framework and no pre-migration snapshot. |
| D4 | Medium | **No fsync.** `write_atomic` renames a file that has not been flushed (`store.rs:509`). A process crash is safe. After a power cut or a BSOD, NTFS can keep the rename but lose the data, leaving a chat empty or zero-filled. It then counts as "damaged" and drops out of the list silently. |
| D5 | Medium | **Damaged chats are invisible.** They are skipped in the list, with only a count on the Usage tab. Nothing names them, there is no "move aside" and no recovery. A damaged `settings.json` silently becomes the defaults. The set-aside copy is overwritten by the next damage (proven). Damaged upload descriptions are skipped without notice. |
| D6 | Medium | **A reply that fails to save reaches only the log** (`turn.rs:490-496`). The page waits 15 s and then shows "interrupted" (`turns.js:15`) without giving the reason (disk full, file locked). The streamed text exists only in the page. |
| D7 | Medium | **Orphaned upload data blocks re-import forever.** Import writes the data file, then the description (`uploads_import.rs:170-179`). After a crash between the two, the data file stays, and the next import counts it as "already here" (`:166`, `data_target.exists()`). The upload is never imported and the orphan is never cleaned, because `clean_unsent` only walks descriptions. `UploadStore::save` (`uploads.rs:435-439`) has the same orphan problem on a crash. |
| D8 | Medium | **Import treats "same id" as "same content".** A LOCAL chat continued after an earlier import is reported "already here" and its new messages are never copied. Nothing in the report says the two copies differ. |
| D9 | Medium | **Import has no cancel and no progress, and no free-space check.** There is no overall rollback either. Re-running is idempotent and safely resumes, but the chat part stops at the first write error (`store.rs:345`, `?`) and reports only the error, not what was already copied. Settings are planned against a snapshot read outside the lock (`import.rs:657`) and applied later (`:675`), so a change made in between can be overwritten. |
| D10 | Medium | **Chat list cost is O(all chat bytes) per call**, several times per turn. About 0.5 s warm for 2,000 chats (163 MiB) and up to ~11 s cold. Search and Usage repeat the full parse. The deferred "chat-list index after import" item is this problem. |
| D11 | Low | **Store instances are duplicated in one process** (import's own `ChatStore` and `UploadStore`). The per-instance lock guarantees ("a file can never be sent in two chats", `uploads.rs:474-489`) hold only within one instance. Harmless today because import writes only ids that are not there yet, but fragile. |
| D12 | Low | **Leftover `*.tmp` files are never cleaned.** They are invisible to readers but count in Usage's uploads size (`uploads.rs:569-580`). A 20 MiB attachment left by a crash stays forever. A stale `skills.seeding` is removed only if `skills/` is missing. |
| D13 | Low | **Uncapped reads remain:** LOCAL's `settings.json` at import (`import.rs:633`), an upload's data file after its size check (`uploads_import.rs:172`, a time-of-check/time-of-use gap), and Usage's chat scan (`usage.rs:175`, which bypasses the 32 MiB cap the list applies). |
| D14 | Low | **Two-step operations that a crash can split:** a skill rename writes the new file and then removes the old one (`skills/store.rs:614-620`), and the off switch moves in a separate settings save (`skills/service.rs:245-258`). The upload delete check (`uploads/service.rs:221-227`) runs outside the store lock, so it can race `mark_sent` and leave a message pointing at a deleted file. |
| D15 | Info | No credentials are stored today, so backups currently need no secret handling. That will change when cloud providers or harness tokens arrive (VISION "Not now"). |

## Recommendations

Effort: S is under half a day, M is 1–2 days, L is 3 days or more. Everything below uses `std`
only, unless the text says otherwise.

### R1. Single-instance data lock (fixes D1). Effort S

- **What:** at start-up, before any store opens, open `<data>/.observatory.lock` and call
  `std::fs::File::try_lock()`. It has been stable since Rust 1.89 (toolchain 1.100.1); on
  Windows it uses `LockFileEx`, and the OS releases it when the process dies. On failure, the
  second process exits (log line; optional message, see Owner decisions). The chat self-test
  uses its own temporary data folder, so it is unaffected.
- **Dependencies:** none. `tauri-plugin-single-instance`, which also focuses the existing
  window, would be a new crate and needs owner approval.
- **Risks:** a stale lock cannot happen, because the OS frees it on exit. Network drives honour
  byte-range locks inconsistently (relevant only with R8).
- **Acceptance:** a second launch never opens stores. The log says why.
- **Tests:** a unit test locks in a temp folder, and a second `try_lock` from the same process
  on a new handle fails. An integration test spawns the test binary twice with the same data
  folder, and the second run exits with a known code.

### R2. One store instance per kind (fixes D11). Effort S

- **What:** build `Arc<ChatStore>`, `Arc<UploadStore>` and `Arc<SkillStore>` once in `main.rs`
  and pass them to the chat, import, side chat and usage services.
- **Risks:** constructor signatures change (test helpers too).
- **Acceptance:** a grep finds `ChatStore::open` and `UploadStore::new` only in `main.rs`, the
  self-test and tests.
- **Tests:** a concurrency test with import and pin on the same id through the shared instance.

### R3. Durable atomic write, temp sweep and orphan repair (fixes D4, D7, D12). Effort S–M

- **What:**
  1. In `write_atomic`, write through `File::create` + `write_all` + `sync_all` before the
     rename. Optionally flush the rename too (std's `rename` cannot ask for write-through).
     `sync_all` on the temp file is the important part. Keep the retry loop.
  2. A start-up sweep (after R1 holds the lock) of files that match exactly
     `^.+\.[0-9a-f]{8}\.tmp$` in the data root, `chats/`, `uploads/`, `exports/` and the
     `skills/` tree, plus `skills.seeding`. Each one is logged.
  3. Upload repair: a data file `<id>.<ext>` with no `<id>.json` is moved to
     `uploads/orphans/` (not deleted). The import treats "data exists, description missing" as
     "copy the description only, if the bytes match", or reports "orphan here" instead of
     "already here".
- **Risks:** `sync_all` adds a few ms per save, on the order of one per message (acceptable).
  The sweep must never match LOCAL's own temporary names if LOCAL ever shares a folder (it does
  not; LOCAL's folder is only read).
- **Acceptance:** a crash at any point leaves either the old or the new file, never a
  zero-length one (power loss cannot be tested; covered by the code review and the sync call).
  After a restart no `.tmp` file remains, and an interrupted upload import completes on the next
  run.
- **Tests:** see the test plan (T2, T3, T5).

### R4. Version guard and a minimal migration framework (fixes D3). Effort M

- **What:**
  - **Per-file guard (now):** `Chat::from_value` and the upload description reader expose
    `version`. `ChatStore::update`, `set_pinned` and `import` refuse a chat whose version is
    above 1 ("made by a newer Observatory; open it there"). It still appears in the list,
    marked read-only. `SettingsStore` refuses to save when `version` is above 1 and serves the
    defaults read-only, so the file is never cleaned. Unknown newer data is never rewritten.
  - **Data-folder manifest:** `<data>/observatory-data.json`, for example
    `{format:"observatory-data", stores:{chats:1, settings:1, uploads:1, skills:1, audit:1},
    writtenBy:"0.0.1", migrations:[…]}`. If it is missing, everything is treated as 1. Each
    store keeps its LOCAL-format files at `version: 1` for as long as LOCAL compatibility
    matters. Observatory-only changes stay additive keys inside v1 (as `pinned` and `request`
    already are), and the manifest's store number tracks Observatory's own schema.
  - **Migrations:** a table `[(store, from, to, fn(JsonValue) -> Result<JsonValue, String>)]`
    of pure functions, unit-tested on fixtures. The runner works like this:
    1. Holds the R1 lock.
    2. If any stored version is newer than the app knows, starts that store read-only and
       shows a banner.
    3. Otherwise copies the affected store to `<data>/backups/pre-migration-<store>-v<a>-v<b>-<time>/`
       with a manifest (R5 format).
    4. Migrates each file into a staging folder, validates, and swaps the folders with renames.
    5. Writes the manifest last.
    6. On any error, restores from the snapshot and starts read-only.
- **Dependencies:** R1, R5 (snapshot format).
- **Risks:** the folder swap is two renames. A crash between them is handled on the next start,
  because staging and snapshot folders are recognisable by name. LOCAL compatibility: never bump
  a chat's own `version` field without an owner decision.
- **Acceptance:** a v2 chat or settings file is byte-identical after any app action, and a
  failed migration leaves the data byte-identical to the snapshot.
- **Tests:** T6 and T7.

### R5. Portable backup (fixes D2). Effort M

- **Format:** a plain folder, `Observatory backup <YYYY-MM-DD HHMMSS>/`, holding a copy of the
  data layout plus `manifest.json`:
  `{format:"observatory-backup", formatVersion:1, createdAt, app, stores:{…versions},
  files:[{path, bytes, sha256}], excluded:[…]}`. A folder is easy to inspect (principle 9), and
  the owner can zip it with Explorer.
- **Hashing:** `sha2` is in `Cargo.lock` only as a build/proc-macro dependency of
  `tauri-codegen` (`cargo tree -e normal -i sha2`). Making it a runtime dependency means a new
  direct dependency (needs approval, though it is already in the offline cache; RustCrypto,
  MIT/Apache). Two crate-free alternatives: Windows CNG (`BCryptHash` via a raw
  `extern "system"` on `bcrypt.dll`), or a ~120-line SHA-256 checked against NIST vectors.
  The owner chooses.
- **Zip:** no `zip` crate is present. `flate2` and `crc32fast` exist only through
  `tauri-codegen`/`png`. Writing a zip is feasible by hand (stored entries plus CRC-32), but
  reading one safely for restore (zip-slip, bombs, duplicate names) is where the risk lies.
  Recommendation: folder first, zip later only if the owner wants a single file.
- **Include:** `chats/`, `uploads/` (sent and unsent), `settings.json`,
  `settings.damaged*.json`, `skills/`, `skills-audit*.jsonl`, `observatory-data.json`.
- **Exclude:** `*.tmp`, `skills.seeding`, `backups/` (no recursion), the R1 lock file, the
  WebView2 profile, model weights (never here anyway), and any future secrets (D15: future
  credentials belong in the Windows Credential Manager, never in a file that gets backed up).
- **Optional switches (default off):** `logs/` and `exports/`.
- **Consistency while running:** copy each chat under its chat lock, settings under the
  settings lock and uploads under the upload lock. Refuse to start while a turn is running, or
  wait for it. Per-file consistency is enough, because chats are independent.
- **Destination:** a user-chosen folder. There is no dialog plugin, so this means a typed path
  checked like the import path, or a default `<Documents>\Observatory backups`. Refuse a
  destination inside the data folder.
- **Risks:** a backup of sensitive chats, unencrypted, wherever the owner puts it. Say so in
  the UI.
- **Acceptance:** every included file appears in the manifest with a matching hash. A
  re-verify command checks a backup. The report lists counts, sizes and what was excluded.
- **Tests:** T8.

### R6. Restore with validation, a dry run and a snapshot (fixes D2). Effort M–L

- **Flow:**
  1. Choose a backup folder.
  2. **Validate:** the manifest parses; `format` and version are known (refuse newer); every
     path is a valid relative store path (no `..`, no drive, no device names, no ADS); no links
     (reuse `not_plain_file`); sizes are within the caps; every hash matches; chat ids match
     file names.
  3. **Dry run:** the report shows what would be added, what would be replaced (with differing
     `updatedAt`) and what exists only here.
  4. Choose **Replace everything** or **Add missing only**.
  5. Free-space check.
  6. Snapshot the current data to `backups/pre-restore-<time>/`.
  7. Write `restore-pending.json` and **apply on the next start**, before the stores open (no
     live handles): copy into staging, verify the hashes again, swap folders by rename, then
     remove `restore-pending.json`. A crash part way through is resumed or rolled back on the
     next start.
- **Risks:** a restart-based flow needs an app restart (Tauri `app.restart()`). "Replace" loses
  anything newer here (hence the snapshot and the dry run).
- **Acceptance:** a corrupted or tampered backup is refused with the file named. After a restore
  the data matches the manifest byte for byte. The pre-restore snapshot itself restores.
- **Tests:** T9.

### R7. Surface damage and save failures (fixes D5, D6). Effort S–M

- **What:**
  - `list` also returns `damaged: [{file, reason, bytes, modified}]`. The chat list shows "2
    chats could not be read", with Open folder and **Move aside** (to `chats/damaged/`, outside
    the id pattern).
  - The settings page shows a banner when the file was damaged.
  - Give `settings.damaged.json` a timestamp (`settings.damaged-<time>.json`) so no copy is
    overwritten.
  - A reply that fails to save sends a `save_failed` event with the reason. The page keeps the
    streamed text, shows the reason and offers **Copy reply**.
- **Acceptance:** each damaged file is visible and named, and no damaged copy is ever
  overwritten.
- **Tests:** T1 and T4.

### R8. Soft delete for chats (D2). Effort S

- **What:** delete and "Delete all" move files to `<data>/trash/<time>/`, with an "Undo" toast
  and an automatic purge after N days. Owner decision; the alternative is the Windows Recycle
  Bin through `SHFileOperationW` FFI.
- **Tests:** delete, then undo, gives byte-identical files.

### R9. Import hardening (D7, D8, D9, D13). Effort M

- **What:**
  - Two-phase import: phase 1 is the existing dry run, kept as a plan, plus a total-bytes and
    free-space check. Phase 2 commits that plan.
  - A cancel flag checked between files, and a progress Channel (n of N).
  - An import record `backups/import-<time>.json` (ids written, settings before and after) so
    an import can be undone.
  - A "different content" status for an existing id, comparing `updatedAt` and message count,
    with "Keep here / Take LOCAL's (keep a copy of ours)".
  - Cap the settings read at 1 MiB, and read the data file with `read_capped`.
  - Run the settings plan inside the update closure.
- **Acceptance:** a cancelled import leaves complete files only, and the record lists them. A
  continued LOCAL chat is reported as "differs".
- **Tests:** T10.

### R10. Chat-list index (D10; the deferred "index after import" item). Effort M

- **What:** a rebuildable cache at `<data>/cache/chat-index.json`, kept **outside `chats/`** so
  the chats folder stays exactly LOCAL's. It maps id to `{mtime, len, summary}`. `list()` does
  one `read_dir` plus metadata and re-parses only files whose `(mtime, len)` changed. The store
  updates it on every write. Delete the file to rebuild it. An index that is corrupt or newer
  than expected is ignored and rebuilt. Search stays a full scan for now, run off-thread and
  cancellable (a full-text index would be SQLite FTS: a new crate, owner decision).
- **Risks:** mtime resolution and clock changes, handled by also comparing `len`. The index is
  never the source of truth.
- **Acceptance:** a warm list of 2,000 chats in under 50 ms (today about 0.5 s). Results are
  identical to a full scan, including damaged files.
- **Tests:** a property-style test where random create, update, delete and external edit (bytes
  changed, mtime bumped) always give `list_indexed() == list_full_scan()`.

### R11. Configurable storage locations. Feasibility study only; effort L. Recommend deferring

- **How it would work:** a pointer file stays in the default folder
  (`%APPDATA%\com.zead.observatory\location.json`), because settings live in the data folder
  itself. Moving the data means: copy, verify by manifest (R5 code), switch the pointer, keep
  the old copy until the owner confirms. A separate location for uploads needs one source of
  truth: today the uploads path is derived from the data folder in `ChatService::new`
  (`mod.rs:170-171`) and `ImportService::new`.
- **Risks:** `open_folder` and the dev path policy assume the data folder; the move must be
  copy, verify, switch; an external drive missing at start needs a clear "data location not
  found" page.
- **Refuse:** network shares (locks, rename semantics), OneDrive and other cloud placeholders
  (`win_fs::is_offline` already detects these), removable drives, and two machines syncing one
  folder (a multi-writer setup that R1 cannot guard).
- **Recommendation:** defer until backup (R5/R6) exists.

### Test plan (temp folders and synthetic data only)

| ID | Test | Today |
|---|---|---|
| T1 | Damaged chat: truncated JSON, BOM plus garbage, zero bytes, 32 MiB + 1, wrong inner id, `version: 2`. The list returns the rest plus a `damaged` entry for each | partly (`tests.rs:391`, `security_tests.rs:683`); no `damaged` list, no version case |
| T2 | Crash mid-write: a fault-injection hook (test-only `cfg`) in `write_atomic` stops after the temp write and before the rename. The original is intact, and the sweep removes the temp file | missing |
| T3 | Interrupted upload save or import: leave `<id>.pdf` without `<id>.json`. Re-import completes or reports the orphan, and start-up moves it aside | missing |
| T4 | Disk full: an injected `io::ErrorKind::StorageFull` from the writer. Send reports the error, the reply save emits `save_failed`, and import reports how far it got | missing |
| T5 | Two processes: spawn the test binary twice on one data folder. The second refuses (R1). Also a regression test reproducing today's lost update with two instances (the experiment above) | missing |
| T6 | Newer versions: v2 chat, settings and upload description are byte-identical after pin, rename, send, settings save and import | missing |
| T7 | Failed migration: a migration that errors on the third file restores the snapshot byte for byte and starts read-only | missing (no framework) |
| T8 | Backup: a manifest hash for every included file, exclusions honoured, a backup taken during concurrent writes still verifies | missing |
| T9 | Restore: a tampered byte, `..\` paths, a link in the backup and a newer `formatVersion` are refused; the dry run writes nothing; a crash after staging resumes on restart | missing |
| T10 | Import cancel, progress, "differs" status, the import record and undo; LOCAL source byte- and mtime-identical (extend `import_tests.rs:224`) | partial (idempotence and read-only are covered) |
| T11 | Scale: 2,000 synthetic chats. Index list equals a full scan; timing recorded, not asserted, in CI | missing |

Existing coverage that is good: concurrent appends and settings updates within one instance
(`tests.rs:514`, `settings_tests.rs:230`), unknown fields surviving (`tests.rs:239`,
`settings_tests.rs:188`), the import dry run writing nothing (`tests.rs:698`,
`import_tests.rs:165`), links never followed (`security_tests.rs:633`).

### Suggested order

R1 → R3 → R7 → R4 (guard part) → R5 → R6 → R9 → R10 → R8. R2 goes along with R1. R11 is
deferred.

## Owner decisions

1. **Second launch behaviour:** exit silently with a log line (no new crate), or use
   `tauri-plugin-single-instance` to focus the open window (new crate, needs your approval and
   a licence and advisory check).
2. **SHA-256 for backup manifests:** add `sha2` as a direct dependency (already in `Cargo.lock`
   and the offline cache through Tauri's build tooling; MIT/Apache), or use Windows' built-in
   CNG through FFI, or a small hand-written implementation.
3. **Backup form:** a plain folder with a manifest (recommended), or a single `.zip` (no zip
   crate today: a new crate, or a hand-written writer plus a careful reader).
4. **Backup contents by default:** logs and exports included or not (recommended: not),
   unsent uploads included or not (recommended: included), and the default destination.
5. **Restore model:** apply on restart (recommended, safest), or live.
6. **Deleted chats:** permanent as today, Observatory's own trash folder with N-day purge, or
   the Windows Recycle Bin.
7. **Import "differs" policy:** when LOCAL has a newer copy of an imported chat: report only,
   or offer "take LOCAL's and keep ours as a copy".
8. **Versioning boundary:** confirm that chat files stay `version: 1` (LOCAL-compatible) and
   that Observatory's own schema changes are additive keys plus a separate data-folder manifest,
   until you decide LOCAL compatibility no longer matters.
9. **Custom data location:** defer (recommended), or build R11 with the restrictions listed.
10. **Future credentials** (cloud providers, harness tokens): confirm they go to the Windows
    Credential Manager and are never written to the data folder or a backup.
