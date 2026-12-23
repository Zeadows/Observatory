# Linux command sandbox (2026-12-24)

Status: **built. Type-checked and linted for Linux, not yet run on a Linux kernel.** The tests
run in the normal suite, so the Linux CI job is the first real run. This is step 1 of section 3
in the [roadmap research](2026-12-24-roadmap-research.md). Windows has no equivalent yet; see
[what I measured there](2026-12-24-windows-command-sandbox.md).

## What a command is held to

| | Linux with Landlock | Linux without it | Windows |
|---|---|---|---|
| Change files | workspace folders, its own temporary folder, Observatory's caches, `/dev/shm`, a few devices | anywhere my account can | anywhere my account can |
| Read files | anything my account can | the same | the same |
| Internet and local servers | refused by the kernel | refused by the kernel | settings only, which a program can ignore |
| Programs it starts | held the same way | the network part | – |

- "Workspace folders" are the ones the reply may use when the command starts, not when it asked.
  For a model on another computer they are the folders where I allow it to run commands.
- Observatory's own read-only Git calls get no folder at all, only the devices.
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
- `landlock` 0.4.8 (MIT OR Apache-2.0) builds the rules. The seccomp filter is still my own short
  list: `seccompiler` 0.5.0 doesn't refuse the x32 system calls, which mine does.

## Temporary files and caches

`<data>/sandbox/t/<n>` is one command's temporary folder, removed when it ends; leftovers from a crash go at the next
start. `<data>/sandbox/c` keeps caches between commands. All the redirects are in one list with their
reasons, in `sandbox/linux.rs`: `TMPDIR`, `TMP`, `TEMP`, `GOCACHE`, `DOTNET_CLI_HOME`,
`npm_config_logs_dir`, `PIP_CACHE_DIR`, `UV_CACHE_DIR`, the quick Python check's bytecode folder, and
Java's temporary folder for `java`, `mvn` and `gradle`.

Cargo's, Go's, npm's and Maven's downloads stay in the home folder, readable and not writable.
The cache folder is shared by all projects, as these tools' own caches are, so one project's command
can leave something there that another project's build picks up.

## What it doesn't stop

- **Reading** my files. Hiding `~/.ssh` and browser profiles is step 2.
- **Asking another program to act** (`services`, below ABI 9, so on most systems today). My
  desktop's service manager, Docker or an SSH agent listen on Unix sockets, and a command that
  sets out to can have them start something outside the limits, network included. Refusing Unix
  sockets altogether would close this, and break .NET builds and tests that use local sockets.
- **Permissions, dates and extended attributes** of my other files. Landlock doesn't cover them.
- **Files with a second name.** A hard link in the workspace is the same file as the one outside
  (pnpm links packages from its store like this).
- **`/dev/shm`** is shared with my other programs. Without it Python's `multiprocessing` stops.
- A detached program can outlive the command, as before. It stays limited.

## What it breaks

- Tests that start or use a server on this PC, as before.
- Projects whose build folder or repository data is outside the workspace: a shared Cargo target
  folder, or a linked Git worktree whose main repository isn't in the workspace (commits fail).
- Programs that open the graphics card, make their own terminal, or insist on `/tmp`.
- `uv` offline with its usual cache, and first use of a downloaded crate Cargo hasn't unpacked.

## Tests

In `dev/commands/sandbox/tests.rs` and `tool_tests.rs`, all in the normal suite:

- 16 ways to change something outside, ordinary work inside, sockets, other programs and leaked
  files, at every level from 1 to the kernel's own. A test hook lowers the level.
- The same from a program two starts further down, and with no Landlock, where the attempts succeed. That
  shows they are real.
- A step that fails in the child, a second folder that leaves the workspace, a folder swapped for a
  link, a folder on another mount (when the temporary folder is one), spaces, accents and
  names that aren't UTF-8.
- cargo, node, npm, python (with venv and pytest), git with a hook, sh and go, each when installed.

.NET, Java, uv and pnpm have no test. Without Landlock in the kernel the tests that need it print
`SKIPPED`; `OBSERVATORY_REQUIRE_LANDLOCK_TESTS=1` makes that a failure. CI doesn't set it, because I
have no proof yet that GitHub's runner has Landlock. Its "Sandbox tests" step prints that.
