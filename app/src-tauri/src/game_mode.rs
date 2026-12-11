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
const UNLOAD_TIMEOUT: Duration = Duration::from_millis(750);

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
struct Activity {
    status: Status,
    episode: u64,
}

#[derive(Default)]
pub struct GameMode {
    activity: Mutex<Activity>,
    inference: RwLock<()>,
    stop: Mutex<Option<mpsc::Sender<()>>>,
}

impl GameMode {
    pub fn status(&self) -> Status {
        self.activity
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .status
    }

    fn update(&self, next: Status, emit: &impl Fn(Status)) {
        let mut activity = self.activity.lock().unwrap_or_else(|err| err.into_inner());
        if activity.status != next {
            if next.active() && !activity.status.active() {
                activity.episode = activity.episode.wrapping_add(1);
            }
            activity.status = next;
            drop(activity);
            emit(next);
        }
    }

    fn pending_unload(&self) -> Option<u64> {
        let activity = self.activity.lock().unwrap_or_else(|err| err.into_inner());
        (activity.status == Status::Active).then_some(activity.episode)
    }

    fn unload_models(&self, episode: u64, client: OllamaClient) -> Option<bool> {
        if self.pending_unload() != Some(episode) {
            return None;
        }
        let client = client.with_timeout(UNLOAD_TIMEOUT);
        let Ok(models) = client.loaded_models() else {
            return Some(false);
        };
        let mut success = true;
        for model in models {
            // Keep the detector free to update activity. Hold the exclusive inference claim
            // only for this bounded unload, and recheck activity while holding it.
            let _idle = self.inference.try_write().ok()?;
            if self.pending_unload() != Some(episode) {
                return None;
            }
            success &= client.unload_model(&model.name).is_ok();
        }
        Some(success)
    }

    fn finish_unload(&self, episode: u64, success: bool, emit: &impl Fn(Status)) {
        if self.pending_unload() == Some(episode) {
            self.update(
                if success {
                    Status::Unloaded
                } else {
                    Status::UnloadFailed
                },
                emit,
            );
        }
    }

    #[cfg(test)]
    pub(crate) fn set_test_status(&self, status: Status) {
        self.update(status, &|_| {});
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
                let mut unload = None::<(u64, mpsc::Receiver<Option<bool>>)>;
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
                    if let Some((episode, reply)) = &unload {
                        match reply.try_recv() {
                            Ok(result) => {
                                if let Some(success) = result {
                                    game.finish_unload(*episode, success, &emit);
                                }
                                unload = None;
                            }
                            Err(mpsc::TryRecvError::Disconnected) => unload = None,
                            Err(mpsc::TryRecvError::Empty) => {}
                        }
                    }
                    if unload.is_none()
                        && enabled(&prefs, UNLOAD)
                        && let Some(episode) = game.pending_unload()
                        && game.inference.try_write().is_ok()
                    {
                        let (done, reply) = mpsc::channel();
                        let worker_game = Arc::clone(&game);
                        let client = client.clone();
                        if std::thread::Builder::new()
                            .name("observatory-game-unload".into())
                            .spawn(move || {
                                let result = worker_game.unload_models(episode, client);
                                let _ = done.send(result);
                            })
                            .is_ok()
                        {
                            unload = Some((episode, reply));
                        } else {
                            game.finish_unload(episode, false, &emit);
                        }
                    }
                    if !matches!(
                        signal.recv_timeout(Duration::from_secs(1)),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        break;
                    }
                }
                game.update(Status::Off, &emit);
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
    fn clearing_activity_during_unload_skips_other_models_and_ignores_late_results() {
        use crate::test_support::{FakeOllama, json_reply};
        let game = Arc::new(GameMode::default());
        game.set_test_status(Status::Active);
        let episode = game.pending_unload().unwrap();
        let (started, signal) = mpsc::channel();
        let fake = FakeOllama::start(move |req, stream| match req.path.as_str() {
            "/api/ps" => json_reply(
                stream,
                200,
                &json!({"models": [
                    {"name": "first"}, {"name": "second"}
                ]}),
            ),
            "/api/generate" => {
                assert_eq!(req.body["model"], "first");
                started.send(()).unwrap();
                // Do not deliver a response. The client's short timeout must release the claim.
                use std::io::Read;
                stream
                    .set_read_timeout(Some(Duration::from_secs(10)))
                    .unwrap();
                let _ = stream.read(&mut [0]);
            }
            _ => panic!("Unexpected unload request: {}", req.path),
        });
        let worker = Arc::clone(&game);
        let client = OllamaClient::new(fake.addr).unwrap();
        let (finished, result) = mpsc::channel();
        std::thread::spawn(move || {
            finished
                .send(worker.unload_models(episode, client))
                .unwrap();
        });
        signal.recv_timeout(Duration::from_secs(5)).unwrap();
        game.set_test_status(Status::Ready);
        assert_eq!(result.recv_timeout(Duration::from_secs(5)).unwrap(), None);
        let _claim = game.inference();
        assert_eq!(game.status(), Status::Ready);
        game.set_test_status(Status::Active);
        game.finish_unload(episode, false, &|_| panic!("stale unload result"));
        assert_eq!(game.status(), Status::Active);
        assert_eq!(
            fake.requests
                .lock()
                .unwrap()
                .iter()
                .filter(|r| r.path == "/api/generate")
                .count(),
            1
        );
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
