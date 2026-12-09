//! S8b: whether a program Local AI is about to run is really Ollama's. Both the `ollama.exe` that
//! On starts and Ollama's downloaded installer must carry a valid Authenticode signature from
//! Ollama Inc. (`observatory_core::signature`, pinned to the subject's O and CN, issuer not
//! pinned, no network).
//!
//! The setting "Allow an unsigned Ollama" (`localAi.allowUnsigned`, off by default; turning it
//! on needs the native confirmation) lets On start an `ollama.exe` that has **no** signature at
//! all, for people who build Ollama themselves. A file with a broken signature, one Windows
//! doesn't trust, or one from another publisher is refused either way, and so is an unsigned
//! installer: the setting is only for the program On starts.

use crate::applog;
use observatory_core::signature::{self, SignatureError};
use std::fs::File;
use std::path::Path;

/// Where the setting is, for messages.
pub const ALLOW_UNSIGNED_PLACE: &str = "Settings › General › Local AI › Allow an unsigned Ollama";

/// The check for the `ollama.exe` On starts. `file` is `path` opened with
/// `signature::open_locked` (kept open by the caller until the program has started).
/// `Ok(true)` when it passed only because unsigned programs are allowed.
#[cfg(not(target_os = "linux"))]
pub fn check_ollama_exe(path: &Path, file: &File, allow_unsigned: bool) -> Result<bool, String> {
    check_ollama_exe_with(path, file, allow_unsigned, signature::OLLAMA)
}

/// S9, Linux: there is no Authenticode, so On checks who owns the program instead
/// ([`check_ollama_owner`]); "Allow an unsigned Ollama" doesn't apply. Always `Ok(false)` when
/// it passes.
#[cfg(target_os = "linux")]
pub fn check_ollama_exe(path: &Path, file: &File, _allow_unsigned: bool) -> Result<bool, String> {
    // SAFETY: geteuid has no preconditions and cannot fail.
    let me = unsafe { libc::geteuid() };
    check_ollama_owner(path, file, me).map(|()| false)
}

/// Where Linux's ownership check is explained, for messages.
#[cfg(unix)]
pub const OWNERSHIP_RULE: &str = "On Linux, Observatory starts only an ollama program that belongs to you or to the system (root) and that no other account can change";

/// S9: the Linux check for the program On starts, read from the open file (`fstat`), so what
/// was checked is what is open: `path` must be absolute, and the file a regular file owned by
/// root or by `me` (the user Observatory runs as) that neither its group nor anyone else may
/// change. This is an ownership check, not a signature check: it stops a program another
/// account could have replaced, not one the owner or root installed.
#[cfg(unix)]
pub fn check_ollama_owner(path: &Path, file: &File, me: u32) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    let refuse = |problem: &str, why: &str| {
        applog::event(
            applog::Level::Warn,
            "local-ai",
            "ollama refused",
            &[("file", applog::path(path)), ("problem", problem.into())],
        );
        Err(format!(
            "Observatory didn't start Ollama because {} {why}. {OWNERSHIP_RULE}. Reinstall Ollama (see ollama.com/download/linux), or fix the file's owner and permissions.",
            path.display()
        ))
    };
    if !path.is_absolute() {
        return refuse("relative path", "is not a full path");
    }
    let meta = match file.metadata() {
        Ok(m) => m,
        Err(e) => {
            return Err(format!(
                "Observatory could not check {}: {e}. Try again.",
                path.display()
            ));
        }
    };
    if !meta.file_type().is_file() {
        return refuse("not a regular file", "is not a regular file");
    }
    if meta.uid() != 0 && meta.uid() != me {
        return refuse("owned by another account", "belongs to another account");
    }
    if meta.mode() & 0o022 != 0 {
        return refuse(
            "writable by others",
            "can be changed by other accounts (its group or everyone may write to it)",
        );
    }
    Ok(())
}

/// [`check_ollama_exe`] with the publisher given (the tests pin another one).
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub fn check_ollama_exe_with(
    path: &Path,
    file: &File,
    allow_unsigned: bool,
    publisher: signature::Publisher,
) -> Result<bool, String> {
    match signature::check_publisher(path, file, publisher) {
        Ok(_) => Ok(false),
        Err(SignatureError::Unsigned) if allow_unsigned => {
            applog::event(
                applog::Level::Warn,
                "local-ai",
                "starting an unsigned ollama (allowed in settings)",
                &[("exe", applog::path(path))],
            );
            Ok(true)
        }
        Err(e) => {
            log_refusal("ollama.exe refused", path, &e);
            Err(exe_refusal(&e))
        }
    }
}

/// The plain reason On gives when it won't start `ollama.exe`.
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub fn exe_refusal(e: &SignatureError) -> String {
    match e {
        SignatureError::Unsigned => format!(
            "Observatory didn't start Ollama because its ollama.exe has no signature, so it can't be confirmed as Ollama's own program. Reinstall Ollama from ollama.com. If you built Ollama yourself, you can turn on {ALLOW_UNSIGNED_PLACE}."
        ),
        SignatureError::Failed(_) => format!(
            "Observatory didn't start Ollama because its ollama.exe {}. Try again, or reinstall Ollama from ollama.com.",
            e.phrase()
        ),
        _ => format!(
            "Observatory didn't start Ollama because its ollama.exe {}, not by Ollama Inc. It may have been replaced. Reinstall Ollama from ollama.com.",
            e.phrase()
        ),
    }
}

/// The plain reason the one-click install gives when it won't run a downloaded installer.
pub fn installer_refusal(e: &SignatureError) -> String {
    format!(
        "The downloaded Ollama installer was not run because it {}{}. It was deleted. Try again later, or download Ollama yourself from ollama.com.",
        e.phrase(),
        if matches!(e, SignatureError::WrongPublisher(_)) {
            ", not by Ollama Inc."
        } else {
            ""
        }
    )
}

/// One log line for a refused file: the path (aliased by `applog`), the kind of problem and,
/// for a wrong publisher, who signed it.
pub fn log_refusal(event: &str, path: &Path, e: &SignatureError) {
    let (kind, detail) = match e {
        SignatureError::Unsigned => ("unsigned", String::new()),
        SignatureError::Changed => ("changed after signing", String::new()),
        SignatureError::Untrusted(code) => ("untrusted", format!("0x{code:08X}")),
        SignatureError::WrongPublisher(s) => ("wrong publisher", s.name().to_owned()),
        SignatureError::Failed(why) => ("not checked", why.clone()),
    };
    applog::event(
        applog::Level::Warn,
        "local-ai",
        event,
        &[
            ("file", applog::path(path)),
            ("problem", kind.into()),
            ("detail", applog::text(detail)),
        ],
    );
}
