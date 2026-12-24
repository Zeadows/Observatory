//! Watches foreground/graphics activity independently of Monitor visibility.
use observatory_chats::{JsonValue, Settings, SettingsStore};
use observatory_ollama::{CancelToken, ErrorKind, OllamaClient};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock, RwLockReadGuard, mpsc};
use std::time::Duration;

pub const ENABLED: &str = "gameMode";
pub const UNLOAD: &str = "gameModeUnload";
const LOADED_TIMEOUT: Duration = Duration::from_secs(4);
const UNLOAD_TIMEOUT: Duration = Duration::from_millis(750);
/// How many one-second samples in a row must see a game before Game mode starts, so a
/// graphics spike or a passing full-screen window never does.
const ENTER_SAMPLES: u32 = 10;
/// How many one-second samples in a row must be clear before Game mode ends, so a loading
/// screen or a quick switch to another window never ends it.
const LEAVE_SAMPLES: u32 = 20;
/// How many readings in a row the quick ask box may hold Game mode on over a game it hides, so a
/// box left open can't keep every chat waiting.
const HOLD_SAMPLES: u32 = 300;
/// The name of a program Windows won't name.
#[cfg_attr(not(windows), allow(dead_code))]
const UNNAMED: &str = "a program Windows would not name";
/// How busy one graphics engine must be, from one process, to count.
#[cfg_attr(not(windows), allow(dead_code))]
const HEAVY_GPU_PERCENT: f64 = 75.0;

#[cfg_attr(not(windows), allow(dead_code))]
/// Windows' own programs: the desktop, taskbar, Start, search, lock screen, snipping overlay
/// and compositor, plus the web view that draws Observatory and many other apps. None is a game.
const NEVER_A_GAME: [&str; 14] = [
    "applicationframehost.exe",
    "dwm.exe",
    "explorer.exe",
    "lockapp.exe",
    "logonui.exe",
    "msedgewebview2.exe",
    "screenclippinghost.exe",
    "searchapp.exe",
    "searchhost.exe",
    "shellexperiencehost.exe",
    "shellhost.exe",
    "snippingtool.exe",
    "startmenuexperiencehost.exe",
    "textinputhost.exe",
];
#[cfg_attr(not(windows), allow(dead_code))]
/// Window classes of the desktop, taskbar and task switcher.
const SHELL_WINDOWS: [&str; 7] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "MultitaskingViewFrame",
    "XamlExplorerHostIslandWindow",
    "ForegroundStaging",
];

#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    FullScreen,
    Graphics,
}

#[cfg_attr(not(windows), allow(dead_code))]
/// The program that looks like a game, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Trigger {
    /// Its file name only, never its folder.
    pub program: String,
    pub reason: Reason,
}

#[cfg_attr(not(windows), allow(dead_code))]
/// The foreground window, as the platform described it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Window<'a> {
    /// The program's full path, if Windows would say.
    pub image: Option<&'a str>,
    pub class: &'a str,
    /// One of Observatory's own windows.
    pub own: bool,
    pub covers_monitor: bool,
    pub has_title_bar: bool,
    pub maximised: bool,
    pub resizable: bool,
}

#[cfg_attr(not(windows), allow(dead_code))]
/// One process's use of one graphics engine.
#[derive(Clone, Debug)]
pub struct GpuUse {
    /// The program's full path.
    pub image: String,
    /// Observatory's own process.
    pub own: bool,
    /// It owns the window in front.
    pub foreground: bool,
    pub percent: f64,
}

#[cfg_attr(not(windows), allow(dead_code))]
fn file_name(image: &str) -> &str {
    image.rsplit(['\\', '/']).next().unwrap_or(image)
}

#[cfg_attr(not(windows), allow(dead_code))]
/// Observatory itself, Ollama (whose model runs in `llama-server.exe`, so its own replies
/// are the heaviest graphics use most PCs see), other model servers and Windows' own programs.
fn never_a_game(image: &str) -> bool {
    let path = image.to_ascii_lowercase().replace('/', "\\");
    let name = file_name(&path);
    name.starts_with("ollama")
        || name.starts_with("llama-")
        || name.starts_with("koboldcpp")
        || path.contains("\\ollama\\")
        || name == "observatory-app.exe"
        || name == "observatory.exe"
        || NEVER_A_GAME.contains(&name)
}

#[cfg_attr(not(windows), allow(dead_code))]
/// A game in the foreground: it covers its whole monitor and has no title bar. A maximised
/// resizable window is an ordinary app that draws its own title bar.
pub fn full_screen_trigger(window: &Window<'_>) -> Option<Trigger> {
    if window.own
        || !window.covers_monitor
        || window.has_title_bar
        || (window.maximised && window.resizable)
        || SHELL_WINDOWS.contains(&window.class)
        || window.image.is_some_and(never_a_game)
    {
        return None;
    }
    Some(Trigger {
        program: window.image.map_or(UNNAMED, file_name).to_owned(),
        reason: Reason::FullScreen,
    })
}

#[cfg_attr(not(windows), allow(dead_code))]
/// The busiest other program that keeps a graphics engine heavily loaded. `server_writing`:
/// only the program in front counts, because one behind it may be the server writing the reply.
pub fn graphics_trigger(uses: &[GpuUse], server_writing: bool) -> Option<Trigger> {
    uses.iter()
        .filter(|u| u.foreground || !server_writing)
        .filter(|u| !u.own && u.percent >= HEAVY_GPU_PERCENT && !never_a_game(&u.image))
        .max_by(|a, b| a.percent.total_cmp(&b.percent))
        .map(|u| Trigger {
            program: file_name(&u.image).to_owned(),
            reason: Reason::Graphics,
        })
}

/// Turns one-second readings into a steady on or off.
#[derive(Default)]
pub struct Steady {
    seen: u32,
    clear: u32,
    /// Readings not counted while the quick ask box hid the game.
    held: u32,
    on: Option<Trigger>,
}

impl Steady {
    /// Whether the last reading saw the game Game mode is on for.
    fn playing(&self) -> bool {
        self.on.is_some() && self.clear == 0
    }

    /// Takes one reading and returns what Game mode is on for, if it is on.
    pub fn sample(&mut self, reading: Option<Trigger>) -> Option<&Trigger> {
        self.held = 0;
        match (self.on.is_some(), reading) {
            (false, Some(trigger)) => {
                self.seen += 1;
                if self.seen >= ENTER_SAMPLES {
                    self.on = Some(trigger);
                    self.clear = 0;
                }
            }
            (false, None) => self.seen = 0,
            (true, Some(_)) => self.clear = 0,
            (true, None) => {
                self.clear += 1;
                if self.clear >= LEAVE_SAMPLES {
                    *self = Self::default();
                }
            }
        }
        self.on.as_ref()
    }
}

/// What the page is told when Game mode changes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Report {
    pub status: Status,
    /// What started the current episode, or the last one this session.
    pub trigger: Option<Trigger>,
    /// A compatible server runs on this PC. Observatory can't unload its model, so
    /// `unloaded` then means Ollama's models only, and the page says so.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub server_kept: bool,
}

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
    trigger: Option<Trigger>,
    server_kept: bool,
}

#[derive(Default)]
pub struct GameMode {
    activity: Mutex<Activity>,
    inference: RwLock<()>,
    /// Replies now being written by a compatible server on this PC (see [`Self::serving`]).
    serving: AtomicUsize,
    /// S18a: the quick ask box has the focus (see [`Self::set_overlay`]).
    overlay: AtomicBool,
    stop: Mutex<Option<mpsc::Sender<()>>>,
}

/// While this lives, a compatible server on this PC is writing a reply.
pub struct Serving<'a>(&'a AtomicUsize);

impl Drop for Serving<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl GameMode {
    /// S18a: the quick ask box is in front, so what is behind it can't be read. A game that was
    /// running still is: Game mode doesn't end, and no model loads, because a question was asked.
    /// One that had already gone when the box opened goes on being counted out, and so does one
    /// whose program ended since, or that the box has hidden for [`HOLD_SAMPLES`].
    pub fn set_overlay(&self, on: bool) {
        self.overlay.store(on, Ordering::SeqCst);
    }

    /// One reading, or none counted while the box hides a game from the detector.
    /// `running`: whether a program of that name still runs.
    fn judge<'a>(
        &self,
        steady: &'a mut Steady,
        reading: Option<Trigger>,
        running: impl Fn(&str) -> bool,
    ) -> Option<&'a Trigger> {
        if reading.is_none()
            && self.overlay.load(Ordering::SeqCst)
            && steady.playing()
            && steady.held < HOLD_SAMPLES
            && steady.on.as_ref().is_some_and(|t| running(&t.program))
        {
            steady.held += 1;
            steady.on.as_ref()
        } else {
            steady.sample(reading)
        }
    }

    /// Held while a compatible server on this PC writes a reply. Its program can have any name
    /// (often just `python.exe`), so its own heavy graphics use would look like a game and
    /// pause the very replies causing it.
    pub fn serving(&self) -> Serving<'_> {
        self.serving.fetch_add(1, Ordering::SeqCst);
        Serving(&self.serving)
    }

    /// Whether a busy program behind the window in front may be that server's own work. A
    /// full-screen game, and a busy one in front, always count.
    fn server_writing(&self) -> bool {
        !self.status().active() && self.serving.load(Ordering::SeqCst) > 0
    }

    /// Whether a compatible server on this PC keeps its model loaded through Game mode.
    pub fn server_kept(&self) -> bool {
        self.activity
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .server_kept
    }

    fn set_server_kept(&self, kept: bool) {
        self.activity
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .server_kept = kept;
    }

    pub fn status(&self) -> Status {
        self.activity
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .status
    }

    /// What started the current episode of Game mode, or the last one this session.
    pub fn trigger(&self) -> Option<Trigger> {
        self.activity
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .trigger
            .clone()
    }

    fn set_trigger(&self, trigger: &Trigger) {
        self.activity
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .trigger = Some(trigger.clone());
    }

    fn update(&self, next: Status, emit: &impl Fn(Report)) {
        let mut activity = self.activity.lock().unwrap_or_else(|err| err.into_inner());
        if activity.status != next {
            if next.active() && !activity.status.active() {
                activity.episode = activity.episode.wrapping_add(1);
            }
            activity.status = next;
            let report = Report {
                status: next,
                trigger: activity.trigger.clone(),
                server_kept: activity.server_kept,
            };
            drop(activity);
            emit(report);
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
        // Windows takes about two seconds to say that nothing is listening, and no claim is held
        // yet, so this first question may take longer than an unload.
        let asked = client.clone().with_timeout(LOADED_TIMEOUT).loaded_models();
        let client = client.with_timeout(UNLOAD_TIMEOUT);
        let models = match asked {
            Ok(models) => models,
            // Ollama is off, so none of its models is loaded: nothing failed.
            Err(e) if e.kind == ErrorKind::NotRunning => return Some(true),
            Err(_) => return Some(false),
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

    fn finish_unload(&self, episode: u64, success: bool, emit: &impl Fn(Report)) {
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

    /// A placement probe needs to resize and unload a runner without racing inference.
    pub(crate) fn idle_inference(&self) -> Option<std::sync::RwLockWriteGuard<'_, ()>> {
        self.inference.try_write().ok()
    }

    pub fn wait(&self, cancel: &CancelToken, mut on_pause: impl FnMut(bool)) -> bool {
        if self.status().active() && !cancel.is_cancelled() {
            on_pause(true);
            while self.status().active() && !cancel.is_cancelled() {
                std::thread::sleep(Duration::from_millis(100));
            }
            on_pause(false);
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
        emit: impl Fn(Report) + Send + 'static,
    ) {
        let (stop, signal) = mpsc::channel();
        *self.stop.lock().unwrap_or_else(|err| err.into_inner()) = Some(stop);
        let game = Arc::clone(self);
        if let Err(err) = std::thread::Builder::new()
            .name("observatory-game-mode".into())
            .spawn(move || {
                let mut detector = platform::Detector::new();
                let mut steady = Steady::default();
                let mut unload = None::<(u64, mpsc::Receiver<Option<bool>>)>;
                loop {
                    let prefs = settings.get().unwrap_or_default();
                    let previous = game.status();
                    game.set_server_kept(crate::remote_ollama::server_on_this_pc(&prefs));
                    let reading = if enabled(&prefs, ENABLED) {
                        detector.read(game.server_writing())
                    } else {
                        None
                    };
                    let next = match reading {
                        Some(reading) => match game.judge(&mut steady, reading, is_running) {
                            Some(_) if previous.active() => previous,
                            Some(trigger) => {
                                game.set_trigger(trigger);
                                Status::Active
                            }
                            None => Status::Ready,
                        },
                        None => {
                            steady = Steady::default();
                            if enabled(&prefs, ENABLED) {
                                Status::Unavailable
                            } else {
                                Status::Off
                            }
                        }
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

/// Whether a program with this file name runs. One Windows wouldn't name can't be looked for, so
/// only [`HOLD_SAMPLES`] limits it.
fn is_running(program: &str) -> bool {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
    if program == UNNAMED {
        return true;
    }
    let mut system = System::new();
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    system
        .processes()
        .values()
        .any(|p| p.name().eq_ignore_ascii_case(program))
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

        pub fn read(&mut self, _: bool) -> Option<Option<super::Trigger>> {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const GAME: &str = r"D:\Games\Owl Hunt\owlhunt.exe";

    fn full_screen(image: &str) -> Window<'_> {
        Window {
            image: Some(image),
            class: "UnityWndClass",
            covers_monitor: true,
            ..Window::default()
        }
    }

    fn busy(image: &str, percent: f64) -> GpuUse {
        GpuUse {
            image: image.to_owned(),
            own: false,
            foreground: false,
            percent,
        }
    }

    fn game() -> Option<Trigger> {
        graphics_trigger(&[busy(GAME, 90.0)], false)
    }

    #[test]
    fn a_full_screen_game_and_a_busy_graphics_card_name_the_program() {
        assert_eq!(
            full_screen_trigger(&full_screen(GAME)),
            Some(Trigger {
                program: "owlhunt.exe".to_owned(),
                reason: Reason::FullScreen
            })
        );
        assert_eq!(
            graphics_trigger(
                &[
                    busy(r"C:\Tools\render.exe", 80.0),
                    busy(GAME, 97.0),
                    busy(r"C:\Tools\quiet.exe", 3.0),
                ],
                false
            ),
            Some(Trigger {
                program: "owlhunt.exe".to_owned(),
                reason: Reason::Graphics
            })
        );
        assert_eq!(graphics_trigger(&[busy(GAME, 74.9)], false), None);
        // A window Windows won't name still counts when it fills the screen.
        let unnamed = Window {
            image: None,
            ..full_screen(GAME)
        };
        assert!(full_screen_trigger(&unnamed).is_some());
    }

    #[test]
    fn ollama_observatory_and_windows_itself_are_never_a_game() {
        for image in [
            r"C:\Users\x\AppData\Local\Programs\Ollama\ollama.exe",
            r"C:\Users\x\AppData\Local\Programs\Ollama\ollama app.exe",
            r"C:\Users\x\AppData\Local\Programs\Ollama\lib\ollama\llama-server.exe",
            r"C:\Elsewhere\llama-server.exe",
            r"C:\Windows\explorer.exe",
            r"C:\Windows\System32\dwm.exe",
            r"C:\Windows\SystemApps\ShellExperienceHost.exe",
            r"C:\Windows\SystemApps\SearchHost.exe",
            r"C:\Program Files (x86)\Microsoft\EdgeWebView\msedgewebview2.exe",
            r"C:\Programs\Observatory\observatory-app.exe",
        ] {
            assert_eq!(
                graphics_trigger(&[busy(image, 99.0)], false),
                None,
                "{image}"
            );
            assert_eq!(full_screen_trigger(&full_screen(image)), None, "{image}");
        }
        let own = GpuUse {
            own: true,
            ..busy(GAME, 99.0)
        };
        assert_eq!(graphics_trigger(&[own], false), None);
        assert_eq!(
            full_screen_trigger(&Window {
                own: true,
                ..full_screen(GAME)
            }),
            None
        );
    }

    #[test]
    fn the_desktop_ordinary_windows_and_maximised_apps_are_not_full_screen_games() {
        for class in SHELL_WINDOWS {
            let window = Window {
                class,
                ..full_screen(GAME)
            };
            assert_eq!(full_screen_trigger(&window), None, "{class}");
        }
        let titled = Window {
            has_title_bar: true,
            ..full_screen(GAME)
        };
        let part_screen = Window {
            covers_monitor: false,
            ..full_screen(GAME)
        };
        // An app with its own title bar, maximised where there is no taskbar.
        let maximised = Window {
            maximised: true,
            resizable: true,
            ..full_screen(GAME)
        };
        for window in [titled, part_screen, maximised] {
            assert_eq!(full_screen_trigger(&window), None);
        }
    }

    #[test]
    fn brief_readings_never_start_game_mode() {
        let mut steady = Steady::default();
        // Bursts shorter than the wait, however many, with a clear sample between them.
        for _ in 0..20 {
            for _ in 0..ENTER_SAMPLES - 1 {
                assert_eq!(steady.sample(game()), None);
            }
            assert_eq!(steady.sample(None), None);
        }
    }

    #[test]
    fn a_game_starts_game_mode_after_a_while_and_a_short_gap_does_not_end_it() {
        let mut steady = Steady::default();
        for _ in 0..ENTER_SAMPLES - 1 {
            assert_eq!(steady.sample(game()), None);
        }
        assert_eq!(steady.sample(game()).unwrap().program, "owlhunt.exe");
        // A loading screen or a quick look at another window.
        for _ in 0..3 {
            for _ in 0..LEAVE_SAMPLES - 1 {
                assert!(steady.sample(None).is_some());
            }
            assert!(steady.sample(game()).is_some());
        }
        for _ in 0..LEAVE_SAMPLES - 1 {
            assert!(steady.sample(None).is_some());
        }
        assert_eq!(steady.sample(None), None);
        // Starting again takes the full wait again.
        assert_eq!(steady.sample(game()), None);
    }

    #[test]
    fn reports_carry_the_program_and_keep_it_after_game_mode_ends() {
        let mode = GameMode::default();
        let trigger = game().unwrap();
        mode.set_trigger(&trigger);
        let seen = std::cell::RefCell::new(Vec::new());
        let emit = |report: Report| seen.borrow_mut().push(report);
        mode.update(Status::Active, &emit);
        mode.update(Status::Ready, &emit);
        assert_eq!(
            serde_json::to_value(&seen.borrow()[0]).unwrap(),
            json!({"status": "active", "trigger": {"program": "owlhunt.exe", "reason": "graphics"}})
        );
        assert_eq!(seen.borrow()[1].trigger, Some(trigger.clone()));
        assert_eq!(mode.trigger(), Some(trigger));
    }

    #[test]
    fn a_server_of_ones_own_is_reported_as_kept_and_only_the_program_in_front_counts() {
        let mode = GameMode::default();
        mode.set_server_kept(true);
        let report = std::cell::RefCell::new(None);
        mode.update(Status::Active, &|r| *report.borrow_mut() = Some(r));
        let report = serde_json::to_value(report.borrow().as_ref().unwrap()).unwrap();
        assert_eq!(report["server_kept"], true);
        mode.update(Status::Ready, &|_| {});

        assert!(!mode.server_writing(), "no reply is being written");
        let serving = mode.serving();
        assert!(mode.server_writing());
        // The server works behind everything: not a game.
        let server = busy(r"C:\Tools\myserver.exe", 99.0);
        assert_eq!(graphics_trigger(std::slice::from_ref(&server), true), None);
        // A game in a window in front counts, though the server is busier.
        let in_front = GpuUse {
            foreground: true,
            ..busy(GAME, 80.0)
        };
        let seen = graphics_trigger(&[server, in_front], true).unwrap();
        assert_eq!(seen.program, "owlhunt.exe");
        drop(serving);
        assert!(!mode.server_writing());
        assert!(never_a_game(r"C:\Tools\koboldcpp-nocuda.exe"));
    }

    #[test]
    fn work_resumes_after_game_mode_clears() {
        let game = Arc::new(GameMode::default());
        game.update(Status::Active, &|_| {});
        let state = Arc::clone(&game);
        let mut events = Vec::new();
        let on_pause = move |paused| {
            events.push(paused);
            if paused {
                state.update(Status::Ready, &|_| {});
            } else {
                assert_eq!(events, [true, false]);
            }
        };
        assert!(game.wait(&CancelToken::new(), on_pause));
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
                .filter(|(path, _)| path == "/api/generate")
                .count(),
            1
        );
    }

    #[test]
    fn with_ollama_off_there_is_nothing_to_unload_and_nothing_failed() {
        let game = GameMode::default();
        game.set_test_status(Status::Active);
        let episode = game.pending_unload().unwrap();
        let off = OllamaClient::new("127.0.0.1:9".parse().unwrap()).unwrap();
        assert_eq!(game.unload_models(episode, off), Some(true));
    }

    #[test]
    fn cancellation_leaves_a_game_pause_without_waiting_for_resume() {
        let game = GameMode::default();
        game.update(Status::Active, &|_| {});
        let cancel = CancelToken::new();
        let handle = cancel.clone();
        let mut events = Vec::new();
        let on_pause = move |paused| {
            events.push(paused);
            if paused {
                handle.cancel();
            } else {
                assert_eq!(events, [true, false]);
            }
        };
        assert!(!game.wait(&cancel, on_pause));
    }

    /// S18a: asking a quick question over a game neither ends Game mode nor starts it.
    #[test]
    fn the_quick_ask_box_over_a_game_does_not_end_game_mode() {
        let game = GameMode::default();
        let trigger = || full_screen_trigger(&full_screen(GAME));
        let mut steady = Steady::default();
        let runs = |program: &str| program == "owlhunt.exe";
        game.set_overlay(true);
        assert_eq!(game.judge(&mut steady, None, runs), None);
        for _ in 0..ENTER_SAMPLES {
            game.judge(&mut steady, trigger(), runs);
        }
        for _ in 0..LEAVE_SAMPLES * 3 {
            assert!(game.judge(&mut steady, None, runs).is_some());
        }
        // The box closed: the usual count.
        game.set_overlay(false);
        for _ in 0..LEAVE_SAMPLES - 1 {
            assert!(game.judge(&mut steady, None, runs).is_some());
        }
        // Opened again after the game was gone: it still ends.
        game.set_overlay(true);
        assert_eq!(game.judge(&mut steady, None, runs), None);
    }

    /// S18a: the box left open doesn't keep Game mode on once the game has ended, nor for ever.
    #[test]
    fn the_quick_ask_box_holds_game_mode_only_while_the_game_runs() {
        let readings_until_off = |runs: bool| {
            let game = GameMode::default();
            let mut steady = Steady::default();
            for _ in 0..ENTER_SAMPLES {
                game.judge(&mut steady, full_screen_trigger(&full_screen(GAME)), |_| {
                    true
                });
            }
            game.set_overlay(true);
            (1..=1000).find(|_| game.judge(&mut steady, None, |_| runs).is_none())
        };
        assert_eq!(readings_until_off(false), Some(LEAVE_SAMPLES));
        assert_eq!(readings_until_off(true), Some(HOLD_SAMPLES + LEAVE_SAMPLES));
    }

    #[test]
    fn a_running_program_is_found_by_its_name() {
        let me = std::env::current_exe().unwrap();
        let name = me.file_name().unwrap().to_str().unwrap();
        // Linux keeps only the first 15 letters of a name, and has no Game mode.
        #[cfg(windows)]
        assert!(is_running(&name.to_uppercase()));
        assert!(!is_running(&format!("no-{name}")));
        assert!(is_running(UNNAMED));
    }
}
