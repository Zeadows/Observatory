//! The Linux limits: Landlock for files, seccomp for the network.
//!
//! Everything that can allocate, open a file or fail in an interesting way happens in
//! Observatory before the fork ([`prepare`]): the Landlock ruleset is a finished file
//! descriptor and the seccomp filter a finished array. Between fork and exec the child only
//! makes system calls ([`Enforced::apply`]), which is what a forked child of a program with
//! several threads may do. That is why this needs no helper program.
//!
//! Known limits, all in the record or the design note:
//! - Reading isn't limited.
//! - Landlock doesn't cover permissions, times and extended attributes, so a program can still
//!   change those on files of yours outside the folders.
//! - A file in the workspace that is also hard-linked somewhere else is one file, and changing
//!   it changes both names.
//! - Before Landlock ABI 9 a program can still ask another program of yours to act for it over
//!   that program's Unix socket (`services` in `gaps`), unless the setting `blockServices` in
//!   `commandLimits` is on.

use super::{NETWORK_KERNEL, NETWORK_SETTINGS, Setup};
use crate::dev::{commands::Plan, policy};
use landlock::{
    ABI, Access, AccessFs, AccessNet, BitFlags, CompatLevel, Compatible, PathBeneath, PathFd,
    PathFdError, Ruleset, RulesetAttr, RulesetCreated, RulesetCreatedAttr, RulesetError, Scope,
};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

// ---------- what a command may write besides its folders ----------

/// Devices tools open for writing. They hold no data of yours. `/dev/tty` is the program's own
/// terminal; a command starts without one (see `process.rs`), so it can't type into the
/// terminal Observatory was started from.
const DEVICES: &[&str] = &[
    "/dev/null",
    "/dev/zero",
    "/dev/full",
    "/dev/random",
    "/dev/urandom",
    "/dev/tty",
];

/// Shared memory: POSIX semaphores live here, and Python's `multiprocessing` stops without
/// them. It is memory, not a disk, but every program of yours shares it, so only plain files are
/// allowed: no folders, links, sockets or pipes.
const SHARED_MEMORY: &str = "/dev/shm";

/// The settings that move a tool's temporary files into the command's own folder.
const TEMP: &[&str] = &["TMPDIR", "TMP", "TEMP"];

/// Every setting that points a tool's cache into the command's cache folder, with the reason.
/// Only for tools that stop or complain when their usual place in the home folder can't be
/// written. The tool makes the folder itself.
///
/// Left alone on purpose, because the tool reads downloads there while offline and carries on
/// when it can't write: `CARGO_HOME`, Go's module cache, npm's cache, Maven's repository.
const CACHES: &[(&str, &str)] = &[
    // Go keeps build results in the home folder and stops when it can't.
    ("GOCACHE", "go-build"),
    // .NET writes a first-run marker in the home folder and stops when it can't.
    ("DOTNET_CLI_HOME", "dotnet"),
    // npm writes a log for every run and warns each time when it can't.
    ("npm_config_logs_dir", "npm-logs"),
    // pip warns and turns its cache off; uv stops.
    ("PIP_CACHE_DIR", "pip"),
    ("UV_CACHE_DIR", "uv"),
];

/// `DOTNET_CLI_HOME` moves NuGet's packages too, and an empty folder would break every offline
/// build. This points it back at the ones in the home folder (`HOME/.nuget/packages`), readable
/// and not writable like the other tools' downloads.
const NUGET: &str = "NUGET_PACKAGES";

/// Where a program keeps locks and sockets while it runs. Commands never got the desktop's own.
/// Without one, .NET (10 and newer) makes its named locks in the home folder and stops when it can't.
const RUNTIME: &str = "XDG_RUNTIME_DIR";

/// Tells .NET builds to compile without the shared compiler program. That one listens in `/tmp`,
/// whatever `TMPDIR` says, so it can't start here and each build would wait for it first.
const DOTNET_COMPILER: (&str, &str) = ("UseSharedCompilation", "false");

/// Set only when the command already has it (the quick Python check). Python runs what it finds
/// there, so it always goes with the command's temporary files and is never kept.
const PYCACHE: (&str, &str) = ("PYTHONPYCACHEPREFIX", "pycache");

/// Java ignores `TMPDIR` and always uses `/tmp`. The setting makes Java print one line, so only
/// these programs get it.
const JAVA_PROGRAMS: &[&str] = &["java", "mvn", "gradle"];
const JAVA_SETTING: &str = "JAVA_TOOL_OPTIONS";

// ---------- preparing ----------

/// What [`prepare`] will be able to turn on, for the warnings shown before a command runs.
pub fn access() -> super::Access {
    let level = landlock_abi().ok().map(|abi| abi as i32);
    super::Access {
        files: level.is_some(),
        can_empty: level.is_some_and(|level| level < 3),
        network: seccomp_supported() && system_call_filter(false).is_some(),
        services: level.is_none_or(|level| level < SERVICES_LEVEL),
    }
}

/// What the child turns on for itself.
pub struct Enforced {
    ruleset: Option<OwnedFd>,
    filter: Option<Vec<libc::sock_filter>>,
}

/// Prepares the limits for `plan`. A `read_only` command (Observatory's own Git calls) may
/// change nothing but the devices. An error means the kernel has Landlock but it couldn't be
/// set up, so the command must not run.
///
/// `block_services` refuses every connection to a local socket where Landlock can't tell them
/// apart. Observatory's own Git calls need none, so they always get it.
pub fn prepare(plan: &Plan, read_only: bool, block_services: bool) -> Result<Setup, String> {
    let level = landlock_abi();
    let sorts_sockets = level.is_ok_and(|abi| abi as i32 >= SERVICES_LEVEL);
    let block_services = (block_services || read_only) && !sorts_sockets;
    let filter = seccomp_supported()
        .then(|| system_call_filter(block_services))
        .flatten();
    let block_services = block_services && filter.is_some();
    let network = if filter.is_some() {
        NETWORK_KERNEL
    } else {
        NETWORK_SETTINGS
    };
    let abi = match level {
        Ok(abi) => abi,
        Err(reason) => {
            let mechanism = filter.is_some().then_some("seccomp");
            return Ok(Setup {
                env: Vec::new(),
                report: json!({
                    "writesLimited": false,
                    "writable": [],
                    "ownFolders": [],
                    "sharedFolders": [],
                    "skipped": [],
                    // Any file can be changed, so only the way round the network counts here.
                    "gaps": if filter.is_some() && !block_services {
                        json!(["services"])
                    } else {
                        json!([])
                    },
                    "alsoBlocked": also_blocked(None, filter.is_some(), block_services),
                    "redirected": [],
                    "readsLimited": false,
                    "network": network,
                    "mechanism": mechanism,
                    "reason": reason,
                }),
                enforced: Enforced {
                    ruleset: None,
                    filter,
                },
                _temp: None,
            });
        }
    };
    let failed = |e: &dyn std::fmt::Display| {
        format!("Linux’s file limits could not be set up, so nothing was run: {e}")
    };
    let inside = inside_rights(abi);
    let mut rules = new_ruleset(abi).map_err(|e| failed(&e))?;
    let mut writable = Vec::new();
    let mut own = Vec::new();
    let mut shared = Vec::new();
    let mut skipped = Vec::new();
    let mut env = Vec::new();
    let mut temp = None;
    if !read_only {
        // The folder is opened once, checked to be what its path says, and the rule holds that
        // very folder. Swapping the path for a link afterwards changes nothing.
        let root = &plan.place.root;
        rules = open_folder(root)
            .and_then(|folder| {
                rules
                    .add_rule(PathBeneath::new(&folder.file, inside))
                    .map_err(|e| e.to_string())
            })
            .map_err(|e| failed(&e))?;
        // The record has names, not paths: an exported chat shouldn't list my folders. The
        // project's own path is in the command's record already.
        writable.push(PROJECT.to_owned());
        let mut held = vec![root.as_path()];
        for folder in &plan.folders {
            if policy::key(folder) == policy::key(root) {
                continue;
            }
            // The command starts in `root`. Another folder that is gone (an unplugged drive) or
            // became a link is only left out.
            match open_folder(folder) {
                Ok(opened) => {
                    rules = rules
                        .add_rule(PathBeneath::new(&opened.file, inside))
                        .map_err(|e| failed(&e))?;
                    writable.push(label(folder, &plan.folders));
                    held.push(folder);
                }
                Err(reason) => {
                    skipped.push(json!({"folder": label(folder, &plan.folders), "reason": reason}))
                }
            }
        }
        let cache = (!plan.syntax_check()).then(|| home::cache_name(plan.remote, &held));
        let run = home::RunFolder::new(cache.as_deref()).map_err(|e| {
            format!("Observatory’s folder for commands could not be made, so nothing was run: {e}")
        })?;
        // Without kept caches they are inside the temporary folder.
        let kept = cache.as_ref().map(|_| (&run.cache, "cache"));
        for (path, name) in std::iter::once((&run.temp, "temp")).chain(kept) {
            let opened = PathFd::new(path).map_err(|e| failed(&e))?;
            rules = rules
                .add_rule(PathBeneath::new(opened, inside))
                .map_err(|e| failed(&e))?;
            own.push(name);
        }
        if let Some(memory) = open_if_there(SHARED_MEMORY).map_err(|e| failed(&e))? {
            rules = rules
                .add_rule(PathBeneath::new(memory, shared_memory_rights(abi)))
                .map_err(|e| failed(&e))?;
            shared.push(SHARED_MEMORY);
        }
        env = settings(plan, &run);
        temp = Some(run);
    }
    let device_rights = AccessFs::from_write(abi) & AccessFs::from_file(abi);
    for device in DEVICES {
        if let Some(device) = open_if_there(device).map_err(|e| failed(&e))? {
            rules = rules
                .add_rule(PathBeneath::new(device, device_rights))
                .map_err(|e| failed(&e))?;
        }
    }
    let ruleset: Option<OwnedFd> = rules.into();
    // The crate gives no descriptor only when it decided the kernel can't do any of it.
    let ruleset = ruleset.ok_or_else(|| failed(&"the kernel gave no ruleset"))?;
    #[cfg(test)]
    let ruleset = super::tests::sabotage(ruleset);

    let redirected: Vec<_> = env.iter().map(|(name, _)| name).collect();
    let mechanism = format!(
        "Landlock ABI {abi}{}",
        if filter.is_some() { " + seccomp" } else { "" }
    );
    let report = json!({
        "writesLimited": true,
        "writable": writable,
        "ownFolders": own,
        "sharedFolders": shared,
        "skipped": skipped,
        "gaps": gaps(abi, block_services),
        "alsoBlocked": also_blocked(Some(abi), filter.is_some(), block_services),
        "redirected": redirected,
        "readsLimited": false,
        "network": network,
        "mechanism": mechanism,
        "reason": Value::Null,
    });
    Ok(Setup {
        env,
        report,
        enforced: Enforced {
            ruleset: Some(ruleset),
            filter,
        },
        _temp: temp,
    })
}

/// The project folder in the record's `writable`; its path is the record's `project`.
const PROJECT: &str = ".";

/// A workspace folder's name for the record, with the folder it is in when two have the same.
fn label(folder: &Path, all: &[PathBuf]) -> String {
    let Some(name) = folder.file_name() else {
        return folder.to_string_lossy().into_owned();
    };
    let same = all.iter().filter(|f| f.file_name() == Some(name)).count();
    let mut label = PathBuf::from(name);
    if same > 1
        && let Some(parent) = folder.parent().and_then(Path::file_name)
    {
        label = Path::new(parent).join(name);
    }
    label.to_string_lossy().into_owned()
}

fn open_folder(path: &Path) -> Result<crate::win_fs::Opened, String> {
    match policy::open_exact(path) {
        Ok(opened) if opened.dir => Ok(opened),
        Ok(_) => Err("It is not a folder.".into()),
        Err(policy::OpenFail::Refused(why)) => Err(why.0),
        Err(policy::OpenFail::Io(e)) => Err(format!("It could not be opened: {e}")),
    }
}

/// A device or folder that a small system (a container) may not have.
fn open_if_there(path: &str) -> Result<Option<PathFd>, PathFdError> {
    match PathFd::new(path) {
        Ok(fd) => Ok(Some(fd)),
        Err(PathFdError::OpenCall { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

fn settings(plan: &Plan, run: &home::RunFolder) -> Vec<(&'static str, OsString)> {
    let mut env: Vec<(&'static str, OsString)> = TEMP
        .iter()
        .map(|name| (*name, run.temp.clone().into_os_string()))
        .collect();
    let has_pycache = plan.env.iter().any(|(name, _)| *name == PYCACHE.0);
    env.extend(
        CACHES
            .iter()
            .map(|(name, folder)| (*name, run.cache.join(folder).into_os_string())),
    );
    let home = plan.env.iter().find(|(name, _)| *name == "HOME");
    if let Some(packages) = home.map(|(_, home)| Path::new(home).join(".nuget/packages"))
        && packages.is_dir()
    {
        env.push((NUGET, packages.into_os_string()));
    }
    env.push((RUNTIME, run.temp.clone().into_os_string()));
    env.push((DOTNET_COMPILER.0, DOTNET_COMPILER.1.into()));
    if has_pycache {
        env.push((PYCACHE.0, run.temp.join(PYCACHE.1).into_os_string()));
    }
    if JAVA_PROGRAMS.contains(&super::super::safety::name(Path::new(&plan.program)).as_str()) {
        let mut option = OsString::from("\"-Djava.io.tmpdir=");
        option.push(&run.temp);
        option.push("\"");
        env.push((JAVA_SETTING, option));
    }
    env
}

// ---------- Landlock ----------

/// The Landlock level this kernel offers (as far as the crate knows it), or why there is none.
pub fn landlock_abi() -> Result<ABI, &'static str> {
    #[cfg(test)]
    if let Some(level) = super::tests::LEVEL.get() {
        if level == 0 {
            return Err("This Linux kernel doesn’t have Landlock (it came with Linux 5.13).");
        }
        return kernel_abi().map(|abi| ABI::from((abi as i32).min(level)));
    }
    kernel_abi()
}

fn kernel_abi() -> Result<ABI, &'static str> {
    const VERSION: libc::c_uint = 1; // LANDLOCK_CREATE_RULESET_VERSION
    // SAFETY: with this flag the call takes no attributes and only returns a number.
    let version = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<libc::c_void>(),
            0usize,
            VERSION,
        )
    };
    if version > 0 {
        return Ok(ABI::from(i32::try_from(version).unwrap_or(i32::MAX)));
    }
    Err(match io::Error::last_os_error().raw_os_error() {
        Some(libc::EOPNOTSUPP) => "Landlock is turned off in this Linux system.",
        Some(libc::ENOSYS) => "This Linux kernel doesn’t have Landlock (it came with Linux 5.13).",
        // A container's own filter, for example.
        _ => "This Linux system doesn’t let programs use Landlock.",
    })
}

/// Every way of changing files that this level knows is refused unless a rule allows it.
/// Reading and running aren't handled, so they stay as they are. The level is known, so each
/// part is required: the kernel refusing one is an error, never a quietly weaker ruleset.
fn new_ruleset(abi: ABI) -> Result<RulesetCreated, RulesetError> {
    let mut ruleset = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::from_write(abi))?;
    // seccomp already refuses these sockets. This is a second lock, with no exceptions.
    let net = AccessNet::from_all(abi);
    if !net.is_empty() {
        ruleset = ruleset.handle_access(net)?;
    }
    let scope = Scope::from_all(abi);
    if !scope.is_empty() {
        ruleset = ruleset.scope(scope)?;
    }
    ruleset.create()
}

/// What a command may do inside its folders: everything a project needs. Device files have no
/// place there.
fn inside_rights(abi: ABI) -> BitFlags<AccessFs> {
    AccessFs::from_write(abi) & !(AccessFs::IoctlDev | AccessFs::MakeChar | AccessFs::MakeBlock)
}

/// Making, changing and deleting plain files.
fn shared_memory_rights(abi: ABI) -> BitFlags<AccessFs> {
    AccessFs::from_write(abi)
        & (AccessFs::WriteFile | AccessFs::Truncate | AccessFs::MakeReg | AccessFs::RemoveFile)
}

/// The level that tells one Unix socket with a path from another.
const SERVICES_LEVEL: i32 = 9;

/// What this level can't stop outside the folders. The page has the words
/// (`app/ui/js/chat/sandboxfmt.js`).
fn gaps(abi: ABI, block_services: bool) -> Vec<&'static str> {
    let level = abi as i32;
    [
        // Emptying a file without opening it for writing.
        (3, "emptyFiles"),
        // Commands to a device file that was opened for reading.
        (5, "devices"),
        // Signals to, and abstract sockets of, other programs of yours.
        (6, "processes"),
        // Unix sockets with a path: the service manager, Docker, an SSH agent.
        (SERVICES_LEVEL, "services"),
    ]
    .into_iter()
    .filter(|(needs, name)| level < *needs && !(block_services && *name == "services"))
    .map(|(_, name)| name)
    .collect()
}

/// What stops working as a side effect.
fn also_blocked(abi: Option<ABI>, filtered: bool, block_services: bool) -> Vec<&'static str> {
    let mut out = Vec::new();
    if filtered {
        // A server on this PC needs the same sockets as the internet does.
        out.push("localServers");
        out.push("namespaces");
    }
    if block_services {
        out.push("services");
    }
    if abi.is_some_and(|abi| (abi as i32) < 2) {
        // The first level refuses every move or hard link from one folder to another.
        out.push("moves");
    }
    out
}

// ---------- seccomp ----------

/// Whether the kernel takes seccomp filters: it looks at the filter's address before anything
/// else, so a null one gives "bad address" only when filters are supported.
fn seccomp_supported() -> bool {
    // SAFETY: a null filter is never read; the call can only fail.
    let result = unsafe {
        libc::prctl(
            libc::PR_SET_SECCOMP,
            libc::SECCOMP_MODE_FILTER,
            std::ptr::null::<libc::sock_fprog>(),
        )
    };
    result == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::EFAULT)
}

/// What the program may not ask the kernel for:
/// - **the internet**: only local Unix sockets and socket pairs can be made, and io_uring, which
///   makes sockets of its own, is refused;
/// - **namespaces of its own**, where it would be the administrator and reach much more of the
///   kernel. `clone3` hides its flags from a filter, so it is answered with "no such call", and
///   the C library falls back to `clone`;
/// - **the kernel's key storage**, which holds other programs' keys;
/// - with `block_services`, **connecting to any local socket**. A filter can't see which one, so
///   it is all of them. Datagram sockets go too, because they send without connecting.
///
/// The system call tables of 32-bit and x32 programs are refused whole: the numbers differ there.
///
/// Written out here rather than built with the `seccompiler` crate, because its 0.5.0 filters
/// don't refuse x32 calls.
#[cfg(all(
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
fn system_call_filter(block_services: bool) -> Option<Vec<libc::sock_filter>> {
    #[cfg(target_arch = "x86_64")]
    const ARCH: u32 = 0xc000_003e;
    #[cfg(target_arch = "aarch64")]
    const ARCH: u32 = 0xc000_00b7;
    const LOAD_WORD: u16 = (libc::BPF_LD | libc::BPF_W | libc::BPF_ABS) as u16;
    const AND: u16 = (libc::BPF_ALU | libc::BPF_AND | libc::BPF_K) as u16;
    const EQ: u16 = (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16;
    const GE: u16 = (libc::BPF_JMP | libc::BPF_JGE | libc::BPF_K) as u16;
    const ANY_BIT: u16 = (libc::BPF_JMP | libc::BPF_JSET | libc::BPF_K) as u16;
    const RETURN: u16 = (libc::BPF_RET | libc::BPF_K) as u16;
    const ALLOW: u32 = libc::SECCOMP_RET_ALLOW;
    const DENY: u32 = libc::SECCOMP_RET_ERRNO | libc::EPERM as u32;
    const NO_SUCH_CALL: u32 = libc::SECCOMP_RET_ERRNO | libc::ENOSYS as u32;
    // Offsets in seccomp_data. The arguments' low words are all the kernel uses here.
    const NUMBER: u32 = 0;
    const ARCHITECTURE: u32 = 4;
    const FIRST: u32 = 16;
    const SECOND: u32 = 24;
    // CLONE_NEWTIME isn't one of `clone`'s flags: its bit is part of the exit signal there.
    const NAMESPACES: u32 = (libc::CLONE_NEWNS
        | libc::CLONE_NEWCGROUP
        | libc::CLONE_NEWUTS
        | libc::CLONE_NEWIPC
        | libc::CLONE_NEWUSER
        | libc::CLONE_NEWPID
        | libc::CLONE_NEWNET) as u32;
    // Jumps count the instructions to skip: `jt` when the test holds, `jf` when it doesn't.
    let ins = |code, jt, jf, k| libc::sock_filter { code, jt, jf, k };
    let mut filter = vec![
        ins(LOAD_WORD, 0, 0, ARCHITECTURE),
        ins(EQ, 1, 0, ARCH),
        ins(RETURN, 0, 0, DENY),
        ins(LOAD_WORD, 0, 0, NUMBER),
        ins(GE, 0, 1, 0x4000_0000), // x32 ABI
        ins(RETURN, 0, 0, DENY),
    ];
    let mut refused = vec![
        (libc::SYS_io_uring_setup, DENY),
        (libc::SYS_unshare, DENY),
        (libc::SYS_setns, DENY),
        (libc::SYS_clone3, NO_SUCH_CALL),
        (libc::SYS_keyctl, DENY),
        (libc::SYS_add_key, DENY),
        (libc::SYS_request_key, DENY),
    ];
    if block_services {
        refused.push((libc::SYS_connect, DENY));
    }
    for (call, answer) in refused {
        filter.extend([ins(EQ, 0, 1, call as u32), ins(RETURN, 0, 0, answer)]);
    }
    filter.extend([
        ins(EQ, 0, 4, libc::SYS_clone as u32),
        ins(LOAD_WORD, 0, 0, FIRST),
        ins(ANY_BIT, 0, 1, NAMESPACES),
        ins(RETURN, 0, 0, DENY),
        ins(RETURN, 0, 0, ALLOW),
    ]);
    let mut sockets = vec![
        ins(LOAD_WORD, 0, 0, FIRST),
        ins(EQ, 1, 0, libc::AF_UNIX as u32),
        ins(RETURN, 0, 0, DENY),
    ];
    if block_services {
        sockets.extend([
            ins(LOAD_WORD, 0, 0, SECOND),
            ins(AND, 0, 0, 0xf), // the rest are flags
            ins(EQ, 1, 0, libc::SOCK_DGRAM as u32),
            ins(EQ, 0, 1, libc::SOCK_RAW as u32), // a Unix raw socket is a datagram one
            ins(RETURN, 0, 0, DENY),
        ]);
    }
    filter.extend([
        ins(EQ, 1, 0, libc::SYS_socket as u32),
        ins(EQ, 0, sockets.len() as u8, libc::SYS_socketpair as u32),
    ]);
    filter.extend(sockets);
    filter.push(ins(RETURN, 0, 0, ALLOW));
    Some(filter)
}

#[cfg(not(all(
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
fn system_call_filter(_block_services: bool) -> Option<Vec<libc::sock_filter>> {
    None
}

// ---------- in the child ----------

/// The steps of [`Enforced::apply`], for the message when one fails.
const STEPS: &[&str] = &[
    "giving up extra privileges",
    "turning on Landlock",
    "closing Observatory’s own files",
    "blocking the network",
];

/// The standard library carries only an error number from the child to Observatory. A failed
/// step is packed into it with this bit, which no real error number has.
const FAILED: i32 = 1 << 30;

fn step_failed(step: usize) -> io::Error {
    let errno = io::Error::last_os_error().raw_os_error().unwrap_or(0) & 0xffff;
    io::Error::from_raw_os_error(FAILED | ((step as i32) << 16) | errno)
}

/// Turns a packed error from the child back into words. Any other error is left as it is.
pub fn explain(error: io::Error) -> io::Error {
    let Some(code) = error.raw_os_error().filter(|code| code & FAILED != 0) else {
        return error;
    };
    let step = STEPS
        .get(((code & !FAILED) >> 16) as usize)
        .unwrap_or(&"an unknown step");
    io::Error::other(format!(
        "Linux’s limits could not be applied, so nothing was run ({step}: {}).",
        io::Error::from_raw_os_error(code & 0xffff)
    ))
}

impl Enforced {
    /// A copy for the child to own. Both name the same ruleset.
    pub fn try_clone(&self) -> io::Result<Self> {
        Ok(Self {
            ruleset: self.ruleset.as_ref().map(OwnedFd::try_clone).transpose()?,
            filter: self.filter.clone(),
        })
    }

    /// Turns the limits on for the calling process, for good: they can't be taken off, and
    /// every program it starts has them too.
    ///
    /// # Safety
    /// Only for a freshly forked child. It makes system calls and nothing else (no allocation,
    /// no locks), so it is safe there.
    pub unsafe fn apply(&self) -> io::Result<()> {
        unsafe {
            // Both limits need this. It also stops `sudo` and other programs that would gain
            // rights when they start.
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 && self.any() {
                return Err(step_failed(0));
            }
            if let Some(ruleset) = &self.ruleset {
                if libc::syscall(
                    libc::SYS_landlock_restrict_self,
                    ruleset.as_raw_fd(),
                    0 as libc::c_uint,
                ) != 0
                {
                    return Err(step_failed(1));
                }
                // Landlock checks a file when it is opened, so one that a library in
                // Observatory left open for its children would get past it. Close them all
                // when the program starts, except its input and output.
                if libc::syscall(
                    libc::SYS_close_range,
                    3 as libc::c_uint,
                    libc::c_uint::MAX,
                    libc::CLOSE_RANGE_CLOEXEC,
                ) != 0
                {
                    return Err(step_failed(2));
                }
            }
            if let Some(filter) = &self.filter {
                let program = libc::sock_fprog {
                    len: filter.len() as u16,
                    filter: filter.as_ptr().cast_mut(), // only read
                };
                if libc::prctl(
                    libc::PR_SET_SECCOMP,
                    libc::SECCOMP_MODE_FILTER,
                    &raw const program,
                ) != 0
                {
                    return Err(step_failed(3));
                }
            }
        }
        Ok(())
    }

    fn any(&self) -> bool {
        self.ruleset.is_some() || self.filter.is_some()
    }
}

/// Observatory's `sandbox` folder: `c/<workspace>` holds the caches in [`CACHES`], kept between
/// commands, and `t/<n>` the temporary files of one command. The names are short because a Unix
/// socket's path has to fit in 108 bytes and tools make theirs in the temporary folder.
///
/// Commands share caches only when they may change exactly the same folders ([`cache_name`]).
/// Tools run what is in them, so with one folder for all, a command in one project could plant
/// something that runs in another's.
///
/// A command may change what is in its own `c/<workspace>` and in its own `t/<n>`, never
/// those folders themselves. Nothing here follows a path below them.
pub mod home {
    use super::{AsRawFd, OsStrExt, Path, PathBuf, io};
    use crate::data::backup::sha256_hex;
    use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
    use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

    static HOME: OnceLock<PathBuf> = OnceLock::new();

    /// How many commands have a folder now, and whether the caches go once there are none.
    #[derive(Default)]
    struct InUse {
        commands: u32,
        clear: bool,
    }
    static IN_USE: Mutex<InUse> = Mutex::new(InUse {
        commands: 0,
        clear: false,
    });

    fn in_use() -> MutexGuard<'static, InUse> {
        IN_USE.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The cache folder for commands that may change exactly `folders`. A model on another
    /// computer never shares one with commands from this PC: its changes to a project end the
    /// project's trust, and a cache would carry them past that.
    pub fn cache_name(remote: bool, folders: &[&Path]) -> String {
        let mut folders: Vec<_> = folders.iter().map(|f| f.as_os_str().as_bytes()).collect();
        folders.sort_unstable();
        folders.dedup();
        let mut key = vec![u8::from(remote)];
        for folder in folders {
            key.extend_from_slice(folder);
            key.push(0); // never part of a path
        }
        sha256_hex(&key)[..32].to_owned()
    }

    /// See `sandbox::clear_caches`.
    pub fn clear_caches() -> io::Result<bool> {
        let mut state = in_use();
        if state.commands > 0 {
            state.clear = true;
            return Ok(false);
        }
        let aside = move_aside(&get()?, "c")?;
        drop(state);
        aside.iter().for_each(|folder| remove(folder));
        Ok(true)
    }

    /// Moves a folder of ours to a name of its own, so what follows gets a fresh one at once.
    fn move_aside(home: &Path, name: &str) -> io::Result<Option<PathBuf>> {
        let from = home.join(name);
        if from.symlink_metadata().is_err() {
            return Ok(None);
        }
        // One that can't be removed doesn't stop the next.
        let to = old_names(home)
            .find(|p| p.symlink_metadata().is_err())
            .ok_or_else(|| io::Error::other("too many old folders are left"))?;
        fs::rename(from, &to).map(|()| Some(to))
    }

    fn old_names(home: &Path) -> impl Iterator<Item = PathBuf> {
        (0..1000).map(move |n| home.join(format!("old{n}")))
    }

    pub fn start(home: PathBuf) {
        if home.is_dir() {
            clear(&home);
        }
        let _ = HOME.set(home);
    }

    /// Removes the temporary folders an earlier run left. They are moved aside first, so a
    /// command that starts right away gets fresh ones; only the slow part is left for later.
    pub fn clear(home: &Path) -> std::thread::JoinHandle<()> {
        let _ = move_aside(home, "t");
        let old: Vec<_> = old_names(home)
            .filter(|p| p.symlink_metadata().is_ok())
            .collect();
        std::thread::spawn(move || old.iter().for_each(|folder| remove(folder)))
    }

    /// Removes a folder a command wrote in. Links inside are removed, not followed.
    fn remove(folder: &Path) {
        if fs::remove_dir_all(folder).is_err() {
            // A command can take the owner's own rights off a folder, which stops this.
            unlock(folder, 0);
            let _ = fs::remove_dir_all(folder);
        }
    }

    /// Gives the owner's rights back on a folder and all folders in it. A program that detached
    /// itself may still be changing them, so each is held open and reached through that, never
    /// by a path that could turn into a link out.
    fn unlock(folder: &Path, depth: u32) {
        // Far deeper than any tool goes, and it bounds the files held open.
        if depth > 100 {
            return;
        }
        let held: io::Result<File> = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(folder);
        let Ok(held) = held else {
            return; // a file, a link, or gone
        };
        let through = PathBuf::from(format!("/proc/self/fd/{}", held.as_raw_fd()));
        let _ = fs::set_permissions(&through, Permissions::from_mode(0o700));
        for entry in fs::read_dir(&through).into_iter().flatten().flatten() {
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                unlock(&through.join(entry.file_name()), depth + 1);
            }
        }
    }

    pub fn get() -> io::Result<PathBuf> {
        #[cfg(test)]
        if HOME.get().is_none() {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-tmp");
            fs::create_dir_all(&dir)?;
            return Ok(dir.canonicalize()?.join("sandbox"));
        }
        HOME.get()
            .cloned()
            .ok_or_else(|| io::Error::other("Observatory’s data folder isn’t ready."))
    }

    fn make(path: &Path) -> io::Result<()> {
        DirBuilder::new().recursive(true).mode(0o700).create(path)
    }

    /// The folders of one command. The temporary one is removed with this.
    pub struct RunFolder {
        pub temp: PathBuf,
        pub cache: PathBuf,
    }

    impl RunFolder {
        /// `cache` is the [`cache_name`] of its caches. Without one they are temporary too.
        pub fn new(cache: Option<&str>) -> io::Result<Self> {
            let home = get()?;
            let mut state = in_use();
            let all = home.join("t");
            make(&all)?;
            for n in 1..10_000 {
                let temp = all.join(n.to_string());
                // Not `recursive`: a folder that is there belongs to another command.
                match DirBuilder::new().mode(0o700).create(&temp) {
                    Ok(()) => {
                        let cache = match cache {
                            Some(name) => home.join("c").join(name),
                            None => temp.join("cache"),
                        };
                        if let Err(e) = make(&cache) {
                            let _ = fs::remove_dir(&temp);
                            return Err(e);
                        }
                        state.commands += 1;
                        return Ok(Self { temp, cache });
                    }
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(e),
                }
            }
            Err(io::Error::other("too many temporary folders are in use"))
        }
    }

    impl Drop for RunFolder {
        fn drop(&mut self) {
            // What can't be removed goes at the next start.
            remove(&self.temp);
            let mut state = in_use();
            state.commands -= 1;
            if state.commands == 0 && std::mem::take(&mut state.clear) {
                let aside = get().and_then(|home| move_aside(&home, "c"));
                drop(state);
                aside.ok().flatten().iter().for_each(|old| remove(old));
            }
        }
    }
}
