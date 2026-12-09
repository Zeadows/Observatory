//! S8b: [`Source`] over Tauri's official `tauri-plugin-updater` (2.10.1). Its configuration (the
//! endpoint, the public key, `installMode: passive`) is `plugins.updater` in `tauri.conf.json`;
//! nothing here can change the address. The plugin verifies the download's minisign signature
//! against the public key before handing the bytes back, and its Windows install runs the NSIS
//! installer with `/P /R /UPDATE /ARGS` through `ShellExecuteW`, then ends the process with
//! `std::process::exit(0)`: so Observatory's own shutdown is run first, from the plugin's
//! `on_before_exit` hook.

use super::service::{Release, Source};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tauri::{AppHandle, Runtime};
use tauri_plugin_updater::{Update, UpdaterExt};

/// How long one request may take.
const TIMEOUT: Duration = Duration::from_secs(60);

pub type BeforeExit = Arc<dyn Fn() + Send + Sync>;

pub struct PluginSource<R: Runtime> {
    app: AppHandle<R>,
    /// [`super::ENDPOINT`] and [`super::PUBKEY`], set again on every check (so the address and
    /// key are fixed in the code as well as in `tauri.conf.json`); only the tests change them.
    endpoint: String,
    pubkey: String,
    before_exit: BeforeExit,
    found: Mutex<Option<Update>>,
    bytes: Mutex<Option<Vec<u8>>>,
}

impl<R: Runtime> PluginSource<R> {
    /// `before_exit` runs Observatory's orderly shutdown; it is called right before the
    /// installer starts and the process ends.
    pub fn new(app: AppHandle<R>, before_exit: BeforeExit) -> Self {
        Self {
            app,
            endpoint: super::ENDPOINT.to_owned(),
            pubkey: super::PUBKEY.to_owned(),
            before_exit,
            found: Mutex::new(None),
            bytes: Mutex::new(None),
        }
    }
}

/// The plugin's errors in plain words (the detail is kept for the log by the caller).
fn plain(e: &tauri_plugin_updater::Error) -> String {
    use tauri_plugin_updater::Error as E;
    match e {
        E::Reqwest(_) | E::Network(_) => format!(
            "Observatory could not reach GitHub to check for updates. Check the internet connection and try again. ({e})"
        ),
        E::ReleaseNotFound | E::Serialization(_) | E::TargetNotFound(_) | E::TargetsNotFound(_) => {
            "GitHub did not return usable update information (no release may be published yet, or GitHub is unavailable). Try again later.".to_owned()
        }
        E::Minisign(_) | E::SignatureUtf8(_) | E::Base64(_) => format!(
            "The downloaded update's signature did not match Observatory's update key, so it was not installed. ({e})"
        ),
        other => format!("The update failed: {other}."),
    }
}

#[cfg(test)]
impl<R: Runtime> PluginSource<R> {
    /// Tests only: a local stand-in for GitHub and a throwaway test key.
    pub fn for_test(
        app: AppHandle<R>,
        before_exit: BeforeExit,
        endpoint: String,
        pubkey: String,
    ) -> Self {
        Self {
            endpoint,
            pubkey,
            ..Self::new(app, before_exit)
        }
    }
}

impl<R: Runtime> Source for PluginSource<R> {
    fn check(&self) -> Result<Option<Release>, String> {
        let before_exit = Arc::clone(&self.before_exit);
        let app = self.app.clone();
        let updater = self
            .app
            .updater_builder()
            .endpoints(vec![
                self.endpoint
                    .parse()
                    .map_err(|e| format!("The update address is not valid: {e}."))?,
            ])
            .map_err(|e| plain(&e))?
            .pubkey(&self.pubkey)
            .timeout(TIMEOUT)
            .on_before_exit(move || {
                before_exit();
                app.cleanup_before_exit();
            })
            .build()
            .map_err(|e| plain(&e))?;
        let found = match tauri::async_runtime::block_on(updater.check()) {
            Ok(found) => found,
            // S9: update information with no entry for this system (Observatory's latest.json
            // lists Windows only) is no update here, not a failure. (The plugin looks for the
            // entry before comparing versions, so this is also what an equal version gives.)
            #[cfg(not(windows))]
            Err(tauri_plugin_updater::Error::TargetsNotFound(targets)) => {
                crate::applog::event(
                    crate::applog::Level::Info,
                    "updates",
                    "no update for this system",
                    &[("targets", crate::applog::text(targets.join(" ")))],
                );
                None
            }
            Err(e) => return Err(plain(&e)),
        };
        *self.bytes.lock().unwrap_or_else(PoisonError::into_inner) = None;
        let release = found.as_ref().map(|u| Release {
            version: u.version.clone(),
            notes: u.body.clone().unwrap_or_default(),
            date: u
                .raw_json
                .get("pub_date")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned),
        });
        *self.found.lock().unwrap_or_else(PoisonError::into_inner) = found;
        Ok(release)
    }

    fn download(
        &self,
        progress: &mut dyn FnMut(u64, Option<u64>),
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        // S9: never on Linux (the service refuses first; this is the second lock).
        if !super::CAN_INSTALL {
            return Err(super::service::NO_DOWNLOAD_HERE.to_owned());
        }
        let update = self
            .found
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or_else(|| "There is no update to download. Check again.".to_owned())?;
        let got = Arc::new(Mutex::new((0u64, None::<u64>)));
        let counter = Arc::clone(&got);
        let task = tauri::async_runtime::spawn(async move {
            update
                .download(
                    move |chunk, total| {
                        let mut c = counter.lock().unwrap_or_else(PoisonError::into_inner);
                        c.0 += chunk as u64;
                        c.1 = total;
                    },
                    || {},
                )
                .await
        });
        let mut seen = (u64::MAX, None);
        while !task.inner().is_finished() {
            if cancel.load(Ordering::Acquire) {
                task.abort();
                return Ok(());
            }
            let now = *got.lock().unwrap_or_else(PoisonError::into_inner);
            if now != seen {
                seen = now;
                progress(now.0, now.1);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let bytes = tauri::async_runtime::block_on(task)
            .map_err(|e| format!("The update download stopped: {e}."))?
            .map_err(|e| plain(&e))?;
        let total = bytes.len() as u64;
        progress(total, Some(total));
        *self.bytes.lock().unwrap_or_else(PoisonError::into_inner) = Some(bytes);
        Ok(())
    }

    fn install(&self) -> Result<(), String> {
        let update = self
            .found
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or_else(|| "There is no update to install. Check again.".to_owned())?;
        let bytes = self
            .bytes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .ok_or_else(|| "The update isn't downloaded. Download it again.".to_owned())?;
        // Only an NSIS installer is expected ("MZ"): anything else is refused before the
        // shutdown runs, so a wrong file never closes the app.
        if !bytes.starts_with(b"MZ") {
            return Err(
                "The downloaded update is not a Windows installer, so it was not run.".to_owned(),
            );
        }
        // Runs `before_exit` (the orderly shutdown), starts the installer and ends the process.
        update.install(bytes).map_err(|e| plain(&e))
    }
}
