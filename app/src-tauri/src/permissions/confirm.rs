//! Raising a permission needs a person (review 03 F4, D3): a native confirmation shown by Rust,
//! which page script cannot click.
//!
//! - [`RaiseAction`] is the exact change asked for, with its exact scope. The page sends it;
//!   Rust checks it, words the dialog from it ([`RaiseAction::prompt`]) and, only when the
//!   owner confirms, issues a one-time [`RaiseToken`] bound to that action
//!   ([`super::engine::PermissionEngine::request_raise`]). The change is applied only by
//!   redeeming the token for the same action, once. A confirmation for X can't be used for Y.
//! - [`Confirmer`] shows the dialog. The app's is [`NativeConfirmer`]: a Windows task dialog
//!   from rfd (the library under the official `tauri-plugin-dialog`, D3a), opened from Rust
//!   only (the webview has no dialog permission), with Cancel as the default button. Tests inject answers; the self-tests and
//!   anything without a window use [`NoDialog`], which refuses every raise.
//!
//! Lowering a permission (a narrower profile, removing a folder or a saved rule, asking again)
//! never needs a dialog.

use super::model::{Capability, ProfileId, Scope};

/// One change that widens what the model may do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RaiseAction {
    /// Switch one chat (or, with `chat: None`, the next new chat) to a broader profile.
    ChatProfile {
        chat: Option<String>,
        title: String,
        profile: ProfileId,
        workspace: Vec<String>,
    },
    /// Make a broader profile the default for chats without their own choice.
    DefaultProfile {
        profile: ProfileId,
        workspace: Vec<String>,
    },
    /// Add a workspace folder (its checked real path).
    AddFolder { folder: String },
    /// Save an "always allow" rule for one tool in one scope.
    AlwaysAllow {
        capability: Capability,
        tool: String,
        scope: Scope,
    },
    /// Turn "Ask before each lookup" off.
    StopAsking,
    /// S8b: let Local AI On start an `ollama.exe` that has no signature (a build of one's own).
    AllowUnsignedOllama,
    /// Take permission settings from a backup being restored that are broader than the
    /// current ones (each change in plain words, from `permissions::restore`).
    RestorePermissions { changes: Vec<String> },
}

/// What the native dialog says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmPrompt {
    pub title: String,
    pub message: String,
    pub confirm_label: String,
}

/// The owner's answer to a native confirmation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Confirmation {
    Confirmed,
    Declined,
    /// No dialog could be shown; nothing is raised.
    Unavailable(String),
}

/// Shows a native confirmation. Called on a blocking thread, never from the page.
pub trait Confirmer: Send + Sync {
    fn confirm(&self, prompt: &ConfirmPrompt) -> Confirmation;

    /// Why no dialog can be shown at all (the page greys out raising and says so), or `None`.
    fn unavailable(&self) -> Option<&'static str> {
        None
    }
}

/// Where no confirmation window can be shown (the self-tests, services built without a
/// window): refuses every raise and says why. Lowering still works.
pub struct NoDialog;

pub const CONFIRM_PENDING: &str = "Raising a permission needs a Windows confirmation window, which can't be shown here. Nothing was changed; lowering still works.";

impl Confirmer for NoDialog {
    fn confirm(&self, _prompt: &ConfirmPrompt) -> Confirmation {
        Confirmation::Unavailable(CONFIRM_PENDING.to_owned())
    }

    fn unavailable(&self) -> Option<&'static str> {
        Some(CONFIRM_PENDING)
    }
}

/// The label of the dialog's Cancel button. It must differ from every confirm label, because
/// the answer is matched on the pressed button's label.
pub const CANCEL_LABEL: &str = "Cancel";

/// The buttons of a confirmation, in rfd's `OkCancelCustom(first, second)` order. On Windows
/// rfd (common controls v6) shows a task dialog whose two custom buttons are, in this order,
/// "Cancel" and the action's label; the task dialog's default button is the first custom one
/// (`nDefaultButton: 0`), so Enter and a click on the focused button press Cancel. Each custom
/// button answers `Custom(<its own label>)`; Escape, the X button, Alt+F4 and a dialog that
/// failed to open answer `Cancel`.
pub fn dialog_buttons(prompt: &ConfirmPrompt) -> (String, String) {
    (CANCEL_LABEL.to_owned(), prompt.confirm_label.clone())
}

/// Reads rfd's raw answer. Exhaustive on purpose: ONLY `Custom` holding exactly the action's
/// confirm label is a yes. `Ok`, `Yes`, `No`, `Cancel` (Escape, close, Alt+F4, failure),
/// `Custom("Cancel")` and any other label are a no. The plugin's own mapping is not used: it
/// turns a dismissed `OkCancelCustom` dialog into the second button's label.
pub fn answer_from_rfd(prompt: &ConfirmPrompt, result: rfd::MessageDialogResult) -> Confirmation {
    use rfd::MessageDialogResult as R;
    match result {
        R::Custom(label) if label == prompt.confirm_label && label != CANCEL_LABEL => {
            Confirmation::Confirmed
        }
        R::Custom(_) | R::Ok | R::Yes | R::No | R::Cancel => Confirmation::Declined,
    }
}

/// The app's confirmation: a native warning dialog over the main window, shown from Rust with
/// rfd (the library under `tauri-plugin-dialog`, D3a), never from the page. Its text is
/// [`RaiseAction::prompt`]: the exact action and scope. Like the plugin, the dialog is built on
/// the main thread; this (blocking) command thread waits for the answer. One at a time: the
/// engine refuses a second raise while one is open.
/// NOT TESTED automatically: it needs a real window (the wording, the button order and the
/// answer mapping are).
pub struct NativeConfirmer<R: tauri::Runtime> {
    app: tauri::AppHandle<R>,
}

impl<R: tauri::Runtime> NativeConfirmer<R> {
    pub fn new(app: tauri::AppHandle<R>) -> Self {
        Self { app }
    }
}

/// When the dialog could not be shown at all.
pub const DIALOG_FAILED: &str =
    "The confirmation window could not be shown, so nothing was changed.";

impl<R: tauri::Runtime> Confirmer for NativeConfirmer<R> {
    fn confirm(&self, prompt: &ConfirmPrompt) -> Confirmation {
        use tauri::Manager;
        let (first, second) = dialog_buttons(prompt);
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let app = self.app.clone();
        let (title, message) = (prompt.title.clone(), prompt.message.clone());
        let started = self.app.run_on_main_thread(move || {
            let mut dialog = rfd::AsyncMessageDialog::new()
                .set_level(rfd::MessageLevel::Warning)
                .set_title(title)
                .set_description(message)
                .set_buttons(rfd::MessageButtons::OkCancelCustom(first, second));
            if let Some(window) = app.get_webview_window("main") {
                dialog = dialog.set_parent(&window);
            }
            let _ = tx.send(dialog.show());
        });
        if started.is_err() {
            return Confirmation::Unavailable(DIALOG_FAILED.to_owned());
        }
        match rx.recv() {
            Ok(shown) => answer_from_rfd(prompt, tauri::async_runtime::block_on(shown)),
            Err(_) => Confirmation::Unavailable(DIALOG_FAILED.to_owned()),
        }
    }
}

/// The longest text from a chat title or a path put in a dialog (in characters).
pub const MAX_DIALOG_FIELD: usize = 260;

/// A user-controlled value (chat title, path, tool name) made safe for a dialog line: control
/// characters and line breaks become spaces, bidirectional overrides, isolates and marks
/// (U+202A–U+202E, U+2066–U+2069, U+200E, U+200F, U+061C) and other invisible format
/// characters are removed, runs of spaces collapse, and the result is cut to
/// [`MAX_DIALOG_FIELD`] characters with "…". Empty becomes "(no name)".
pub fn dialog_text(raw: &str) -> String {
    let mut out = String::new();
    let mut space = false;
    for c in raw.chars() {
        let bidi = matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{061C}');
        let invisible = matches!(c, '\u{200B}'..='\u{200D}' | '\u{2060}'..='\u{2064}' | '\u{FEFF}' | '\u{00AD}');
        if bidi || invisible {
            continue;
        }
        if c.is_control() || c.is_whitespace() {
            space = true;
            continue;
        }
        if space && !out.is_empty() {
            out.push(' ');
        }
        space = false;
        out.push(c);
    }
    if out.chars().count() > MAX_DIALOG_FIELD {
        out = out.chars().take(MAX_DIALOG_FIELD - 1).collect::<String>() + "…";
    }
    if out.is_empty() {
        "(no name)".to_owned()
    } else {
        out
    }
}

/// The most items (folders, settings) one dialog lists; the rest are counted.
const MAX_DIALOG_ITEMS: usize = 20;

/// Labelled lines, one per user-controlled value: "  Folder: D:\proj".
fn labelled(label: &str, items: &[String]) -> String {
    if items.is_empty() {
        return format!("  {label}: none yet (add one in Settings › Developer)");
    }
    let mut lines: Vec<String> = items
        .iter()
        .take(MAX_DIALOG_ITEMS)
        .map(|i| format!("  {label}: {}", dialog_text(i)))
        .collect();
    if items.len() > MAX_DIALOG_ITEMS {
        lines.push(format!("  …and {} more", items.len() - MAX_DIALOG_ITEMS));
    }
    lines.join("\n")
}

const ONLY_IF_YOU: &str = "Only confirm if you asked for this yourself. A model, a file or a web page can never ask for it.";

impl RaiseAction {
    /// The dialog, worded from the action alone: exactly what will be granted. Every value a
    /// person or a file could have chosen (a chat title, a path, a tool name) is on its own
    /// labelled line and passed through [`dialog_text`].
    pub fn prompt(&self) -> ConfirmPrompt {
        let (title, message, confirm) = match self {
            Self::ChatProfile {
                chat,
                title,
                profile,
                workspace,
            } => {
                let which = match chat {
                    Some(_) => format!("this chat:\n  Chat: {}", dialog_text(title)),
                    None => "your next new chat.".to_owned(),
                };
                (
                    format!("Switch to {}?", profile.label()),
                    format!(
                        "Observatory will switch {which}\n\nNew profile: {}. {}\n\nWorkspace folders:\n{}\n\nThis lasts until you change it or close Observatory. {ONLY_IF_YOU}",
                        profile.label(),
                        profile.summary(),
                        labelled("Folder", workspace)
                    ),
                    format!("Switch to {}", profile.label()),
                )
            }
            Self::DefaultProfile { profile, workspace } => (
                format!("Make {} the default?", profile.label()),
                format!(
                    "Chats without their own choice will use the profile {}. {}\n\nWorkspace folders:\n{}\n\n{ONLY_IF_YOU}",
                    profile.label(),
                    profile.summary(),
                    labelled("Folder", workspace)
                ),
                format!("Use {}", profile.label()),
            ),
            Self::AddFolder { folder } => (
                "Add a workspace folder?".to_owned(),
                format!(
                    "In chats using Coding, the model will be able to read (never change) the files in this folder:\n{}\n\nPrivate files, hidden files and links inside it are still never read. {ONLY_IF_YOU}",
                    labelled("Folder", std::slice::from_ref(folder))
                ),
                "Add folder".to_owned(),
            ),
            Self::AlwaysAllow {
                capability,
                tool,
                scope,
            } => (
                "Always allow without asking?".to_owned(),
                format!(
                    "From now on the model may use this tool without asking you first, in every chat using Coding:\n  Tool: {} ({})\n{}\n\nIt stays until you remove it in Settings › Developer › Saved permissions. {ONLY_IF_YOU}",
                    dialog_text(tool),
                    capability.label(),
                    labelled(
                        if matches!(scope, Scope::Host(_)) {
                            "Site"
                        } else {
                            "Folder"
                        },
                        &[scope.text().to_owned()]
                    )
                ),
                "Always allow".to_owned(),
            ),
            Self::StopAsking => (
                "Stop asking before each lookup?".to_owned(),
                format!(
                    "In chats using Coding, the model will read files in your workspace folders without asking you first. Each lookup still shows on the reply. {ONLY_IF_YOU}"
                ),
                "Stop asking".to_owned(),
            ),
            Self::AllowUnsignedOllama => (
                "Allow an unsigned Ollama?".to_owned(),
                format!(
                    "Local AI On will also start an ollama.exe that has no signature, so Observatory can't confirm it is Ollama's own program. Only do this if you built Ollama yourself.\n\nA program with a broken signature or one signed by someone else is still refused, and so is an unsigned Ollama installer. It stays until you turn it off in Settings › General › Local AI. {ONLY_IF_YOU}"
                ),
                "Allow unsigned Ollama".to_owned(),
            ),
            Self::RestorePermissions { changes } => (
                "Restore these permissions too?".to_owned(),
                format!(
                    "The backup you are restoring gives the model more access than it has now:\n{}\n\nChoose Restore permissions to take them from the backup. Cancel restores everything else and keeps your current permission settings. {ONLY_IF_YOU}",
                    labelled("Change", changes)
                ),
                "Restore permissions".to_owned(),
            ),
        };
        ConfirmPrompt {
            title,
            message,
            confirm_label: confirm,
        }
    }

    /// The exact action as text: what a token is bound to. Two actions share a binding only
    /// when every field is equal (folder paths compared without case, as Windows does).
    pub fn binding(&self) -> String {
        match self {
            Self::AddFolder { folder } => format!("AddFolder({})", folder.to_lowercase()),
            Self::AlwaysAllow {
                capability,
                tool,
                scope,
            } => format!(
                "AlwaysAllow({},{tool},{:?})",
                capability.id(),
                match scope {
                    Scope::Folder(p) => Scope::Folder(p.to_lowercase()),
                    other => other.clone(),
                }
            ),
            other => format!("{other:?}"),
        }
    }
}

/// Answers from a script (tests only): each call takes the next answer and records the prompt.
#[cfg(test)]
pub struct Scripted {
    answers: std::sync::Mutex<std::collections::VecDeque<bool>>,
    pub seen: std::sync::Mutex<Vec<ConfirmPrompt>>,
}

#[cfg(test)]
impl Scripted {
    pub fn new(answers: &[bool]) -> Self {
        Self {
            answers: std::sync::Mutex::new(answers.iter().copied().collect()),
            seen: std::sync::Mutex::new(Vec::new()),
        }
    }
}

#[cfg(test)]
impl Confirmer for Scripted {
    fn confirm(&self, prompt: &ConfirmPrompt) -> Confirmation {
        self.seen.lock().unwrap().push(prompt.clone());
        match self.answers.lock().unwrap().pop_front() {
            Some(true) => Confirmation::Confirmed,
            Some(false) => Confirmation::Declined,
            None => Confirmation::Unavailable("no scripted answer".to_owned()),
        }
    }
}
