//! Watches foreground/graphics activity independently of Monitor visibility.
use crate::chat::service::Sink;
use observatory_chats::{JsonValue, Settings, SettingsStore};
use observatory_ollama::{CancelToken, OllamaClient};
use serde::Serialize;
use serde_json::json;
use std::sync::{Arc, Mutex, RwLock, RwLockReadGuard, mpsc};
use std::time::Duration;

pub const ENABLED: &str = "gameMode";
pub const UNLOAD: &str = "gameModeUnload";

pub fn enabled(settings: &Settings, key: &str) -> bool {
    settings
        .get(key)
        .and_then(JsonValue::as_bool)
        .unwrap_or(true)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    #[default]
    Unavailable,
    Off,
    Ready,
    Active,
    Unloaded,
    UnloadFailed,
}

impl Status {
    pub fn active(self) -> bool {
        matches!(self, Self::Active | Self::Unloaded | Self::UnloadFailed)
    }
}

#[derive(Default)]
pub struct GameMode {
    status: Mutex<Status>,
    inference: RwLock<()>,
    stop: Mutex<Option<mpsc::Sender<()>>>,
}

impl GameMode {
    pub fn status(&self) -> Status {
        *self.status.lock().unwrap_or_else(|err| err.into_inner())
    }

    fn update(&self, next: Status, emit: &impl Fn(Status)) {
        let mut status = self.status.lock().unwrap_or_else(|err| err.into_inner());
        if *status != next {
            *status = next;
            drop(status);
            emit(next);
        }
    }

    // Read claims may run together. Unload obtains the exclusive claim first, so it
    // cannot race an inference request, including one that starts during detection.
    pub fn inference(&self) -> RwLockReadGuard<'_, ()> {
        self.inference.read().unwrap_or_else(|err| err.into_inner())
    }

    pub fn wait(&self, cancel: &CancelToken, sink: &mut Sink) -> bool {
        if self.status().active() && !cancel.is_cancelled() {
            sink(json!({ "type": "game_pause", "paused": true }));
            while self.status().active() && !cancel.is_cancelled() {
                std::thread::sleep(Duration::from_millis(100));
            }
            sink(json!({ "type": "game_pause", "paused": false }));
        }
        !cancel.is_cancelled()
    }

    pub fn shutdown(&self) {
        if let Some(stop) = self
            .stop
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .take()
        {
            let _ = stop.send(());
        }
    }

    pub fn start(
        self: &Arc<Self>,
        settings: Arc<SettingsStore>,
        client: OllamaClient,
        emit: impl Fn(Status) + Send + 'static,
    ) {
        let (stop, signal) = mpsc::channel();
        *self.stop.lock().unwrap_or_else(|err| err.into_inner()) = Some(stop);
        let game = Arc::clone(self);
        if let Err(err) = std::thread::Builder::new()
            .name("observatory-game-mode".into())
            .spawn(move || {
                let mut detector = platform::Detector::new();
                let mut clear_samples = 0;
                loop {
                    let prefs = settings.get().unwrap_or_default();
                    let previous = game.status();
                    let reading = if enabled(&prefs, ENABLED) {
                        detector.active()
                    } else {
                        None
                    };
                    let next = match reading {
                        _ if !enabled(&prefs, ENABLED) => Status::Off,
                        Some(true) => {
                            clear_samples = 0;
                            if previous.active() {
                                previous
                            } else {
                                Status::Active
                            }
                        }
                        Some(false) if previous.active() && clear_samples < 1 => {
                            clear_samples += 1;
                            previous
                        }
                        Some(false) => Status::Ready,
                        None => Status::Unavailable,
                    };
                    game.update(next, &emit);
                    if next == Status::Active
                        && enabled(&prefs, UNLOAD)
                        && let Ok(_idle) = game.inference.try_write()
                    {
                        let result = client.loaded_models().and_then(|models| {
                            let mut first_error = None;
                            for model in models {
                                if let Err(err) = client.unload_model(&model.name) {
                                    first_error.get_or_insert(err);
                                }
                            }
                            first_error.map_or(Ok(()), Err)
                        });
                        game.update(
                            if result.is_ok() {
                                Status::Unloaded
                            } else {
                                Status::UnloadFailed
                            },
                            &emit,
                        );
                    }
                    if !matches!(
                        signal.recv_timeout(Duration::from_secs(1)),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        break;
                    }
                }
            })
        {
            crate::applog::event(
                crate::applog::Level::Warn,
                "game mode",
                "could not start watcher",
                &[("error", err.to_string().into())],
            );
        }
    }
}

#[cfg(windows)]
#[path = "game_mode_windows.rs"]
mod platform;

#[cfg(not(windows))]
mod platform {
    pub struct Detector;

    impl Detector {
        pub fn new() -> Self {
            Self
        }

        pub fn active(&mut self) -> Option<bool> {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_resumes_after_game_mode_clears() {
        let game = Arc::new(GameMode::default());
        game.update(Status::Active, &|_| {});
        let state = Arc::clone(&game);
        let mut events = Vec::new();
        let mut sink: Sink = Box::new(move |event| {
            let paused = event["paused"].as_bool().unwrap();
            events.push(paused);
            if paused {
                state.update(Status::Ready, &|_| {});
            } else {
                assert_eq!(events, [true, false]);
            }
        });
        assert!(game.wait(&CancelToken::new(), &mut sink));
    }

    #[test]
    fn cancellation_leaves_a_game_pause_without_waiting_for_resume() {
        let game = GameMode::default();
        game.update(Status::Active, &|_| {});
        let cancel = CancelToken::new();
        let handle = cancel.clone();
        let mut events = Vec::new();
        let mut sink: Sink = Box::new(move |event| {
            let paused = event["paused"].as_bool().unwrap();
            events.push(paused);
            if paused {
                handle.cancel();
            } else {
                assert_eq!(events, [true, false]);
            }
        });
        assert!(!game.wait(&cancel, &mut sink));
    }
}
