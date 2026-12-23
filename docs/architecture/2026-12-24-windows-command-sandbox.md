# Windows command sandbox: what I measured, and the choices (2026-12-24)

Status: **a decision is needed. Nothing here limits commands in the app yet.** Step 1 in the
[roadmap research](2026-12-24-roadmap-research.md) planned a write-restricted token for Windows.
I built that first, and it isn't good enough. I then tried the other ways that need no
administrator rights, up to AppContainer. The code on `t3/sandbox-windows-writes` is the
AppContainer version, switched off in the app and turned on only by its tests.

## The answer

**AppContainer can't be the one Windows sandbox for commands.** As a wall it is very good: every
escape I tried was refused, my own files are unreadable in it and it has no network. But Node
programs that start other programs hang in it, and pytest's temporary folders and Git's shell
fail. I found no setting of mine that fixes these.

**Recommendation:** try a separate Windows account for commands next (choice 1 below). It is the
only route left that might run every tool. AppContainer could be shipped before that for Rust,
.NET and Git without hooks, with everything else recorded as "not sandboxed". On its own that
is a small gain, because a command can still use Node or Python instead.

## Comparison

From real programs on one PC: Windows 11 build 26300, Node 24.19, Python 3.12.10, Git 2.55,
.NET SDK 10.0.400. "Low integrity" is a level between Low and Medium, explained further down.
"LPAC" is the stricter kind of AppContainer. With no capabilities at all, Node, Git, .NET and
sockets fail to start in it, so its tool results are with `registryRead` and `lpacCom`.
"–" means I didn't test it.

| Check | Write-restricted token | Low integrity | AppContainer | LPAC |
|---|---|---|---|---|
| Create, overwrite, append outside is refused | Pass | Pass | Pass | Pass |
| **Delete outside, or move a file in, is refused** | **Fail** | Pass | Pass | Pass |
| Programs the command starts are held too | Pass | – | Pass | – |
| Writing through a junction that leads out is refused | Pass | – | Pass | – |
| Files in a private Documents-like folder can't be read | Fail | Fail | Pass | Pass |
| A server on the same PC can't be reached | Fail | Fail | Pass | Pass |
| `cargo build`, `cargo test` | Pass | – | Pass, needs read entries | `cargo check` passes |
| `git status`, `diff`, `add`, `commit` | Pass | – | Pass | `status` passes |
| **Git Bash, `sh`, Git hooks** | **Fail** | **Fail** | **Fail** | – |
| `dotnet build`, `dotnet run` | Only `--version` run | – | Pass | Only `--version` run |
| Python script that starts Python | Pass | – | Pass, needs read entries | Pass, needs read entries |
| `python -m venv` | Pass | – | Fails while adding pip; passes with `--without-pip` | – |
| **pytest `tmp_path`, `tempfile.mkdtemp`** | **Fail** | Pass (the folder itself) | **Fail** | **Fail** |
| `node file.js` | Pass | – | Fails; passes with a Node option | Passes with the option |
| **Node program that reads another program's output** | **Fail** | Pass | **Hangs** | – |
| **`node --test`** | **Fail** | Pass | **Hangs** | – |
| **`npm run`** | **Fail** | – | **Fail** | – |
| Other cost | | Programs built in the project run with fewer rights for me too | Entries on toolchain folders | Same |

The token and low-integrity "Fail" for reading and the network follow from how they work: neither
limits either one. For the token, the tests also confirmed the reading.

## Why each thing fails in an AppContainer

- **Node starting programs.** Node's library (libuv) talks to them over named pipes called
  `\\.\pipe\uv\…`. A container may only make pipes under `\\.\pipe\LOCAL\`. Windows answers
  "access denied", libuv takes that for a name already in use, and tries the next name forever.
  A container-aware name is in libuv since 1.53.0. The 14 newest Node releases, including the
  27 alphas, still have 1.52.1. When Node takes the newer libuv this should go away, but I
  couldn't test that.
- **Node finding its own script.** Node looks up every folder above the script, starting at
  `C:\`. The container has no right to read `C:\`, `C:\Users` or my user folder. The root of a
  second drive is the same. Changing `C:\` needs an administrator. `--preserve-symlinks-main` avoids it
  for one script, but npm starts Node again without it. Windows has capabilities made for this
  (`isolatedWin32-volumeRootMinimal` and two more) and `C:\` lists them, but it refuses to start a
  program that is given one this way (error 87).
- **npm.** The Node installer's folder isn't readable for containers, unlike most of `Program Files`,
  and changing it needs an administrator. With a readable copy, npm starts only with the option
  above, and the script it runs then fails on `C:\`.
- **pytest and `tempfile`.** Python makes these folders with mode `0o700`. That writes an access
  list with only my account, administrators and the system, so the container is shut out of the
  folder it just made. `venv` fails in the step that adds pip.
- **Git Bash and `sh`.** They stop at start with `0xC0000142`, before printing anything. At low
  integrity the cause was a shared object folder that `msys-2.0.dll` may not make. I didn't
  trace it again in the container.

## Which folders need a read entry

| Folder | Readable for containers already | Entry without an administrator |
|---|---|---|
| Windows, Git, .NET, Visual Studio, Windows SDK | Yes | Not needed |
| `C:\Program Files\nodejs` (Node's own installer) | No, though `node.exe` itself still starts | Not possible |
| Rust toolchains, `.cargo\registry` | No | Possible |
| Python installed for one user | No | Possible |
| `C:\`, `C:\Users` and other drives' roots | No | Not possible |

I measured with copies of the toolchains, so no real toolchain folder was changed:

| Copy | Files | Add the entry | Take it off |
|---|---|---|---|
| One Rust toolchain, without its docs | 206 | 0.1–0.2 s | 0.2 s |
| Python 3.12 with its packages | 14,604 | 7–18 s | 7 s |
| Node with npm | 1,987 | 1.6–1.9 s | 1.5 s |

- After removal, `icacls` showed the top folder's list exactly as before. The full check, down to
  a file inside, is in the tests for a project folder.
- A narrow entry is enough for Rust: the one toolchain folder and the registry, with that
  toolchain's `cargo.exe` started directly. All of `.rustup` here is 132,215 files, mostly docs, and
  `.cargo\registry` 64,810.
- I checked the registry with a copy that held one crate.
- Started from a normal prompt, `cargo` is rustup's stand-in and also needs `.rustup` itself.
- Rust can't find the linker by itself in the container. It worked once I passed the settings
  that Visual Studio's `vcvars64.bat` makes. `PATH` additions, `LIB` and `INCLUDE` were among them.

- `dotnet build` worked with its package folder and settings pointed into the cache folder.
- Git can't read its settings in my user folder. It warned about the ignore file and carried on.
  The commits used a name set in the test project, so a global one would need a read entry.

## What a contained command can still read

Tested from inside the container, by opening each folder:

- `C:\Windows`, all but a few folders in `Program Files`, and all of `Program Files (x86)`. So it can
  see which programs are installed, and read any settings a program keeps there.
- 3 of 67 items in `C:\ProgramData`.
- The registry: `HKCU\Software`, `HKCU\Environment` and `HKLM\Software`. **A key or password stored in
  a user environment variable is readable.** Writing to all three was refused.
- Nothing in my user folder, `AppData\Local`, or the second drive (0 of 86, 177 and 30 items).

LPAC read the same, apart from one folder fewer in `Program Files` and `ProgramData`. It isn't
worth its extra trouble here.

## The network

A real connection to a server on the same PC timed out, on `127.0.0.1` and on the PC's own network
address, and nothing arrived. The same connection without the container worked. Even with the
`internetClient` capability, `127.0.0.1` stays closed. A program in the container can connect to a
server it started itself, so tests with their own local server can work. I didn't try an address
on the internet, name lookups or UDP.

## Cost

- **20,000 files:** 10 s and 15 s to add the entry in two runs, and 38 s to take it off. An earlier
  first run, for the token, took about 37 s. Existing files do have to be touched: with an entry on
  the top folder only, nothing inside was readable. It happens once per project.
- **Each command:** no cost I could measure. The medians in the container were no higher than
  outside it, and the noise was larger than any difference.
- Registering a container took 66 ms, once per project. It leaves a small folder under
  `%LOCALAPPDATA%\Packages`, where Windows also points the command's `TEMP`. Removing the container
  deletes both.

## Folders another account owns

Folders made by an elevated program belong to Administrators. I can change files there, but not
permissions (Windows refused the right when I asked for it), so no entry can be added, and a container has no access at all without one. Such a
project can't be supported without an administrator once. The code runs those commands
without limits and says why in the record.

## Low integrity, in short

I tried a level between Low and Medium, with the project labelled to match. Deleting outside is
refused, and the Python folder and `node --test` work. But Windows starts a program at its file's
level, so every program built in that project would run with reduced rights when I start it
myself, outside Observatory. I measured that too. A label that changes only the write rule does
not exist: Windows treated one without the "no write up" flag as if it had it.

## Choices

1. **A separate Windows account for commands** (recommended next). It needs one administrator
   prompt at set-up. It has no rights in my user folder, so writing, deleting and reading there
   should be covered, and a firewall rule could cover the network. Pipes, private folders and Git's
   shell should work as for any account. `C:\` is readable to it. Toolchains in my user folder
   still need read entries, and a second drive often lets every signed-in account change files.
   Not tested.
2. **AppContainer for Rust, .NET and Git without hooks**, everything else marked "not sandboxed".
   No administrator prompt. It needs read entries on toolchain folders and the linker settings.
   Projects whose build or tests run Node or `sh` would fail.
3. **Wait for Node.** With libuv 1.53 its hang should end, but finding scripts, npm, pytest and
   Git's shell would still fail.
4. **MXC on newer Windows 11.** Not tested. If it starts programs in an AppContainer underneath, it
   will have these same limits, so check that first.

## The code

- `dev/commands/sandbox.rs` decides which folders a command may reach and what its record says.
  `dev/commands/sandbox/windows.rs` holds all the Windows calls.
- One container per project. Each folder has one inheritable "Modify" entry for its own capability
  ID, and a command gets the IDs of its workspace folders. That keeps it out of folders that only
  an earlier command was allowed to change, and lets one command use several folders.
- Git commands that only read the project run outside the container in this version. They would
  need an entry that allows reading only, and I didn't build that.
- Only the sandbox tests switch it on. In the app, `limits` returns before it touches anything, so
  commands run as they did before and their record says the limits are switched off.
- The token code is gone from the branch. It is in commit `97e48b6`.
- The known gaps are tests marked `#[ignore]` with the reason. They fail when run on purpose:
  `cargo test -p observatory-app -- --ignored known_gap_`.
- LPAC, the toolchain copies, `dotnet build`, the readable list and the timings came from a
  throwaway program that isn't in the repository.
