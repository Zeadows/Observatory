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

use serde_json::{Value, json};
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

/// Deletes the caches commands left (Linux). Commands that start after this never see them; those
/// of a running command go when it ends, or at the next start.
/// Returns whether they are gone already.
pub fn clear_caches() -> Result<bool, String> {
    #[cfg(target_os = "linux")]
    return linux::home::get()
        .and_then(linux::home::Home::clear_caches)
        .map_err(|e| format!("The caches could not be deleted: {e}"));
    #[cfg(not(target_os = "linux"))]
    Ok(true)
}

/// What the system limits for commands on this PC, for the warnings shown before one runs. The
/// default is that nothing is limited, which is Windows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Access {
    /// Changes are held to the workspace folders…
    pub files: bool,
    /// …but emptying a file elsewhere isn't stopped (Linux before 6.2).
    pub can_empty: bool,
    /// The kernel refuses the network.
    pub network: bool,
    /// A program can ask one that is already running to act for it.
    pub services: bool,
}

/// This PC's [`Access`]. A command's own record says what really held for it.
pub fn access() -> Access {
    #[cfg(target_os = "linux")]
    return linux::access();
    #[cfg(not(target_os = "linux"))]
    Access::default()
}

impl Access {
    /// One to three plain sentences, the same in every warning.
    pub fn text(self) -> String {
        let unless = if self.services {
            ", unless they ask a program that is already running to do it for them"
        } else {
            ""
        };
        match (self.files, self.network) {
            (false, false) => {
                "Programs can access files and the network with your account's permissions.".into()
            }
            (false, true) => format!(
                "Programs can read and change any file your account can. The system blocks the network for them{unless}."
            ),
            (true, network) => format!(
                "Programs can read any file your account can{}. The system keeps their changes inside the workspace folders{}{unless}.{}",
                if network { "" } else { " and use the network" },
                if network {
                    " and blocks the network"
                } else {
                    ""
                },
                if self.can_empty {
                    " This Linux version can't stop them emptying files elsewhere."
                } else {
                    ""
                }
            ),
        }
    }

    /// For the page (`startup_status.commandAccess`).
    pub fn json(self) -> Value {
        json!({
            "text": self.text(),
            "changesLimited": self.files,
            "networkBlocked": self.network,
            "canEmpty": self.can_empty,
            "services": self.services,
        })
    }
}

/// One sentence for a command that failed, when the limits in its record may be the reason. The
/// model gets it too, so it is short, and nothing is added where nothing was limited.
pub(super) fn failure_hint(report: &Value) -> Option<&'static str> {
    let files = report["writesLimited"] == true;
    let any_folder = report["writable"].as_array().is_some_and(|w| !w.is_empty());
    let network = report["network"] == "kernel";
    Some(match (files, network) {
        (false, false) => return None,
        (true, _) if !any_folder => {
            "This system lets this Git check change no files. If the error is \"Permission denied\" or \"Operation not permitted\", that may be why."
        }
        (true, true) => {
            "This system lets commands change files only in the workspace folders and blocks the network, servers on this PC included. If the error is \"Permission denied\" or \"Operation not permitted\", that may be why."
        }
        (true, false) => {
            "This system lets commands change files only in the workspace folders. If the error is \"Permission denied\", that may be why."
        }
        (false, true) => {
            "This system blocks the network for commands, servers on this PC included. If the error is \"Operation not permitted\", that may be why."
        }
    })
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

#[cfg(test)]
mod wording {
    use super::*;

    const LINUX: Access = Access {
        files: true,
        can_empty: false,
        network: true,
        services: true,
    };

    #[test]
    fn warnings_say_what_this_pc_really_limits() {
        assert_eq!(
            Access::default().text(),
            "Programs can access files and the network with your account's permissions."
        );
        let text = LINUX.text();
        assert!(text.starts_with("Programs can read any file your account can."));
        assert!(text.contains("keeps their changes inside the workspace folders and blocks the network, unless they ask"));
        assert!(!text.contains("emptying"));
        // The page needs the ways round the limits for its own sentence.
        let page = LINUX.json();
        assert_eq!(
            (&page["services"], &page["canEmpty"]),
            (&json!(true), &json!(false))
        );
        let old = Access {
            can_empty: true,
            ..LINUX
        };
        assert!(
            old.text()
                .contains("can't stop them emptying files elsewhere")
        );
        // No Landlock: the files are open, and it must not sound otherwise.
        let open = Access {
            files: false,
            ..LINUX
        }
        .text();
        assert!(open.contains("read and change any file") && open.contains("blocks the network"));
        assert!(!open.contains("workspace"));
        let no_filter = Access {
            network: false,
            ..LINUX
        }
        .text();
        assert!(no_filter.contains("use the network") && !no_filter.contains("blocks"));
        if cfg!(windows) {
            assert_eq!(access(), Access::default());
        }
    }

    #[test]
    fn a_failed_command_is_told_only_about_limits_it_had() {
        let hint = |files: bool, writable: &[&str], network: &str| {
            failure_hint(&json!({"writesLimited": files, "writable": writable, "network": network}))
        };
        assert_eq!(hint(false, &[], "settings"), None);
        assert!(
            hint(true, &["."], "kernel")
                .unwrap()
                .contains("workspace folders and blocks the network")
        );
        assert!(!hint(true, &["."], "settings").unwrap().contains("network"));
        assert!(!hint(false, &[], "kernel").unwrap().contains("folders"));
        assert!(hint(true, &[], "kernel").unwrap().contains("no files"));
    }
}
