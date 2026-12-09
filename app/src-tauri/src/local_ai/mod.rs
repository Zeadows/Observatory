//! S8a: Local AI. The On/Off control for Ollama (`supervisor.rs`), what the setup's system
//! check reads about this PC (`detect.rs`), the strict check of model names and Hugging Face
//! links (`names.rs`), downloads through Ollama (`service.rs`) and the commands (`bridge.rs`).
//!
//! S8b hook: a one-click Ollama install would add a command here that downloads and runs the
//! installer after an explicit click, then call [`supervisor::Supervisor::start`]; `setup_check`
//! already reports `canInstallOllama` (false today) so the page shows no button until then.

pub mod bridge;
pub mod detect;
pub mod names;
pub mod service;
pub mod supervisor;

#[cfg(test)]
mod tests;

use observatory_chats::SettingsStore;
use observatory_ollama::OllamaClient;
use std::path::PathBuf;
use std::sync::Arc;
use supervisor::{Launch, LaunchSpec, OnChange, Supervisor, Timing};

/// The app's Local AI service. `selftest` turns starting off (the self-tests never start a
/// program); `on_change` is told every state change (the app emits it as the `local-ai` event).
pub fn build(
    client: OllamaClient,
    settings: Arc<SettingsStore>,
    local_app_data: Option<PathBuf>,
    home: Option<PathBuf>,
    selftest: bool,
    on_change: OnChange,
) -> Arc<service::LocalAiService> {
    let env = detect::Env::from_process(local_app_data, home);
    let launch = if selftest {
        Launch::Disabled("The self-test never starts Ollama.")
    } else {
        let find_env = env.clone();
        Launch::Find(Box::new(move || {
            detect::find_ollama(&find_env).map(|f| LaunchSpec::ollama_serve(f.exe))
        }))
    };
    let supervisor = Arc::new(Supervisor::new(
        client.clone(),
        launch,
        Timing::default(),
        on_change,
    ));
    Arc::new(service::LocalAiService::new(
        supervisor, client, settings, env,
    ))
}
