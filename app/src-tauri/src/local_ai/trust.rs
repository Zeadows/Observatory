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
pub fn check_ollama_exe(path: &Path, file: &File, allow_unsigned: bool) -> Result<bool, String> {
    check_ollama_exe_with(path, file, allow_unsigned, signature::OLLAMA)
}

/// [`check_ollama_exe`] with the publisher given (the tests pin another one).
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
