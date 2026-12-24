# Linux command sandbox (2026-12-24)

Status: **built, and its limits proved by CI on a real kernel (Linux 6.8, Landlock levels 1 to 4).**
What changed after that run is only type-checked for Linux until the next one. [What is proved and
what isn't](#what-is-proved) has the list. This is step 1 of section 3 in the [roadmap
research](2026-12-24-roadmap-research.md). Windows has no equivalent yet; see [what I measured
there](2026-12-24-windows-command-sandbox.md).

## What a command is held to

| | Linux with Landlock | Linux without it | Windows |
|---|---|---|---|
| Change files | workspace folders, its own temporary folder, the project's caches, plain files in `/dev/shm`, a few devices | anywhere my account can | anywhere my account can |
| Read files | anything my account can | the same | the same |
| Internet and local servers | refused by the kernel, but see "asking another program" | the same | settings only, which a program can ignore |
| Programs it starts | held the same way | the network part | – |

- "Workspace folders" are the ones the reply may use when the command starts, not when it asked.
  The list is compared once more under the launch lock.
  For a model on another computer they are the folders where I allow it to run commands.
- Observatory's own read-only Git calls get no folder at all, only the devices, and no local
  connections.
- It applies in every permission mode, Bypass included.
- No approval opens the network today, so nothing does here. `NO_PROXY`, the dead proxies and
  offline Cargo stay as they were; the kernel's refusal is what counts.

The devices are `/dev/null`, `zero`, `full`, `random`, `urandom` and `tty`. A command starts in a
session of its own and so has no terminal, which means it can't type into the one Observatory
was started from.

## No silent fallback

- **No Landlock in the kernel, or turned off:** the command runs as it did before, and its record
  says it wasn't limited and why.
- **Landlock is there but a step fails:** nothing runs, and the error names the step. The Job
  Object on Windows works the same way: the program stays suspended, and is ended if it can't be put
  in the job.
- **seccomp** was tried and never checked before. Now a kernel that supports it must apply it, or
  nothing runs. On one that doesn't, or another processor type, the record says the network was
  held back by settings only.
- Every right is asked for at exactly the level the kernel reports, as a requirement. The crate's
  "best effort" mode could drop one without saying so.

## Levels

| Landlock ABI | Came with | Adds | Below it, the record's `gaps` say |
|---|---|---|---|
| 1 | 5.13 | create, write, delete, rename, link, sockets, devices | – |
| 2 | 5.19 | moves between folders. Level 1 refuses them all, even inside the project (`alsoBlocked: moves`) | – |
| 3 | 6.2 | emptying a file without opening it for writing | `emptyFiles` |
| 4 | 6.7 | TCP (a second lock; seccomp already refuses the sockets) | – |
| 5 | 6.10 | commands to device files | `devices` |
| 6 | 6.12 | signals to, and abstract sockets of, programs outside | `processes` |
| 9 | newer | connecting to a Unix socket that has a path | `services` |

## How it is applied

Between fork and exec, in the `pre_exec` step that was there already, not in a helper program. A
forked child of a program with several threads may only make system calls. Everything else
(opening folders, building rules and the filter) happens in Observatory first, so the child has
six calls left: `setsid`, `unshare` (as before; nothing relies on it), `prctl(NO_NEW_PRIVS)`,
`landlock_restrict_self`, `close_range` and `prctl(SECCOMP)`. A helper would add a second program
start and a way to pass it the rules, for no gain here.

- `close_range` marks every open file but input, output and errors to close when the program starts.
  Landlock checks files as they are opened, so one leaked by a library would get past it.
- Each folder is opened once without following a link and checked to be what its path says. The
  rule holds that open folder, so swapping the path afterwards changes nothing.
- `landlock` 0.4.8 (MIT OR Apache-2.0) builds the rules. The seccomp filter is my own:
  `seccompiler` 0.5.0 doesn't refuse the x32 system calls, which mine does.
- Commands may not make device files, not even in the workspace. One kind can still be made there on
  newer kernels (and on older ones with the fix): number 0:0, which overlay file systems use to mark
  a deleted file. Landlock counts it as a plain file, any account may make one, and it opens no
  device.

## Temporary files and caches

`<data>/sandbox/t/<n>` is one command's temporary folder, removed when it ends; leftovers from a
crash go at the next start, also when a command took its owner's rights off them.
`<data>/sandbox/c/<n>/<workspace>` keeps caches between commands. The last name is a hash of the
folders the command may change, so only commands with exactly the same folders share one. All the
redirects are in one list with their reasons, in `sandbox/linux.rs`: `TMPDIR`, `TMP`, `TEMP`,
`GOCACHE`, `DOTNET_CLI_HOME`, `npm_config_logs_dir`, `PIP_CACHE_DIR`, `UV_CACHE_DIR`, the quick
Python check's bytecode folder, and Java's temporary folder for `java`, `mvn` and `gradle`.

**Tools run what is in their caches**, so whoever can write there can run code in the next command
that reads them. My first version had one cache folder for all projects, which let a command in
one project plant something for another's. Now:

- a command can write only in the caches of commands that may change the same folders. It could
  change those files anyway, so this gives it nothing new;
- a model on another computer has caches of its own, so they never carry something past the end of
  a project's trust. Ending trust in Settings deletes all the caches;
- bytecode for the quick Python check is always temporary;
- the quick checks that only read source (`py_compile`, `node --check`) get no kept caches at all.
  The other automatic checks (`cargo test`, `go build` and the like) run the project's own code by
  design, so they keep them.

Cargo's, Go's, npm's and Maven's downloads stay in the home folder, readable and not writable.
NuGet needs one more setting for that: `DOTNET_CLI_HOME` moves its packages too, so `NUGET_PACKAGES`
points back at `~/.nuget/packages` when it is there.

`XDG_RUNTIME_DIR` is the command's temporary folder. Commands never got the desktop's own, and .NET
keeps named locks there; without it, it tried the home folder and stopped.
`UseSharedCompilation=false` makes .NET compile without its shared compiler program, which listens
in `/tmp` and so can't start.

Settings › Usage shows the size of the caches on Linux, with a button that clears them. Clearing them,
or ending a project's trust, makes the next numbered folder in `c`, and only the highest number is
ever used. So it holds at once for every command that starts later, and after a crash too: the folder
itself is the note that the older ones have to go. What a running command still uses is
deleted when it ends, or at the next start. If the next folder can't be made (a full disk), commands
get temporary caches until it can or Observatory restarts, and the log says so.

A command can leave a tree deeper than any path may be, or than files may be open. Deleting moves
each folder it finds up into `sandbox/old`, where no command can write, and empties it there, so a
few open files are enough for any depth. What still can't be deleted is logged and tried again at
the next start.

## What it doesn't stop

- **Reading** my files. Hiding `~/.ssh` and browser profiles is step 2.
- **Plug-ins.** They are programs of mine that I confirm one by one, with a dialog that says they can
  do anything I can. They start outside these limits. A command can't write in their folders
  (`plugins/`), unless I make that a workspace folder.
- **Asking another program to act** (`services`, below ABI 9, so on most systems today). My
  desktop's service manager, Docker or an SSH agent listen on Unix sockets, and a command that
  sets out to can have them start something outside the limits, network included. The visible line
  in a command's details says so. "Block local connections" below closes it.
- **Permissions, dates and extended attributes** of my other files. Landlock doesn't cover them.
- **Files with a second name.** A hard link in the workspace is the same file as the one outside
  (pnpm links packages from its store like this).
- **`/dev/shm`** is shared with my other programs. Without it Python's `multiprocessing` stops. Only
  plain files can be made there: no folders, links, sockets or pipes.
- **A program that detaches itself** outlives Stop, as before, and keeps its access to the
  folders. It stays limited. Ending those too would mean Observatory adopting orphaned
  processes and searching for them, which is more than a few lines.
- **System V shared memory** of my other programs, where its permissions allow it, and
  **`prlimit`** on them. Neither is refused yet.

## Block local connections

`commandLimits.blockServices`, in Settings › Developer › Command limits on Linux, **off by default**.
A filter can't see which socket a program connects to, so below ABI 9 it refuses all of them, and
datagram Unix sockets, which send without connecting. Socket pairs of the stream kind stay. From
ABI 9 Landlock tells the sockets apart and nothing extra is refused.

I wanted it on. It is off because Python's `multiprocessing` reaches its own helper over such a socket:
always for `Manager`, and for every process since 3.14, where `forkserver` became the default.
Signing through an agent does the same. A refused program says "Operation not
permitted", and the command's details name the cause. Observatory's own read-only Git always has it on.

## Other system calls refused

- `unshare`, `setns` and `clone` with namespace flags. In a user namespace a program is the
  administrator and reaches much more of the kernel. `clone3` hides its flags from a filter, so it
  gets "no such call" and the C library falls back to `clone`. **A browser started by a test can't
  make its own sandbox**, and refuses to run unless the test turns that off. Rootless containers fail.
- `keyctl`, `add_key` and `request_key`: the kernel's key storage has other programs' keys.
- `socketpair` for anything but Unix sockets.

## No setting for more folders yet

There is no way to let commands change another folder without adding it to the workspace, which
also lets the model's file tools use it. For now that is the workaround: a shared build folder or a
linked worktree's main repository has to be a workspace folder. A setting for it can follow.

## When a command fails because of this

The error is the program's own ("Permission denied"), so a command that ends with an error gets one
sentence saying that the limits may be why. The model gets the same sentence, only on failure and
only where something was limited.

The warnings before a command (the approval card, Settings, Bypass and the native dialogs) all use
one text that Rust works out from this PC's kernel, not from the name of the system.

## What it breaks

- Tests that start or use a server on this PC, as before.
- Projects whose build folder or repository data is outside the workspace: a shared Cargo target
  folder, or a linked Git worktree whose main repository isn't in the workspace (commits fail).
- Gradle: it writes in `~/.gradle`, which isn't redirected because its downloads are there, and its
  parts talk over local network sockets.
- .NET, because some of its paths are fixed to `/tmp`:
  - A build of several projects uses several processes that talk over sockets there. It waits for
    them until the time limit. `-m:1` builds the projects in one process, and works.
  - By its source, a .NET older than 8.0.32, 9.0.21 or 10.0.16 makes a lock there the first time an
    account uses `dotnet`, and should stop. I haven't tried one that old.
  - `dotnet test` with VSTest talks to its test program over local TCP, which was refused before
    this too. I know that from how it works and haven't tried it.
- Programs that open the graphics card, make their own terminal, or insist on `/tmp`.
- `uv` offline with its usual cache, and first use of a downloaded crate Cargo hasn't unpacked.

## Tests

In `dev/commands/sandbox/tests.rs` and `tool_tests.rs`, all in the normal suite:

- Attempts to change something outside: plain writes, moves, links, swaps, unnamed files, `..`,
  device nodes. Also ordinary work inside, sockets, namespaces, keys, other programs' memory and
  leaked files. All at every level from 1 to the kernel's own, with local connections blocked and not.
  A test hook lowers the level.
- The same from a program two starts further down, and with no Landlock, where the attempts succeed.
  That shows they are real.
- The record has no path but `/dev/shm`, and no two folders have the same name in it.
- One project's planted cache is never seen by another, and can't be written by its path.
- A step that fails in the child, a second folder that leaves the workspace, a folder swapped for a
  link, a folder on another mount (when the temporary folder is one), spaces, accents and
  names that aren't UTF-8.
- cargo, node, npm, python (with `multiprocessing`, venv and pytest), git with a hook, and go, each
  when installed and with local connections blocked and not; and sh.
- .NET: one project with the newest SDK of every major version installed, for an account that never
  used `dotnet`, with local connections allowed and blocked, and three projects with `-m:1`. Three
  without it are tried and the result printed, not required.
- Clearing the caches while commands run, after a crash and when the next folder can't be made; a
  tree 5,000 folders deep deleted with at most 40 open files.

Java, uv and pnpm have no test, and .NET with packages has none beyond checking the setting. Without
Landlock in the kernel the tests that need it print `SKIPPED`;
`OBSERVATORY_REQUIRE_LANDLOCK_TESTS=1` makes that a failure. The Linux CI job sets it when the
runner's kernel lists Landlock, and warns when it doesn't.

## What is proved

From the Linux CI runs of 2026-12-24 (51475743137 and 51480494978, with the same results here), on
kernel 6.8 with Landlock level 4 and skipping forbidden. A test hook lowers the level, so levels 1 to 3
are the same kernel asked for less.

| Test | Landlock levels | Result |
|---|---|---|
| Every attempt to get out: files, moves, links, swaps, unnamed files, device nodes, network, namespaces, keys, other programs, `/dev/shm` | 1, 2, 3 and 4 | Held, apart from the gaps the record names at that level |
| The same with local connections blocked | 1, 2, 3 and 4 | Held, and the listening programs couldn't be reached |
| The same from a program two starts further down | 4 | Held |
| The same without Landlock | none | The attempts do their damage, so they are real |

- **Also passed, at level 4:** a step that fails in the child, a folder swapped for a link, a second
  folder, caches shared only with exactly the same folders, leftovers of a crash, the quick syntax
  checks, the sentence after a failure, and NuGet's folder. In the second run read-only Git could change nothing: not
  the project, not `/dev/shm`, not its own program file.
- **Ran under the limits, with local connections allowed and blocked:** cargo build and test, git
  (add, commit with a hook, status, diff), go test, node, npm test, and python with
  `multiprocessing` and venv. A shell script ran with them allowed.
- **.NET:** one project built with SDK 8.0.428, 9.0.321, 10.0.405 and 11.0.101, on first use too,
  and with 11.0.101 also with local connections blocked. Three projects built with `-m:1`; without
  it they waited until the time limit. The run counts as failed only because I expected 8 and 9 to
  stop on first use.

No result yet:

- what changed after those runs: numbered cache folders, deleting deep trees, the names and
  reasons in the record, and SDK 8 to 10 with local connections blocked;
- Landlock levels above 4, so the refusals that need 5, 6 or 9;
- a folder on another mount (the runner's temporary folder isn't one) and pytest (not installed
  there);
- whether Landlock alone stops one program tracing another: Ubuntu's own rule refuses that too;
- the app's own window on Linux.
