//! Quick ask's commands. The box may use only the first group (`capabilities/quick-ask.json`),
//! the main window only the second; neither can name a shortcut the rules in `shortcut.rs`
//! refuse.

use super::{QuickAsk, window, window::QuickBox};
use crate::bridge_util::{blocking, off_main};
use crate::chat::bridge::ChatState;
use crate::game_mode::GameMode;
use serde_json::{Value, json};
use std::sync::Arc;
use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

/// Tells the main window that a Quick asks chat changed (`{ chatId }`).
pub const CHANGED: &str = "quick-ask-chat";
/// Asks the main window to open a chat (`{ chatId }`).
pub const OPEN_CHAT: &str = "quick-ask-open-chat";
const TASK: &str = "The quick ask failed";
const STARTING: &str = "Observatory is still starting. Try again in a moment.";

// ---- The box ------------------------------------------------------------------------------

/// `{ models: [{name, label}], model, error, gameMode: {status, serverKept} }`.
#[tauri::command]
pub async fn quick_ask_state(app: AppHandle, chats: State<'_, ChatState>) -> Result<Value, String> {
    off_main(chats.service(), "quick_ask_state", TASK, move |s| {
        let mut reply = s.quick_models()?;
        let game = app.try_state::<Arc<GameMode>>();
        reply["gameMode"] = json!({
            "status": game.as_ref().map(|g| g.status()),
            "serverKept": game.as_ref().is_some_and(|g| g.server_kept()),
        });
        Ok(reply)
    })
    .await
}

/// Sends a question; `follow_up` is the chat it continues. Returns the `start` event; the reply
/// comes through `on_event`, as in a chat.
#[tauri::command]
pub async fn quick_ask_send(
    app: AppHandle,
    chats: State<'_, ChatState>,
    content: String,
    model: String,
    day: String,
    follow_up: Option<String>,
    on_event: Channel<Value>,
) -> Result<Value, String> {
    off_main(chats.service(), "quick_ask_send", TASK, move |s| {
        let quick_box = app.try_state::<QuickBox>().ok_or(STARTING)?;
        quick_box.sending();
        let main = app.clone();
        let mut chat = Value::Null;
        let started = s.quick_ask(
            &content,
            &model,
            &day,
            follow_up.as_deref(),
            Box::new(move |event| {
                let kind = event["type"].as_str().unwrap_or_default();
                if kind == "start" {
                    chat = event["chat"]["id"].clone();
                }
                if matches!(kind, "start" | "saved") {
                    let _ = main.emit_to("main", CHANGED, json!({ "chatId": chat }));
                }
                let _ = on_event.send(event);
            }),
        );
        match &started {
            Ok(start) => quick_box.replying(start["chat"]["id"].as_str().unwrap_or_default()),
            Err(_) => quick_box.done(),
        }
        started
    })
    .await
}

/// Stops the reply being written in a Quick asks chat.
#[tauri::command]
pub async fn quick_ask_stop(chats: State<'_, ChatState>, chat_id: String) -> Result<bool, String> {
    off_main(chats.service(), "quick_ask_stop", TASK, move |s| {
        s.quick_stop(&chat_id)
    })
    .await
}

/// Esc: hides the box. A running reply goes on.
#[tauri::command]
pub async fn quick_ask_hide(app: AppHandle) -> Result<(), String> {
    window::hide(&app);
    Ok(())
}

/// The height the box's content needs, in CSS pixels; kept within the screen.
#[tauri::command]
pub async fn quick_ask_fit(window: WebviewWindow, height: f64) -> Result<(), String> {
    window::set_height(&window, height)
}

/// "Open in Observatory": the main window comes forward with the chat open.
#[tauri::command]
pub async fn quick_ask_open_chat(
    app: AppHandle,
    chats: State<'_, ChatState>,
    chat_id: String,
) -> Result<(), String> {
    if chats.service().chat_title(&chat_id)?.is_none() {
        return Err(crate::chat::service::NOT_FOUND.to_owned());
    }
    window::hide(&app);
    crate::tray::bridge::show_main(&app);
    app.emit_to("main", OPEN_CHAT, json!({ "chatId": chat_id }))
        .map_err(|e| e.to_string())
}

// ---- The main window ----------------------------------------------------------------------

/// The quick ask setting (see [`QuickAsk::status`]).
#[tauri::command]
pub async fn quick_ask_settings(app: AppHandle) -> Result<Value, String> {
    blocking("quick_ask_settings", TASK, move || {
        app.try_state::<QuickAsk>().ok_or(STARTING)?.status()
    })
    .await
}

/// Turns quick ask on or off; on again tries a refused shortcut once more. Returns the setting.
#[tauri::command]
pub async fn quick_ask_set(app: AppHandle, on: bool) -> Result<Value, String> {
    blocking("quick_ask_set", TASK, move || {
        let quick = app.try_state::<QuickAsk>().ok_or(STARTING)?;
        quick.set_on(on)?;
        if !on {
            window::close(&app);
        }
        crate::tray::bridge::refresh(&app);
        quick.status()
    })
    .await
}

/// Changes the shortcut (`""`: none). Returns the setting; an error leaves it as it was.
#[tauri::command]
pub async fn quick_ask_shortcut(app: AppHandle, shortcut: String) -> Result<Value, String> {
    blocking("quick_ask_shortcut", TASK, move || {
        let quick = app.try_state::<QuickAsk>().ok_or(STARTING)?;
        quick.set_shortcut(&shortcut)?;
        crate::tray::bridge::refresh(&app);
        quick.status()
    })
    .await
}

/// Opens the box from the command palette.
#[tauri::command]
pub async fn quick_ask_open(app: AppHandle) -> Result<(), String> {
    blocking("quick_ask_open", TASK, move || window::open(&app)).await
}
