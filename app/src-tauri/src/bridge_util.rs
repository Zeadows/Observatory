//! What every bridge shares: running a command's work off the main thread.
//!
//! Commands touch the disk or Ollama, so they run on a blocking thread and never stall the
//! window. An error is logged (with the command's name, never any content) through
//! [`applog::logged`] before it goes back to the page as a plain-English string.

use crate::applog;
use std::sync::Arc;

/// Runs `f` on a blocking thread. `failed` names the task for the rare case the thread itself
/// fails (a panic), for example "The chat task failed".
pub async fn blocking<T: Send + 'static>(
    command: &'static str,
    failed: &'static str,
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let result = tauri::async_runtime::spawn_blocking(f)
        .await
        // The page gets a plain sentence (S6b wording rules); the panic itself is already in
        // the log through the panic hook, with its file, line and kind.
        .map_err(|_| {
            format!("{failed}: it stopped unexpectedly. Try again; the log file has the details.")
        })
        .and_then(|r| r);
    applog::logged(command, result)
}

/// [`blocking`] with a shared service handed to `f`.
pub async fn off_main<S: Send + Sync + 'static, T: Send + 'static>(
    service: Arc<S>,
    command: &'static str,
    failed: &'static str,
    f: impl FnOnce(Arc<S>) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    blocking(command, failed, move || f(service)).await
}
