//! S18a: questions from the quick ask box.
//!
//! They go through the same engine as the Chat page, so an answer is saved, its request is
//! recorded, it waits while a game runs and it is stopped at exit. What differs:
//!
//! - **One chat a day**, "Quick asks, 24 December 2026", an ordinary chat in the list. Its id is
//!   remembered in `settings.json` ([`KEY`]); a chat that was deleted, or that a newer version
//!   wrote, is not used again.
//! - **Each new question starts fresh.** Its message carries [`switch::QUICK`], and requests on
//!   this PC leave out what came before it. A follow-up in the box has no such mark.
//! - **Chat only.** No file tools, commands, skills, plug-ins or knowledge, whatever the default
//!   permissions say. My instructions and the model's own settings apply as usual.
//! - **Models on this PC only.** One on another computer is not listed, and refused if named.

use super::*;
use crate::dev::effort::Effort;
use crate::remote_ollama::Destination;

/// The settings key quick ask keeps its choices under (`crate::quick_ask` reads the rest).
pub const KEY: &str = "quickAsk";
/// The chat key saying which day a Quick asks chat is for.
pub const CHAT_KEY: &str = "quickAsk";

pub const REMOTE: &str = "Quick ask uses models on this PC only, so nothing was sent. Choose another model, or ask in a chat in Observatory.";
pub const GONE: &str =
    "This question's Quick asks chat is gone. Start a new question to ask it on its own.";
pub const STILL_ANSWERING: &str =
    "A reply is still being written in today's Quick asks chat. Wait for it, or stop it first.";
const NO_MODEL: &str = "Install a chat model first. Observatory's Models page can help.";

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// A calendar day as the box sends it (`2026-12-24`, this PC's own date).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Day {
    year: u16,
    month: u8,
    day: u8,
}

impl Day {
    pub fn parse(text: &str) -> Result<Self, String> {
        let bad = || "Invalid date".to_owned();
        let bytes = text.as_bytes();
        let digits = |range: std::ops::Range<usize>| bytes[range].iter().all(u8::is_ascii_digit);
        if bytes.len() != 10
            || bytes[4] != b'-'
            || bytes[7] != b'-'
            || !(digits(0..4) && digits(5..7) && digits(8..10))
        {
            return Err(bad());
        }
        let year: u16 = text[0..4].parse().map_err(|_| bad())?;
        let month: u8 = text[5..7].parse().map_err(|_| bad())?;
        let day: u8 = text[8..10].parse().map_err(|_| bad())?;
        let leap =
            year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
        let days = match month {
            4 | 6 | 9 | 11 => 30,
            2 if leap => 29,
            2 => 28,
            _ => 31,
        };
        if year < 2000 || !(1..=12).contains(&month) || !(1..=days).contains(&day) {
            return Err(bad());
        }
        Ok(Self { year, month, day })
    }

    fn id(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// "Quick asks, 24 December 2026".
    pub fn title(self) -> String {
        let month = MONTHS[usize::from(self.month) - 1];
        format!("Quick asks, {} {month} {}", self.day, self.year)
    }
}

/// How one message is sent as a quick ask (`SendOptions::quick`).
#[derive(Clone, Copy, Debug)]
pub struct Ask<'a> {
    /// A new question, which leaves earlier ones out; false for a follow-up.
    pub fresh: bool,
    day: &'a Day,
}

impl Ask<'_> {
    /// Names a day's new chat. The name counts as chosen, so the first question doesn't replace it.
    pub(super) fn name_chat(self, chat: &mut Chat) {
        chat.set(CHAT_KEY, self.day.id().as_str());
        chat.set_title(&self.day.title());
        chat.set_title_set_by_user(true);
    }
}

/// What the service keeps for quick asks.
#[derive(Default)]
pub(super) struct State {
    /// Held while a question finds or makes the day's chat, so two never make two.
    starting: Mutex<()>,
    /// Whether each model can chat, asked of Ollama once.
    chats: Mutex<HashMap<String, bool>>,
}

/// The setup of a quick ask, refused for a model on another computer.
pub(super) fn chat_only(setup: Setup, chat: Option<&str>) -> Result<Setup, String> {
    if setup.destination().remote {
        return Err(REMOTE.to_owned());
    }
    let mut setup = setup.into_chat_only();
    // Never the effort waiting for the next chat opened in the window ("next").
    setup.agent = Effort::for_chat(&setup.settings, Some(chat.unwrap_or(KEY))).bundle(
        &setup.settings,
        &setup.details.name,
        &setup.tools,
    );
    Ok(setup)
}

/// The day's chat as remembered in the settings.
fn remembered(settings: &observatory_chats::Settings, day: Day) -> Option<String> {
    let chat = settings.get(KEY)?.as_object()?.get("chat")?.as_object()?;
    let text = |key: &str| chat.get(key).and_then(JsonValue::as_str);
    (text("day") == Some(day.id().as_str()))
        .then(|| text("id"))
        .flatten()
        .filter(|id| is_valid_chat_id(id))
        .map(str::to_owned)
}

fn is_quick_chat(chat: &Chat) -> bool {
    chat.get(CHAT_KEY).is_some()
}

impl ChatService {
    /// Sends one question from the box. `follow_up` is the chat whose last answer it follows;
    /// without it the question starts fresh in `day`'s chat. Returns the `start` event.
    pub fn quick_ask(
        self: &Arc<Self>,
        content: &str,
        model: &str,
        day: &str,
        follow_up: Option<&str>,
        sink: Sink,
    ) -> Result<Value, String> {
        let day = Day::parse(day)?;
        if model.is_empty() {
            return Err(NO_MODEL.to_owned());
        }
        // Before anything asks that computer about the model.
        let settings = self.settings.get().map_err(store_error)?;
        if Destination::from_id(&self.settings, &settings, &self.client, model)?.remote {
            return Err(REMOTE.to_owned());
        }
        let _starting = self
            .quick
            .starting
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let chat = match follow_up {
            Some(id) => {
                self.quick_chat(id)?;
                Some(id.to_owned())
            }
            None => {
                // Read under the lock: a question just before this one may have made the chat.
                let settings = self.settings.get().map_err(store_error)?;
                match remembered(&settings, day) {
                    Some(id) => self
                        .store
                        .get(&id)
                        .map_err(store_error)?
                        .is_some_and(|c| is_quick_chat(&c) && c.read_only_reason().is_none())
                        .then_some(id),
                    None => None,
                }
            }
        };
        let start = self
            .send_message(
                chat.as_deref(),
                content,
                model,
                // "Look at this" (a later stage) would pass its picture's upload id here.
                &[],
                SendOptions {
                    quick: Some(Ask {
                        fresh: follow_up.is_none(),
                        day: &day,
                    }),
                    ..SendOptions::default()
                },
                sink,
            )
            .map_err(|e| {
                if e == BUSY {
                    STILL_ANSWERING.to_owned()
                } else {
                    e
                }
            })?;
        if chat.is_none()
            && let Some(id) = start["chat"]["id"].as_str()
        {
            self.remember_quick_chat(day, id);
        }
        Ok(start)
    }

    /// Stops the reply being written in a Quick asks chat; the box can stop no other chat's.
    pub fn quick_stop(&self, chat_id: &str) -> Result<bool, String> {
        self.quick_chat(chat_id)?;
        Ok(self.stop(chat_id))
    }

    /// Refuses a chat that is not a Quick asks chat: the box may stop, continue and open no other.
    pub fn quick_chat(&self, chat_id: &str) -> Result<(), String> {
        check_chat_id(chat_id)?;
        let chat = self.store.get(chat_id).map_err(store_error)?;
        if !chat.is_some_and(|c| is_quick_chat(&c)) {
            return Err(GONE.to_owned());
        }
        Ok(())
    }

    /// Not fatal when it fails: the question is saved, and the next one makes another chat.
    fn remember_quick_chat(&self, day: Day, id: &str) {
        let saved = self.settings.update(|s| {
            let mut all = s
                .get(KEY)
                .and_then(JsonValue::as_object)
                .cloned()
                .unwrap_or_default();
            let mut chat = observatory_chats::JsonObject::new();
            chat.insert("day", day.id().as_str());
            chat.insert("id", id);
            all.insert("chat", chat);
            s.set(KEY, all);
        });
        if let Err(e) = saved {
            crate::applog::info(&format!(
                "quick ask: could not remember the day's chat: {e}"
            ));
        }
    }

    /// The models quick ask offers and the one it starts with:
    /// `{ models: [{ name, label }], model, error }`. Models on this PC that can chat; the
    /// default chat model when it is one of them, else the first.
    pub fn quick_models(&self) -> Result<Value, String> {
        let settings = self.settings.get().map_err(store_error)?;
        let catalog = remote_ollama::catalog_on_this_pc(&self.settings, &settings, &self.client);
        let models: Vec<Value> = catalog
            .models
            .into_iter()
            .filter(|m| !m.remote && (m.server || self.can_chat(&m.id)))
            .map(|m| json!({ "name": m.id, "label": m.display_name().unwrap_or(&m.id) }))
            .collect();
        let saved = settings.model();
        let model = models
            .iter()
            .find(|m| m["name"] == saved)
            .or_else(|| models.first())
            .map_or(Value::Null, |m| m["name"].clone());
        let error = models.is_empty().then(|| {
            catalog
                .error
                .or(catalog.server_error)
                .unwrap_or_else(|| NO_MODEL.to_owned())
        });
        Ok(json!({ "models": models, "model": model, "error": error }))
    }

    /// Whether a local model can do more than make embeddings. One Ollama won't describe can
    /// chat, as in the Chat page's picker, and is asked about again next time.
    fn can_chat(&self, name: &str) -> bool {
        let known = |s: &State| {
            s.chats
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(name)
                .copied()
        };
        if let Some(can) = known(&self.quick) {
            return can;
        }
        let Ok(details) = self.provider.model_details(name) else {
            return true;
        };
        let can = !crate::settings::service::embedding_only(&details.capabilities);
        self.quick
            .chats
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(name.to_owned(), can);
        can
    }
}
