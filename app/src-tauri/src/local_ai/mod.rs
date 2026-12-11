//! S8a: Local AI. The On/Off control for Ollama (`supervisor.rs`), what the setup's system
//! check reads about this PC (`detect.rs`), the strict check of model names and Hugging Face
//! links (`names.rs`), downloads through Ollama (`service.rs`) and the commands (`bridge.rs`).
//!
//! S8b: the one-click Ollama install (`install.rs`) and the signature checks (`trust.rs`) for
//! both the downloaded installer and the `ollama.exe` that On starts.

pub mod bridge;
pub mod detect;
pub mod install;
pub mod names;
pub mod service;
pub mod supervisor;
pub mod trust;

// S8b's tests need Windows (Authenticode, curl.exe, Microsoft's signed programs). S9: Linux has
// no one-click install and checks ownership instead; its tests are in `tests.rs` (`mod linux`).
#[cfg(all(test, windows))]
mod s8b_tests;
#[cfg(test)]
mod tests;

use observatory_chats::SettingsStore;
use observatory_ollama::OllamaClient;
use std::sync::Arc;
use supervisor::{Launch, LaunchSpec, OnChange, Supervisor, Timing};

/// S8b: the `localAi` switch "Allow an unsigned Ollama" (off by default; turning it on needs the
/// native confirmation, see `permissions::service::set_allow_unsigned_ollama`).
pub const ALLOW_UNSIGNED: &str = "allowUnsigned";

/// S9: the Local AI switches that can't change on this system: `(key, value, why)`. None on
/// Windows. Settings replies report them (`localAi.fixed`, with the value forced) and a save
/// that tries to change one is refused with the reason, never silently ignored.
pub const FIXED_SWITCHES: &[(&str, bool, &str)] = if cfg!(target_os = "linux") {
    &[
        (
            "stopOnClose",
            true,
            "On Linux, an Ollama that Observatory started always stops when Observatory closes: the system ends it together with Observatory, even after a crash, so it can't be left running. An Ollama that runs as a system service is never stopped by Observatory.",
        ),
        (
            ALLOW_UNSIGNED,
            false,
            "On Linux, Ollama's program has no signature to waive: Observatory checks who owns the program instead, and that check can't be turned off.",
        ),
    ]
} else {
    &[]
};

/// S9: why a change of a fixed Local AI switch is refused (`None` when `key` is not fixed or
/// `value` is its fixed value).
pub fn fixed_refusal(key: &str, value: bool) -> Option<String> {
    FIXED_SWITCHES
        .iter()
        .find(|(k, fixed, _)| *k == key && *fixed != value)
        .map(|(_, _, why)| format!("This can't be changed on this system. {why}"))
}

/// S9: whether this system has the one-click Ollama install (Windows only).
pub const ONE_CLICK_INSTALL: bool = cfg!(windows);

/// The file in the logs folder that `ollama serve`'s output goes to when Observatory starts it.
pub const OUTPUT_FILE: &str = "ollama-serve.log";

/// Where the self-tests look instead of the real machine: empty folders in their temporary
/// root, and no `PATH` or `OLLAMA_MODELS`.
pub fn selftest_env(root: &std::path::Path) -> detect::Env {
    detect::Env {
        local_app_data: Some(root.join("local-app-data")),
        home: Some(root.join("home")),
        path: None,
        ollama_models: None,
        // S9: never the real install places or the real service's unit.
        install_paths: Vec::new(),
        service: None,
    }
}

/// The app's Local AI service, looking at `env` (`detect::Env::from_process` normally,
/// [`selftest_env`] in the self-tests). `selftest` turns starting off (the self-tests never
/// start a program); `on_change` is told every state change (the app emits it as the
/// `local-ai` event). `downloads` (S8b) is the folder the one-click install downloads into;
/// `None` offers no install (the self-tests).
pub fn build(
    client: OllamaClient,
    settings: Arc<SettingsStore>,
    env: detect::Env,
    selftest: bool,
    downloads: Option<std::path::PathBuf>,
    on_change: OnChange,
) -> Arc<service::LocalAiService> {
    let launch = if selftest {
        Launch::Disabled("The self-test never starts Ollama.")
    } else {
        let find_env = env.clone();
        let fit_settings = Arc::clone(&settings);
        // Ollama's output goes to a file beside the app log (never to pipes; see supervisor.rs).
        let output = crate::applog::global().map(|l| l.dir().join(OUTPUT_FILE));
        Launch::Find(Box::new(move || {
            detect::find_ollama(&find_env).map(|f| {
                let fit = fit_settings
                    .get()
                    .is_ok_and(|s| crate::models::fit::pc_enabled(&s));
                LaunchSpec::ollama_serve(f.exe)
                    .with_output(output.clone())
                    .with_pc_fit(fit)
            })
        }))
    };
    // S8b: On starts only an ollama.exe signed by Ollama Inc. (or, with "Allow an unsigned
    // Ollama" on, one with no signature at all). The setting is read at each start.
    // S9, Linux: an ownership check instead (`trust.rs`); the setting doesn't apply there.
    let gate_settings = Arc::clone(&settings);
    let gate: supervisor::Gate = Box::new(move |exe, file| {
        let allow = gate_settings
            .get()
            .is_ok_and(|s| s.local_ai_flag(ALLOW_UNSIGNED));
        trust::check_ollama_exe(exe, file, allow).map(|_| ())
    });
    let supervisor = Arc::new(
        Supervisor::new(client.clone(), launch, Timing::default(), on_change).with_gate(gate),
    );
    let service = service::LocalAiService::new(supervisor, client, settings, env);
    // S9: no one-click install on Linux. Ollama's Linux installer needs the owner's password
    // (sudo); the setup shows its command to copy instead and never runs it.
    Arc::new(match downloads.filter(|_| !selftest && ONE_CLICK_INSTALL) {
        Some(dir) => service.with_installer(install::Installer::new(dir)),
        None => service,
    })
}
