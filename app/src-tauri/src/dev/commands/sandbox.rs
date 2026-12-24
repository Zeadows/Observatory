//! What the system itself stops a command from doing, and what the command's record says about
//! it. The rules a command must pass before it starts are elsewhere (`safety.rs`, the permission
//! engine); this is the wall around the program once it runs.
//!
//! - **Linux** ([`linux`]): Landlock lets the program change files only in the workspace folders
//!   and Observatory's own `sandbox` folder, and seccomp refuses internet sockets. Reading isn't
//!   limited, and on most systems it can still ask a program that is already running to act for
//!   it. Programs it starts are held the same way.
//! - **Windows and everything else:** nothing limits files or the network, and the record says
//!   so. The Windows mechanisms I measured are in
//!   `docs/architecture/2026-12-24-windows-command-sandbox.md`.
//!
//! No silent fallback: when the kernel has no Landlock, the command runs without it and its
//! record gives the reason. When the kernel has it and applying it fails, the command doesn't
//! run, the same as a failed Job Object on Windows.
//!
//! The record's `sandbox` value is described in
//! `docs/architecture/2026-12-09-phase2c-chat-contract.md`.

#[cfg(target_os = "linux")]
pub(super) mod linux;
#[cfg(all(test, target_os = "linux"))]
mod tests;

use serde_json::Value;
#[cfg(not(target_os = "linux"))]
use serde_json::json;
use std::ffi::OsString;
use std::path::PathBuf;

/// Says where Observatory's `sandbox` folder is, and clears temporary files that commands left
/// there if Observatory ended before it could. Called once at start-up, while the data lock is
/// held. Only Linux uses the folder.
pub fn start(home: PathBuf) {
    #[cfg(target_os = "linux")]
    linux::home::start(home);
    #[cfg(not(target_os = "linux"))]
    let _ = home;
}

/// Everything prepared for one command before its program starts.
pub(super) struct Setup {
    /// Settings that point tools at folders they may write in. They replace the plan's own.
    pub env: Vec<(&'static str, OsString)>,
    /// The record's `sandbox` value, true once the program has started.
    pub report: Value,
    #[cfg(target_os = "linux")]
    pub enforced: linux::Enforced,
    /// The command's own temporary folder, removed with this.
    #[cfg(target_os = "linux")]
    _temp: Option<linux::home::RunFolder>,
}

/// The kernel refuses internet sockets.
#[cfg(target_os = "linux")]
const NETWORK_KERNEL: &str = "kernel";
/// Only settings a program can ignore (proxies that lead nowhere, Cargo offline) hold it back.
const NETWORK_SETTINGS: &str = "settings";

/// Windows starts the program in a Job Object, which ends everything it started. That limits
/// neither files nor the network, so the record claims neither.
#[cfg(not(target_os = "linux"))]
pub(super) fn prepare(
    _plan: &super::Plan,
    _read_only: bool,
    _block_services: bool,
) -> Result<Setup, String> {
    let reason = if cfg!(windows) {
        "Windows has no safe way yet that also keeps common tools working."
    } else {
        "Observatory can’t limit programs on this system."
    };
    Ok(Setup {
        env: Vec::new(),
        report: json!({
            "writesLimited": false,
            "writable": [],
            "ownFolders": [],
            "sharedFolders": [],
            "skipped": [],
            "gaps": [],
            "alsoBlocked": [],
            "redirected": [],
            "readsLimited": false,
            "network": NETWORK_SETTINGS,
            "mechanism": Value::Null,
            "reason": reason,
        }),
    })
}

#[cfg(target_os = "linux")]
pub(super) use linux::prepare;
