use super::{Plan, inline_code, is_shell, policy};
use std::path::{Component, Path};

pub(super) fn name(path: &Path) -> String {
    let base = path.file_name().unwrap_or_default().to_string_lossy();
    #[cfg(windows)]
    {
        let base = base.to_ascii_lowercase();
        [".exe", ".cmd", ".bat", ".ps1"]
            .iter()
            .find_map(|ext| base.strip_suffix(ext))
            .unwrap_or(&base)
            .to_owned()
    }
    #[cfg(not(windows))]
    base.into_owned()
}

pub(super) fn forbidden(program: &str, args: &[String]) -> Option<&'static str> {
    let words: Vec<_> = args.iter().map(String::as_str).collect();
    if matches!(
        program,
        "wsl"
            | "ssh"
            | "xargs"
            | "busybox"
            | "env"
            | "runas"
            | "psexec"
            | "sudo"
            | "doas"
            | "su"
            | "pkexec"
    ) {
        return Some("Elevation and unchecked delegation are blocked.");
    }
    if program == "git" && git_changes_protected_config(&words) {
        return Some("Git operations that change repository configuration or hooks are blocked.");
    }
    if system_change(program, &words) {
        return Some("This system operation is on the never-allowed list.");
    }
    None
}

fn git_changes_protected_config(mut args: &[&str]) -> bool {
    while let Some((flag, rest)) = args.split_first() {
        if !flag.starts_with('-') {
            break;
        }
        let (option, attached) = flag
            .split_once('=')
            .map_or((*flag, None), |(k, v)| (k, Some(v)));
        let separate = matches!(
            option,
            "-C" | "-c" | "--config-env" | "--git-dir" | "--work-tree" | "--namespace"
        );
        // Per-invocation configuration can define aliases that run programs (`alias.x=!cmd`),
        // pagers, SSH commands, filters and hook paths, so any `-c` or `--config-env` is
        // refused, and so is moving Git's helper directory.
        if matches!(option, "-c" | "--config-env" | "--exec-path") {
            return true;
        }
        args = if separate && attached.is_none() {
            rest.get(1..).unwrap_or_default()
        } else {
            rest
        };
    }
    let Some((command, args)) = args.split_first() else {
        return false;
    };
    match *command {
        "config" => {
            // Keep explicit read operations. Bare keys with a value are legacy writes.
            let mut args = args;
            while let [flag, rest @ ..] = args {
                if !matches!(
                    *flag,
                    "--local"
                        | "--global"
                        | "--system"
                        | "--worktree"
                        | "--no-includes"
                        | "--includes"
                ) {
                    break;
                }
                args = rest;
            }
            !matches!(
                args,
                [
                    "get"
                        | "get-all"
                        | "get-regexp"
                        | "get-urlmatch"
                        | "list"
                        | "--get"
                        | "--get-all"
                        | "--get-regexp"
                        | "--get-urlmatch"
                        | "--list"
                        | "-l",
                    ..
                ]
            ) || args.iter().any(|arg| {
                matches!(
                    *arg,
                    "--add"
                        | "--replace-all"
                        | "--unset"
                        | "--unset-all"
                        | "--rename-section"
                        | "--remove-section"
                        | "--edit"
                        | "-e"
                )
            })
        }
        "remote" => !matches!(
            args,
            [] | ["-v" | "--verbose"]
                | ["show" | "get-url", ..]
                | ["-v" | "--verbose", "show" | "get-url", ..]
        ),
        "branch" => args.iter().any(|arg| {
            git_option(
                arg,
                "tumMcCdD",
                &[
                    "--set-upstream-to",
                    "--unset-upstream",
                    "--track",
                    "--edit-description",
                    "--move",
                    "--copy",
                    "--delete",
                ],
            )
        }),
        "checkout" | "switch" => args.iter().any(|arg| git_option(arg, "t", &["--track"])),
        "push" => args
            .iter()
            .any(|arg| git_option(arg, "u", &["--set-upstream"])),
        // These write repository configuration (or hooks, for `init` in an existing repo).
        "init" | "sparse-checkout" | "maintenance" => true,
        "submodule" => {
            matches!(
                args,
                [
                    "add" | "init" | "deinit" | "sync" | "set-url" | "set-branch",
                    ..
                ]
            ) || matches!(args, ["update", rest @ ..] if rest.contains(&"--init"))
        }
        "hook" => matches!(args, ["run", ..]),
        _ => false,
    }
}

/// Whether `arg` is one of the given Git options. Short options may be bundled (`-fu`), and Git
/// accepts any unambiguous prefix of a long option (`--set-up`), so both forms count.
fn git_option(arg: &str, short: &str, long: &[&str]) -> bool {
    if let Some(name) = arg.strip_prefix("--") {
        let name = name.split('=').next().unwrap_or_default();
        return name.len() >= 2 && long.iter().any(|option| option[2..].starts_with(name));
    }
    arg.strip_prefix('-')
        .is_some_and(|flags| flags.chars().any(|flag| short.contains(flag)))
}

#[cfg(windows)]
fn system_change(program: &str, args: &[&str]) -> bool {
    let args: Vec<_> = args.iter().map(|arg| arg.to_ascii_lowercase()).collect();
    let first = args.first().map_or("", String::as_str);
    let service_verb = |word: &str| {
        matches!(
            word,
            "create"
                | "config"
                | "delete"
                | "start"
                | "stop"
                | "pause"
                | "continue"
                | "control"
                | "failure"
                | "failureflag"
                | "sdset"
                | "description"
                | "privs"
                | "sidtype"
                | "triggerinfo"
                | "preferrednode"
        )
    };
    match program {
        "diskpart"
        | "format"
        | "mountvol"
        | "convert"
        | "fsutil"
        | "diskmgmt.msc"
        | "bcdedit"
        | "bcdboot"
        | "bootrec"
        | "bootsect"
        | "reagentc"
        | "regedit"
        | "regini"
        | "shutdown"
        | "logoff"
        | "takeown"
        | "cacls"
        | "gpedit.msc"
        | "diskshadow"
        | "vssadmin"
        | "manage-bde"
        | "clear-disk"
        | "initialize-disk"
        | "set-disk"
        | "new-partition"
        | "remove-partition"
        | "resize-partition"
        | "set-partition"
        | "format-volume"
        | "restart-computer"
        | "stop-computer"
        | "set-acl"
        | "set-mppreference"
        | "add-mppreference"
        | "remove-mppreference"
        | "set-netfirewallprofile"
        | "disable-netfirewallrule"
        | "remove-netfirewallrule"
        | "set-netfirewallrule"
        | "new-netfirewallrule" => true,
        "reg" => matches!(
            first,
            "add" | "delete" | "copy" | "import" | "restore" | "load" | "unload"
        ),
        "sc" => args.iter().take(2).any(|arg| service_verb(arg)),
        "net" | "net1" => match first {
            "start" => args.len() > 1,
            "stop" | "pause" | "continue" => true,
            "user" | "group" | "localgroup" => {
                args.iter().skip(1).any(|arg| arg.starts_with('/')) || args.len() > 2
            }
            _ => false,
        },
        "schtasks" => !matches!(first, "/query" | "/?"),
        "icacls" => args.iter().any(|arg| {
            matches!(
                arg.split(':').next().unwrap_or(""),
                "/grant"
                    | "/deny"
                    | "/remove"
                    | "/reset"
                    | "/restore"
                    | "/substitute"
                    | "/setowner"
                    | "/setintegritylevel"
                    | "/inheritance"
            )
        }),
        "netsh" => {
            args.iter().any(|arg| arg == "-f")
                || args
                    .iter()
                    .position(|arg| matches!(arg.as_str(), "advfirewall" | "firewall"))
                    .is_some_and(|i| {
                        !args[i + 1..]
                            .iter()
                            .any(|arg| matches!(arg.as_str(), "show" | "help" | "?"))
                    })
        }
        "start-process" => args.iter().any(|arg| arg == "runas"),
        _ => program
            .split_once('-')
            .is_some_and(|(verb, noun)| match noun {
                "service" => matches!(
                    verb,
                    "new" | "set" | "remove" | "start" | "stop" | "restart" | "suspend" | "resume"
                ),
                "localuser" | "localgroup" | "localgroupmember" => matches!(
                    verb,
                    "new" | "set" | "enable" | "disable" | "rename" | "add" | "remove"
                ),
                _ => false,
            }),
    }
}

#[cfg(not(windows))]
fn system_change(program: &str, args: &[&str]) -> bool {
    let action = args.iter().find(|arg| !arg.starts_with('-')).copied();
    match program {
        "fdisk" | "sfdisk" | "cfdisk" | "gdisk" | "sgdisk" | "parted" | "wipefs" | "blkdiscard"
        | "mkfs" | "mkswap" | "grub-install" | "grub-mkconfig" | "update-grub" | "efibootmgr"
        | "shutdown" | "reboot" | "halt" | "poweroff" | "init" | "telinit" | "update-rc.d"
        | "chkconfig" | "useradd" | "userdel" | "usermod" | "groupadd" | "groupdel"
        | "groupmod" | "gpasswd" | "passwd" | "chpasswd" | "visudo" | "chmod" | "chown"
        | "chgrp" | "setfacl" | "setcap" | "nft" | "iptables" | "ip6tables" | "ufw"
        | "firewall-cmd" | "setenforce" | "aa-disable" | "insmod" | "rmmod" | "modprobe" => true,
        "mount" | "umount" | "swapon" | "swapoff" => action.is_some(),
        "dd" => args
            .iter()
            .find_map(|arg| arg.strip_prefix("of="))
            .is_none_or(str::is_empty),
        "bootctl" => action.is_some_and(|verb| {
            matches!(
                verb,
                "install" | "update" | "remove" | "set-default" | "set-oneshot"
            )
        }),
        "systemctl" => !matches!(
            action,
            Some(
                "status"
                    | "show"
                    | "cat"
                    | "is-active"
                    | "is-enabled"
                    | "list-units"
                    | "list-unit-files"
            )
        ),
        "service" | "rc-service" => args.get(1) != Some(&"status"),
        "crontab" => args != ["-l"],
        "loginctl" => {
            action.is_some_and(|verb| verb.starts_with("terminate-") || verb.starts_with("kill-"))
        }
        "sysctl" => args.iter().any(|arg| {
            arg.contains('=')
                || matches!(*arg, "-w" | "--write" | "-p" | "--load" | "--system")
                || arg.starts_with("-p")
                || arg.starts_with("--load=")
        }),
        _ => program.starts_with("mkfs."),
    }
}

pub(super) fn needs_inline_approval(path: &Path, args: &[String]) -> bool {
    is_shell(path) || inline_code(path, args)
}

fn unsupported_shell(program: &str, args: &[String]) -> bool {
    if !is_shell(Path::new(program)) {
        return false;
    }
    if args.is_empty() || args.iter().any(|arg| arg == "-") {
        return true;
    }
    if matches!(program, "powershell" | "pwsh") {
        let encoded = args.iter().any(|arg| {
            let flag = arg.to_ascii_lowercase();
            let flag = flag.trim_start_matches('-');
            flag == "ec" || (!flag.is_empty() && "encodedcommand".starts_with(flag))
        });
        return encoded
            || !args.iter().any(|arg| {
                let flag = arg.to_ascii_lowercase();
                matches!(
                    flag.as_str(),
                    "-c" | "-command" | "-commandwithargs" | "-f" | "-file"
                )
            });
    }
    if program == "cmd" {
        return !args
            .iter()
            .any(|arg| arg.to_ascii_lowercase().starts_with("/c"));
    }
    !args
        .iter()
        .any(|arg| !arg.starts_with('-') || arg == "--command" || arg.starts_with("--command="))
}

pub(super) fn validate(plan: &Plan) -> Result<(), &'static str> {
    for exe in [&plan.executable, &plan.target, Path::new(&plan.program)] {
        let program = name(exe);
        if let Some(reason) = forbidden(&program, &plan.args) {
            return Err(reason);
        }
        if unsupported_shell(&program, &plan.args) {
            return Err("Interactive, encoded and stdin-driven shells are blocked.");
        }
    }
    let program = name(Path::new(&plan.program));
    let words: Vec<_> = plan.args.iter().map(String::as_str).collect();
    let git_clean = program == "git" && words.contains(&"clean");
    let find_delete = program == "find" && words.contains(&"-delete");
    let tree_delete = matches!(
        program.as_str(),
        "rm" | "rmdir" | "rd" | "del" | "erase" | "robocopy" | "rsync"
    ) || git_clean
        || find_delete;
    if git_clean || find_delete {
        return Err("The command's implicit delete targets cannot be checked.");
    }
    if is_shell(Path::new(&program)) && shell_has_blocked_literal(plan) {
        return Err("The shell arguments contain a blocked system operation or an outside path.");
    }
    let mut delete_operands = 0;
    let root = plan.place.root.to_string_lossy().into_owned();
    let folders = [root];
    for (index, arg) in plan.args.iter().enumerate() {
        // Windows command switches and URL schemes are distinct from filesystem paths.
        if cfg!(windows)
            && matches!(
                program.as_str(),
                "cmd"
                    | "rd"
                    | "rmdir"
                    | "del"
                    | "erase"
                    | "robocopy"
                    | "icacls"
                    | "reg"
                    | "schtasks"
                    | "net"
                    | "net1"
            )
            && arg.starts_with('/')
            && !arg[1..].contains(['/', '\\'])
            && arg[1..].chars().all(|c| c.is_ascii_alphabetic())
        {
            continue;
        }
        if arg.starts_with('@') {
            return Err("Response files cannot be checked by the command launcher.");
        }
        let path_flag = |flag: &str| {
            matches!(
                flag.to_ascii_lowercase().as_str(),
                "--manifest-path"
                    | "--target-dir"
                    | "--prefix"
                    | "--cwd"
                    | "--directory"
                    | "--output"
                    | "--git-dir"
                    | "--work-tree"
                    | "--config-file"
                    | "-c"
                    | "-o"
                    | "-file"
                    | "-f"
                    | "-i"
                    | "-l"
                    | "if"
                    | "of"
            ) && (flag != "-c" || program == "git")
        };
        let (flag, operand) = arg.split_once('=').unwrap_or(("", arg));
        let attached = ["-I", "-L", "-o", "-C"]
            .iter()
            .find_map(|flag| operand.strip_prefix(flag).filter(|path| !path.is_empty()));
        let candidate = attached.unwrap_or(operand);
        let path = Path::new(candidate);
        let delete_operand = tree_delete && !arg.starts_with('-');
        let explicit = path_flag(flag)
            || attached.is_some()
            || index.checked_sub(1).is_some_and(|i| path_flag(words[i]))
            || delete_operand
            || matches!(
                program.as_str(),
                "cp" | "mv" | "copy" | "move" | "cat" | "type" | "ls" | "mkdir" | "touch" | "dd"
            ) && !arg.starts_with('-');
        if delete_operand {
            delete_operands += 1;
        }
        if (!explicit
            && !candidate.contains(['/', '\\'])
            && !(cfg!(windows)
                && candidate.contains(':')
                && !candidate.contains("::")
                && candidate != "no:cacheprovider")
            && !candidate.starts_with('.'))
            || candidate.starts_with("https://")
            || candidate.starts_with("http://")
        {
            continue;
        }
        if candidate.starts_with('-') && !explicit {
            continue;
        }
        // Inline strings are opaque code and are never covered by saved approvals.
        if needs_inline_approval(Path::new(&program), &plan.args)
            && candidate.contains(char::is_whitespace)
            && !path.is_absolute()
            && !explicit
        {
            continue;
        }
        if path.components().any(|part| part == Component::ParentDir)
            || candidate.contains(['*', '?', '~', '$', '%', '!'])
            || matches!(path.components().next(), Some(Component::Prefix(_))) && !path.is_absolute()
            || cfg!(windows) && candidate.starts_with(['/', '\\']) && !path.is_absolute()
        {
            return Err("A command path is ambiguous or expands to unchecked files.");
        }
        let absolute = plan.place.abs.join(path);
        let Some(absolute) = absolute.to_str() else {
            return Err("A command path could not be checked.");
        };
        let checked = policy::resolve_allowed(&folders, absolute);
        if tree_delete
            && checked
                .as_ref()
                .is_ok_and(|p| policy::key(&p.abs) == policy::key(&p.root))
        {
            return Err("Deleting a workspace root is blocked.");
        }
        if checked.is_err() && policy::resolve_place(&folders, absolute).is_err() {
            return Err(
                "A command argument points outside the project or to a private or redirected path.",
            );
        }
    }
    if tree_delete && delete_operands == 0 {
        return Err("The delete targets cannot be checked.");
    }
    Ok(())
}

fn shell_has_blocked_literal(plan: &Plan) -> bool {
    let folders = [plan.place.root.to_string_lossy().into_owned()];
    for arg in &plan.args {
        let normalized = arg.trim_start_matches(['"', '\'']);
        let normalized = if cfg!(windows)
            && normalized
                .get(..2)
                .is_some_and(|f| f.eq_ignore_ascii_case("/c"))
        {
            &normalized[2..]
        } else {
            normalized
        };
        for statement in normalized.split([';', '|', '&']) {
            let mut parts = statement
                .split_whitespace()
                .map(|p| p.trim_matches(['\"', '\'']));
            let Some(first) = parts.next() else { continue };
            let program = name(Path::new(first.rsplit('\\').next().unwrap_or(first)));
            let rest: Vec<_> = parts.map(str::to_owned).collect();
            if forbidden(&program, &rest).is_some()
                || rest.iter().any(|part| {
                    let lower = part.to_ascii_lowercase();
                    part.starts_with("../")
                        || part.starts_with("..\\")
                        || lower.starts_with("hklm:")
                        || lower.starts_with("hkcu:")
                        || lower.starts_with("registry::")
                })
            {
                return true;
            }
            let delete = matches!(
                program.as_str(),
                "remove-item" | "rm" | "rmdir" | "rd" | "ri" | "del" | "erase"
            );
            let path_command = delete
                || matches!(
                    program.as_str(),
                    "copy-item"
                        | "move-item"
                        | "get-content"
                        | "set-content"
                        | "copy"
                        | "move"
                        | "cp"
                        | "mv"
                        | "cat"
                        | "type"
                );
            if path_command
                && rest.iter().any(|part| {
                    let path = Path::new(part);
                    if delete && part.contains(['*', '?', '$', '%', '!']) {
                        return true;
                    }
                    let has_prefix = matches!(path.components().next(), Some(Component::Prefix(_)));
                    if !path.has_root() && !has_prefix && !part.starts_with('.') {
                        return false;
                    }
                    if has_prefix && !path.is_absolute() {
                        return true;
                    }
                    if cfg!(windows) && !path.is_absolute() && path.has_root() {
                        let cmd_switch =
                            matches!(program.as_str(), "rd" | "rmdir" | "del" | "erase")
                                && matches!(
                                    part.to_ascii_lowercase().as_str(),
                                    "/s" | "/q" | "/f" | "/p"
                                );
                        return !cmd_switch;
                    }
                    let joined = plan.place.abs.join(path);
                    let Some(joined) = joined.to_str() else {
                        return true;
                    };
                    match policy::resolve_allowed(&folders, joined) {
                        Ok(place) => delete && policy::key(&place.abs) == policy::key(&place.root),
                        Err(_) => policy::resolve_place(&folders, joined).is_err(),
                    }
                })
            {
                return true;
            }
        }
    }
    false
}

pub(super) fn auto_ask(program: &str, args: &[String]) -> bool {
    let first = args.first().map(String::as_str);
    match program {
        "curl" | "wget" | "winget" | "choco" | "apt" | "apt-get" | "dnf" | "yum" | "pacman"
        | "zypper" | "msiexec" | "npx" | "bunx" | "rm" | "rmdir" | "rd" | "del" | "erase"
        | "robocopy" | "rsync" | "find" | "invoke-webrequest" | "invoke-restmethod" => true,
        "cargo" => matches!(first, Some("install" | "fetch" | "update")),
        "npm" | "pnpm" | "yarn" => !matches!(
            args.iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .as_slice(),
            ["test"] | ["run", "test" | "build"]
        ),
        "git" => args.iter().any(|a| {
            matches!(
                a.as_str(),
                "clone" | "push" | "fetch" | "pull" | "clean" | "submodule"
            )
        }),
        p if p.starts_with("pip") => args.iter().any(|arg| arg == "install"),
        p if p.starts_with("python") => args.iter().any(|arg| arg == "pip"),
        _ => false,
    }
}
