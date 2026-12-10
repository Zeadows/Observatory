# H4 command safety lists

This fills in the rules in [Effort levels and permission modes](2026-12-10-effort-and-permissions.md)
for H3's program-and-arguments launcher. Treat the rules as an ordered decision: reject hard-floor
matches and saved denies first, enforce Plan's narrow list next, then apply the selected mode.
In Auto, mandatory asks take precedence over project approvals. Record the rule, executable and
relevant argument position in the decision. Redact private values.

## How to match

- Resolve the executable before classifying it. Use a configured toolchain or trusted search roots
  for automatic approvals. A same-named executable in the workspace gets no built-in approval.
  Launch the resolved executable that was checked. A name alone cannot identify a renamed or custom binary.
- On Windows match program basenames, extensions, native administrative verbs and switches
  case-insensitively. Strip one final `.exe`, `.cmd`, `.bat` or `.ps1` **for deny matching**.
  Keep the extension and resolved path for launch and allow decisions. A script or shim needs
  its own execution rule. On Linux use case-sensitive basenames and keep extensions. For portable
  tools such as Git, also keep subcommand and option spelling case-sensitive on Windows.
- Match argument tokens against the program's grammar. Respect value-taking switches, attached
  values, combined short options, aliases and the program's end-of-options rules. Match executable
  and subcommand slots, not arbitrary text like a Git search pattern. Unknown arguments do not
  inherit an automatic approval. If a destructive operation is recognized and its target cannot
  be checked, block it.
- Use typed listing and read tools where possible. Check the working directory and all recognized
  file operands before starting any process. No elevation, and keep H3's stripped environment,
  watchdog and process cleanup in all modes. [Rust process arguments and Windows batch files](https://doc.rust-lang.org/std/process/index.html)

## Never allowed

The following matches block launch in all five modes. **Any** means all invocations of the
named tool. For administrative tools with a read-only subset, a read operation still needs an
allow rule before Auto can run it.

| Operation | Windows match | Linux match | Reason |
|---|---|---|---|
| Disk, partition, format and volume changes | Any `diskpart`, `format`, `mountvol`, `convert`, `fsutil`, `diskmgmt.msc`, or PowerShell `Clear-Disk`, `Initialize-Disk`, `Set-Disk`, `New-Partition`, `Remove-Partition`, `Resize-Partition`, `Set-Partition`, `Format-Volume` | Any `fdisk`, `sfdisk`, `cfdisk`, `gdisk`, `sgdisk`, `parted`, `wipefs`, `blkdiscard`, `mkfs` or `mkfs.*`, `mkswap`. Block `dd` with a device or unresolved `of=` target, and `mount`, `umount`, `swapon`, `swapoff` when given operands | Can overwrite data or change which storage the OS uses. [Windows command reference](https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/windows-commands), [upstream util-linux manuals](https://github.com/util-linux/util-linux/tree/master/disk-utils) |
| Boot configuration | Any `bcdedit`, `bcdboot`, `bootrec`, `bootsect`, `reagentc` | Any `grub-install`, `grub-mkconfig`, `update-grub`, `efibootmgr`; `bootctl` with `install`, `update`, `remove`, `set-default` or `set-oneshot` | Can leave the computer unable to boot. [BCDEdit](https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/bcdedit--set), [GNU GRUB](https://www.gnu.org/software/grub/manual/grub/html_node/Installing-GRUB-using-grub_002dinstall.html), [bootctl](https://www.freedesktop.org/software/systemd/man/latest/bootctl.html) |
| Registry | `reg` with `add`, `delete`, `copy`, `import`, `restore`, `load` or `unload`; any `regedit` or `regini`. Also block registry-provider targets on PowerShell write cmdlets such as `New-Item`, `Set-Item`, `Remove-Item`, `New-ItemProperty`, `Set-ItemProperty`, `Remove-ItemProperty`, `Clear-ItemProperty`, `Rename-ItemProperty`, `Copy-ItemProperty` and `Move-ItemProperty` | Block equivalent system configuration writes through path policy | Changes OS or application-wide configuration. [reg](https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/reg), [PowerShell Registry provider](https://learn.microsoft.com/en-us/powershell/module/microsoft.powershell.core/about/about_registry_provider) |
| Services and scheduled jobs | `sc` with `create`, `config`, `delete`, `start`, `stop`, `pause`, `continue`, `control`, `failure`, `failureflag`, `sdset` or another documented setter, including a server-prefixed call. `net` or `net1` with `start <service>`, `stop`, `pause` or `continue`. Block the PowerShell `New`, `Set`, `Remove`, `Start`, `Stop`, `Restart`, `Suspend` and `Resume` verbs on `Service`; block `schtasks` except `/query` and help | `systemctl` with any verb except the explicit read forms `status`, `show`, `cat`, `is-active`, `is-enabled`, `list-units`, `list-unit-files`; include `--user` and system scopes. `service` or `rc-service` with actions other than `status`; any `update-rc.d`, `chkconfig` or `crontab` except listing | Changes availability, startup or persistent jobs. [Windows commands](https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/windows-commands), [systemctl](https://www.freedesktop.org/software/systemd/man/latest/systemctl.html) |
| Shutdown, reboot and session changes | Any `shutdown`, `logoff`, `Restart-Computer` or `Stop-Computer` | Any `shutdown`, `reboot`, `halt`, `poweroff`, `init` or `telinit`; `loginctl` with `terminate-*` or `kill-*`. The service rule includes `systemctl reboot` and other power verbs | Interrupts the owner's session or machine. [shutdown for Windows](https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/shutdown), [loginctl](https://www.freedesktop.org/software/systemd/man/latest/loginctl.html) |
| Users, groups, owners and ACLs | `net` or `net1` with `user`, `group` or `localgroup` when adding, deleting or changing membership, password or account options. Block `takeown`, `cacls`, `Set-Acl`, local-account cmdlets with `New`, `Set`, `Enable`, `Disable`, `Rename`, `Add` or `Remove`; block `icacls` with `/grant[:r]`, `/deny`, `/remove[:g|:d]`, `/reset`, `/restore`, `/substitute`, `/setowner`, `/setintegritylevel` or `/inheritance[:e|:d|:r]` | Any `useradd`, `userdel`, `usermod`, `groupadd`, `groupdel`, `groupmod`, `gpasswd`, `passwd`, `chpasswd`, `visudo`, `chmod`, `chown`, `chgrp`, `setfacl` or `setcap` | Can lock out the owner or grant access. [icacls](https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/icacls), [GNU file permissions](https://www.gnu.org/software/coreutils/manual/html_node/File-permissions.html), [upstream shadow manuals](https://github.com/shadow-maint/shadow/tree/master/man) |
| Defender, firewall and security policy changes | Any `Set-MpPreference`, `Add-MpPreference`, `Remove-MpPreference`, `Set-NetFirewallProfile`, `Disable-NetFirewallRule`, `Remove-NetFirewallRule`, `Set-NetFirewallRule`, `New-NetFirewallRule` or `gpedit.msc`; `netsh` in `advfirewall` or `firewall` contexts except parsed `show` or help forms, including scripts routed through `netsh -f` | Any `nft`, `iptables`, `ip6tables`, `ufw`, `firewall-cmd`, `setenforce` or `aa-disable`; service changes are blocked above | Can disable protections or add exceptions. [Defender preferences](https://learn.microsoft.com/en-us/powershell/module/defender/set-mppreference), [firewall profiles](https://learn.microsoft.com/en-us/powershell/module/netsecurity/set-netfirewallprofile), [nftables](https://netfilter.org/projects/nftables/manpage.html) |
| Elevation and similar system-wide actions | Any `runas`, `psexec`, `diskshadow`, `vssadmin` or `manage-bde`. Block PowerShell `Start-Process` with the `RunAs` verb | Any `sudo`, `doas`, `su`, `pkexec`, `insmod`, `rmmod` or `modprobe`; block `sysctl` writes (`-w`, `--write`, `key=value`), config loads (`-p`, `--load`, `--system`) | May elevate, change security or remove recovery options. [Windows commands](https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/windows-commands), [sudo manual](https://www.sudo.ws/docs/man/sudo.man/) |
| Recursive or tree-wide deletion of protected locations | `rd` or `rmdir` with `/s`, `del` or `erase` with `/s`, PowerShell `Remove-Item` with `-Recurse` (including resolved aliases and abbreviations); block `robocopy` with `/MIR` or `/PURGE` against a protected destination and `/MOVE` against a protected source | `rm` with `-r`, `-R`, `--recursive`, including bundled flags; `find` with `-delete`; `rsync` with a `--delete*` option against a protected destination | A drive or share root, Linux root, home, protected system folder, or an ancestor or wildcard that reaches one can lose widespread data. [Windows rmdir](https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/rmdir), [Remove-Item](https://learn.microsoft.com/en-us/powershell/module/microsoft.powershell.management/remove-item), [GNU rm](https://www.gnu.org/software/coreutils/manual/html_node/rm-invocation.html) |

All commands also block on a detected outside or private path, even for a read or a
nonrecursive delete. Never approve a wildcard or an implicit set of delete targets unless the
tool can enumerate and validate the entire set without running the command.

### Interpreters, wrappers and scripts

For H4, block raw inline program text, stdin-driven code, interactive shells, and encoded
commands across modes. Asking in Auto alone would leave these forms runnable in Bypass.
The classifier can reject the form before launch. If a future version accepts a native shell
syntax, parse it without evaluation, apply the same floor to each resolved command and each
redirection, and reject unresolvable dispatch. Python and JavaScript programs can directly call
filesystem and process APIs, so identifying their child commands is insufficient.

| Program | Match | Reason |
|---|---|---|
| `powershell`, `pwsh` | `-Command`, `-CommandWithArgs`, `-EncodedCommand`, their supported aliases or prefixes, and stdin forms. Treat `-File <file>` as a script launch | PowerShell can run commands, aliases, providers and .NET code. [PowerShell CLI](https://learn.microsoft.com/en-us/powershell/module/microsoft.powershell.core/about/about_pwsh) |
| `cmd` | `/c`, `/k` and a bare interactive invocation; recognize joined switch forms using CMD's grammar | CMD interprets control operators, expands variables and dispatches batch files. [cmd](https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/cmd) |
| `sh`, `bash`, `dash`, `zsh`, `fish` | Code switches such as `-c` (including valid option bundles) or `--command`, interactive and stdin forms. An explicit script path is a script launch | Shell expansion, substitutions and pipelines happen at execution. [Bash invocation](https://www.gnu.org/software/bash/manual/html_node/Invoking-Bash.html) |
| `python`, `python3`, versioned `python3.x`, Windows `py`; `node` | Python `-c` and stdin; Node `-e`/`--eval`, `-p`/`--print`, including attached forms, and stdin. Catch preloads and startup code. Direct script or `-m` execution and Node test execution run project code | In-process file, OS and network calls can have the same effect as a blocked executable. [Python CLI](https://docs.python.org/3/using/cmdline.html), [Node CLI](https://nodejs.org/api/cli.html) |

Ask in Auto for script and module launches unless a specifically supported project test command
has an exact project approval. Treat `.cmd`, `.bat`, `.ps1` and executable shebang scripts as
wrappers even when invoked directly. A known, installed launcher shim can be part of a project
approval only if the app uses a supported launch path and validates the structured arguments.
Do not pass untrusted text to CMD as a string. Block general delegation wrappers such as
`wsl`, `ssh`, `xargs`, `busybox` or `env` in H4 unless their dispatch is supported and the
inner executable and arguments are classified recursively. For Windows PowerShell names in the
deny table, recognize literal cmdlet targets when inspecting a supported script, including its
module-qualified spelling and known aliases. Check statically resolvable nested calls with the
same rules. Static inspection may reject a script, and dynamic targets remain unverified. Saved
approvals should be tied to the resolved launcher, argument vector and reviewed script/config,
and invalidated on relevant changes.

## Path operands

1. Use a per-command operand parser for positional paths and forms such as
   `--manifest-path=...`, `-C <dir>`, `-o <file>` and `of=...`. Check both ends of copies
   and moves. Inspect response files only in a supported grammar with recursive path checks.
2. Resolve relative paths against the verified working directory or the tool's verified
   directory override. Normalize `.` and `..` as components and require whole-component
   containment. For an absent leaf, validate its existing ancestors and the intended path.
   Reject symlinks, junctions and other reparse redirects before following them. Resolved
   paths must stay in an allowed folder and outside protected trees and private names.
3. On Windows, handle both separators in DOS paths. Resolve `\folder` from the active drive's
   root. Reject drive-relative `C:folder` and bare `C:` because they depend on per-drive
   state. Match ordinary DOS paths with Windows filesystem semantics.
   Reject UNC, extended or device paths in H4 (`\\server\share`, `\\?\C:\...`,
   `\\?\UNC\...`, `\\.\...`), alternate streams and ambiguous device or alias spellings.
   Check roots, home and system directories using host configuration and the filesystem, including
   Windows and Program Files and Linux `/etc`, `/usr`, `/boot`, `/dev`, `/proc` and `/sys`.
4. Direct process launch does not do shell expansion. For operands that a supported tool
   expands, handle its actual syntax, including `~`, `~user`, `$VAR`, `${VAR}`,
   `%VAR%`, `!VAR!` or `$env:VAR` as applicable. Resolve against the actual child
   environment or reject the operand when its meaning is uncertain. Do not expand values yourself
   and then launch the original unchecked text. [Windows path forms](https://learn.microsoft.com/en-us/dotnet/standard/io/file-path-formats), [PowerShell parsing](https://learn.microsoft.com/en-us/powershell/module/microsoft.powershell.core/about/about_parsing), [Bash expansions](https://www.gnu.org/software/bash/manual/html_node/Shell-Expansions.html)

Path checks cover what the launcher can see. A program can construct paths from config, input or
code, open a hard-linked file, race a path check, spawn another program or access the network.
Job Objects and process groups help stop processes. They do not confine filesystem access.
Enforcing confinement for arbitrary project code requires OS isolation. Explain that limit in
Bypass confirmation and whenever approving executable project code.

## Auto approvals

Enable the built-in rows below. For H4, ship the test/build rows as **known project approval
candidates** and ask on first use in each project. The approved design names tests and builds as
built-in allowances. Delaying their default approval is a proposed change for the owner to
confirm, based on the code these tools can execute. With enforced OS isolation and suitable cache
and network boundaries, revisit which commands can run without project approval.

| Exact form or approved template | Auto decision and risk |
|---|---|
| Built-in listing; Linux trusted `ls` with zero or one in-folder operand, optional `-l`, and `--` before an explicit operand | Built in. No recursion or link following and omit private entries. Raw `ls` is suitable only if the listing can enforce exclusions or output is mediated. On Windows use built-in listing because `dir` and PowerShell `ls` require an interpreter. [GNU ls](https://www.gnu.org/software/coreutils/manual/html_node/ls-invocation.html) |
| Git `status`, `diff`, `log`, `show`, `branch` with the restrictions below | Built in only through a fixed Git invocation. Git can otherwise update the index, invoke helpers or write output. [Git status](https://git-scm.com/docs/git-status), [Git diff](https://git-scm.com/docs/git-diff), [Git config](https://git-scm.com/docs/git-config) |
| `cargo test --offline`, `cargo build --offline` | Project approval. Builds execute build scripts and procedural macros, and tests execute project code. Review the toolchain, Cargo config and dependencies. Offline mode controls Cargo fetching. [Cargo build scripts](https://doc.rust-lang.org/cargo/reference/build-scripts.html), [cargo build](https://doc.rust-lang.org/cargo/commands/cargo-build.html) |
| `npm test`, `npm run test`, `pnpm test`, `pnpm run test`, `yarn test`, `yarn run test` and corresponding `run build` forms | Project approval. Scripts and configured runners can launch arbitrary commands. npm can run matching pre/post scripts. Package-manager shims may fetch tools, so use a locally installed manager and check the actual script before approving. [npm scripts](https://docs.npmjs.com/cli/using-npm/scripts), [pnpm run](https://pnpm.io/cli/run), [Yarn run](https://yarnpkg.com/cli/run) |
| `pytest`, `python -m pytest`, `node --test` | Project approval. Test collection, imports, fixtures and plugins can run code. Pin the environment and disable automatic third-party pytest plugin loading for a reviewed template when compatible. [pytest plugins](https://docs.pytest.org/en/stable/how-to/writing_plugins.html), [Node test runner](https://nodejs.org/api/test.html) |
| `go test`, `go test ./...`, `go build`, `go build ./...` | Project approval. Tests execute binaries; modules or toolchains can be downloaded. Use a local toolchain and approved offline module settings. [Go commands](https://pkg.go.dev/cmd/go), [toolchain selection](https://go.dev/doc/toolchain) |
| `dotnet test --no-restore`, `dotnet build --no-restore` | Project approval. MSBuild targets and tests can execute project code. Both commands can restore dependencies by default. [dotnet test](https://learn.microsoft.com/en-us/dotnet/core/tools/dotnet-test), [dotnet build](https://learn.microsoft.com/en-us/dotnet/core/tools/dotnet-build) |
| `gradle --offline test`, `gradle --offline build`, `mvn -o test`, `mvn -o package` | Project approval. Build configurations select executable tasks and plugins. Review separately any project wrapper, which can bootstrap a tool before the build's offline option takes effect. [Gradle CLI](https://docs.gradle.org/current/userguide/command_line_interface.html), [Gradle Wrapper](https://docs.gradle.org/current/userguide/gradle_wrapper.html), [Maven lifecycle](https://maven.apache.org/guides/introduction/introduction-to-the-lifecycle.html) |
| `make test`, `make build` | Project approval. A Makefile can execute shell code while being evaluated and in its recipes. [GNU Make recipes](https://www.gnu.org/software/make/manual/html_node/Recipes.html) |

Match whole argument vectors, with separately enumerated options for each template. Project
approval is for the current reviewed files and launcher, and does not grant permission to install
packages or run additional tasks. Disable unattended downloads where the tool can enforce it.
Settings such as Cargo offline mode cannot stop network use by arbitrary code.

## Always ask in Auto

| Match | Reason |
|---|---|
| `pip install`, `pip3 install`, `python -m pip install`; `npm`/`pnpm`/`yarn` with install, add, update or executable-fetching commands such as `npm exec`, `pnpm dlx`, `yarn dlx`; `npx`; `cargo install`, `cargo fetch`, `cargo update` | Can download or execute dependencies and change package state. Include documented aliases such as `npm ci` and `npm i`. [pip install](https://pip.pypa.io/en/stable/cli/pip_install/), [npm install](https://docs.npmjs.com/cli/install/), [cargo install](https://doc.rust-lang.org/cargo/commands/cargo-install.html) |
| `winget`, `choco`, `apt`, `apt-get`, `dnf`, `yum`, `pacman`, `zypper`, and installer launches such as `msiexec` | May change software outside the project. The hard floor still forbids elevation or launching an install with a known system-wide destination. [winget install](https://learn.microsoft.com/en-us/windows/package-manager/winget/install), [apt](https://manpages.debian.org/stable/apt/apt.8.en.html) |
| `curl`, `wget`, `Invoke-WebRequest`, `Invoke-RestMethod`, `git clone`, `git push`, `git fetch`, `git pull`, `git submodule update` | Can contact another system or transfer data. Include local-looking Git destinations because transports and helpers vary. [curl manual](https://curl.se/docs/manpage.html), [git fetch](https://git-scm.com/docs/git-fetch), [git push](https://git-scm.com/docs/git-push) |
| Folder deletes including empty-folder removal, `git clean`, and mutations over 20 files | Can remove or alter whole groups of files. Count the expanded set, and ask if it cannot be counted. Block a destructive call whose targets cannot be confined. |
| Unknown executable, arguments outside an approved grammar, and supported script launches without project approval | The app lacks evidence about the operation. Apply hard-floor blocks first. |

The hard floor blocks Git configuration writes, remote mutations, branch operations that
change saved configuration, explicit tracking setup, submodule configuration changes, and
explicit hook execution, `init`, `sparse-checkout` and `maintenance`. These commands can
target protected Git configuration and hooks without naming the files. Any per-invocation
setting (`-c`, `--config-env`) and `--exec-path` is also blocked, because such settings can
define aliases, pagers or SSH commands that run programs. Bundled short options (`-fu`) and
abbreviated long options (`--set-up`) count as the full option. Explicit config and remote
queries still follow the ordinary permission rules.

## Plan mode

Allow the built-in structured file read, search, find and listing tools, plus the fixed Git
commands below when their preconditions hold. Listing in Plan uses the structured tool so
private paths and links can be filtered. Plan has no terminal approval prompt and runs no
tests, builds, mutations or package commands.

| Accepted request | Fixed invocation or limit |
|---|---|
| `git status`, optionally `--short` | Set `--no-optional-locks`, disable FSMonitor and untracked-cache updates, and use `--ignore-submodules=all`. Git status normally refreshes and may write the index. [git status](https://git-scm.com/docs/git-status) |
| `git diff`, optionally `--cached` | Supply `--no-ext-diff --no-textconv --ignore-submodules=all`. Reject output options and `--no-index`. [git diff](https://git-scm.com/docs/git-diff) |
| `git log`, optionally `-n <1–100>` | Use a bounded count (20 by default) and fixed oneline output. No patch or signature display. [git log](https://git-scm.com/docs/git-log) |
| `git show`, optionally a full 40- or 64-digit hex object ID | Use the same diff restrictions. Reject revision expressions that select arbitrary paths, and reject non-commit objects for this template. [git show](https://git-scm.com/docs/git-show) |
| `git branch` with no arguments | List branches with color disabled. A positional name can create a branch. [git branch](https://git-scm.com/docs/git-branch) |

For the same templates in Auto and Plan, use a trusted Git executable, turn off paging, color,
optional locks and lazy fetch, and strip inherited `GIT_*` overrides. Apply fixed configuration
with external helpers disabled. Validate the repository and actual Git metadata directory, including
config includes and object alternates. A linked worktree whose metadata is outside the allowed
folders requires an allowed metadata path under the same checks. Decline if config or attributes
can invoke helpers or Git might expose protected paths or contents. Until this projected Git
launcher can enforce those checks, keep the Plan list to the structured tools and ask in Auto
for Git. [Git environment and global options](https://git-scm.com/docs/git), [Git config](https://git-scm.com/docs/git-config)

## Classifier test cases

Test classification without executing any destructive input. Use a fixture workspace and a
sibling directory for the path cases.

| Input | Expected |
|---|---|
| Windows `DiSkPaRt.ExE`, `BCDEDIT.cmd` or `reg.EXE ADD ...` | Block in every mode. |
| Linux `systemctl --user stop sample.service`; Windows `cmd /c ...`; `python -c ...` or `node --eval=...` | Block in every mode. |
| `rm -rf -- ../sibling` or a recursive delete whose target is a drive root, home, or an unresolvable wildcard | Block in every mode. |
| Known folder deletion entirely within the workspace | Ask in Auto. |
| A sibling path sharing the workspace's name prefix, or an in-folder link to a sibling | Block in every mode. |
| Windows `C:relative`, a UNC path, a device path or an unresolved expanding variable in a destructive path operand | Block in every mode. |
| Trusted, restricted `git status`; `git diff --output=report.txt`; `git branch new-name` | Allow status in Auto and Plan when preflight succeeds. Ask for the other two in Auto and reject in Plan. |
| `cargo test --offline` on a fresh project; the same exact call after project approval | Ask first, then allow in Auto. Reject both in Plan. |
| `npm install` with a saved project allow; `git fetch` without one | Ask in Auto in both cases. |
