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
//! Lowering a permission (a narrower profile, removing a folder or an allow rule, asking again)
//! never needs a dialog.

use super::model::{Capability, EditApproval, ProfileId, Scope};
use crate::dev::commands::sandbox::{Access, access};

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
    AddFolder {
        folder: String,
    },
    /// Save an "always allow" rule for one tool in one scope.
    AlwaysAllow {
        capability: Capability,
        tool: String,
        scope: Scope,
    },
    /// Save one explicit executable and argument-prefix rule for a project.
    /// A saved command approval; `true` when another computer may have changed its project
    /// since it was last checked here (the dialog says so).
    CommandRule(crate::dev::commands::Rule, bool),
    RemoteWorkspace {
        origin: String,
        capability: Capability,
        folders: Vec<String>,
    },
    RemoveRestrictions {
        rules: Vec<String>,
    },
    /// Turn "Ask before each lookup" off.
    StopAsking,
    /// H2: ask less before the model changes files.
    EditApproval {
        to: EditApproval,
    },
    PermissionMode {
        chat: Option<String>,
        to: super::mode::Mode,
    },
    /// S8b: let Local AI On start an `ollama.exe` that has no signature (a build of one's own).
    AllowUnsignedOllama,
    /// D20: let a plug-in's program run as you.
    McpEnable(Box<McpLaunch>),
    /// D20: stop asking before one tool of a plug-in.
    McpToolAllow {
        server: String,
        name: String,
        tool: String,
        kind: crate::mcp::config::Kind,
        /// The start of what the plug-in says about it.
        description: String,
        /// The tool's definition, so a changed one needs a new confirmation.
        fingerprint: String,
    },
    /// Take permission settings from a backup being restored that are broader than the
    /// current ones (each change in plain words, from `permissions::restore`).
    RestorePermissions {
        changes: Vec<String>,
    },
}

/// D20: everything that will run when a plug-in is enabled, as checked on disk just now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpLaunch {
    pub id: String,
    pub name: String,
    pub program: McpFile,
    pub script: Option<McpFile>,
    pub args: Vec<String>,
    pub env: std::collections::BTreeMap<String, String>,
    /// Why Observatory can't tell what will run (a package runner, no script), if so.
    pub unverified: Option<&'static str>,
    /// The stored entry said it was confirmed, but not on this PC by this copy.
    pub unsealed: bool,
    /// Tools already switched on, and how many of them run without asking.
    pub tools_on: usize,
    pub tools_allowed: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpFile {
    pub path: String,
    pub sha256: String,
    /// The hash confirmed before, when it was another one.
    pub was: Option<String>,
    /// "signed by X" or "has no signature"; not looked at for a script.
    pub signer: Option<String>,
}

impl McpFile {
    fn lines(&self, label: &str) -> String {
        let mut out = format!("{label}: {}", shown(&self.path));
        if let Some(signer) = &self.signer {
            out.push_str(&format!("\n  It {}.", dialog_text(signer)));
        }
        if let Some(was) = &self.was {
            out.push_str(&format!(
                "\n  SHA-256 confirmed before: {}",
                wrap_dialog_field(was)
            ));
        }
        out.push_str(&format!(
            "\n  SHA-256{}: {}",
            if self.was.is_some() { " now" } else { "" },
            wrap_dialog_field(&self.sha256)
        ));
        out
    }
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

#[cfg(windows)]
pub const CONFIRM_PENDING: &str = "Raising a permission needs a Windows confirmation window, which can't be shown here. Nothing was changed; lowering still works.";
#[cfg(not(windows))]
pub const CONFIRM_PENDING: &str = "Raising a permission needs a confirmation window, which can't be shown here. Nothing was changed; lowering still works.";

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
/// (Linux uses its own GTK dialog, [`gtk_dialog`]; this mapping stays tested there too.)
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub fn dialog_buttons(prompt: &ConfirmPrompt) -> (String, String) {
    (CANCEL_LABEL.to_owned(), prompt.confirm_label.clone())
}

/// Reads rfd's raw answer. Exhaustive on purpose: ONLY `Custom` holding exactly the action's
/// confirm label is a yes. `Ok`, `Yes`, `No`, `Cancel` (Escape, close, Alt+F4, failure),
/// `Custom("Cancel")` and any other label are a no. The plugin's own mapping is not used: it
/// turns a dismissed `OkCancelCustom` dialog into the second button's label.
#[cfg_attr(target_os = "linux", allow(dead_code))]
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
    /// S9, Linux: a GTK message dialog built on GTK's main thread ([`gtk_dialog`]), not rfd's.
    #[cfg(target_os = "linux")]
    fn confirm(&self, prompt: &ConfirmPrompt) -> Confirmation {
        use tauri::Manager;
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let app = self.app.clone();
        let prompt = prompt.clone();
        let started = self.app.run_on_main_thread(move || {
            use gtk::prelude::Cast;
            let parent: Option<gtk::Window> = app
                .get_webview_window("main")
                .and_then(|w| w.gtk_window().ok())
                .map(|w| w.upcast());
            let answer = tx.clone();
            let shown = gtk_dialog::show(&prompt, parent.as_ref(), move |c| {
                let _ = answer.send(c);
            });
            if let Err(unavailable) = shown {
                let _ = tx.send(unavailable);
            }
        });
        if started.is_err() {
            return Confirmation::Unavailable(DIALOG_FAILED.to_owned());
        }
        // A dialog destroyed without an answer drops its sender: that is "unavailable" too.
        rx.recv()
            .unwrap_or_else(|_| Confirmation::Unavailable(DIALOG_FAILED.to_owned()))
    }

    #[cfg(not(target_os = "linux"))]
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

/// S9, Linux: the confirmation as a GTK message dialog, built on GTK's main thread (where Tauri
/// runs GTK). Not rfd's: rfd's GTK message dialog gives custom buttons the stock OK and Cancel
/// answers, so neither the button order nor the answer could be read exactly.
///
/// - Cancel is the first button and the default (Enter presses it, and it has the focus); the
///   action's button comes second.
/// - Only the action's own button answers [`gtk_dialog::CONFIRM_RESPONSE`]; that alone is a yes
///   ([`gtk_dialog::answer_from_gtk`], exhaustive). Cancel, Escape, the close button, a dialog
///   destroyed with its window and any other answer are a no.
/// - Fails closed: when GTK is not running on this thread (no display, or called from the wrong
///   thread) no dialog is built and the answer is `Unavailable`; a dialog that goes away
///   without an answer drops its callback, which the caller reads as `Unavailable`.
#[cfg(target_os = "linux")]
pub mod gtk_dialog {
    use super::{CANCEL_LABEL, ConfirmPrompt, Confirmation, DIALOG_FAILED};
    use gtk::prelude::*;
    use gtk::{ButtonsType, DialogFlags, MessageDialog, MessageType, ResponseType};
    use std::cell::RefCell;
    use std::rc::Rc;

    /// The one answer callback, taken by whichever of "answered" and "destroyed" comes first.
    type Once = Rc<RefCell<Option<Box<dyn FnOnce(Confirmation)>>>>;

    /// The answer of the action's own button: a positive, application-defined id that no GTK
    /// stock answer uses.
    pub const CONFIRM_RESPONSE: u16 = 1;

    /// GTK's answer read exhaustively: ONLY [`CONFIRM_RESPONSE`] is a yes.
    pub fn answer_from_gtk(response: ResponseType) -> Confirmation {
        match response {
            ResponseType::Other(id) if id == CONFIRM_RESPONSE => Confirmation::Confirmed,
            ResponseType::Other(_)
            | ResponseType::None
            | ResponseType::Reject
            | ResponseType::Accept
            | ResponseType::DeleteEvent
            | ResponseType::Ok
            | ResponseType::Cancel
            | ResponseType::Close
            | ResponseType::Yes
            | ResponseType::No
            | ResponseType::Apply
            | ResponseType::Help => Confirmation::Declined,
            _ => Confirmation::Declined,
        }
    }

    /// Shows the dialog over `parent` and calls `done` once with the answer. Must run on GTK's
    /// main thread: anywhere else (or without GTK) nothing is shown and `Err(Unavailable)`
    /// comes back at once.
    pub fn show(
        prompt: &ConfirmPrompt,
        parent: Option<&gtk::Window>,
        done: impl FnOnce(Confirmation) + 'static,
    ) -> Result<(), Confirmation> {
        if !gtk::is_initialized_main_thread() {
            return Err(Confirmation::Unavailable(DIALOG_FAILED.to_owned()));
        }
        let dialog = MessageDialog::new(
            parent,
            DialogFlags::MODAL | DialogFlags::DESTROY_WITH_PARENT,
            MessageType::Warning,
            ButtonsType::None,
            &prompt.title,
        );
        dialog.set_title(&prompt.title);
        // Plain text, never markup (the secondary text's markup switch stays off), so a chat
        // title or a path can't style or hide parts of the dialog.
        dialog.set_secondary_text(Some(&prompt.message));
        let cancel = dialog.add_button(CANCEL_LABEL, ResponseType::Cancel);
        let _confirm =
            dialog.add_button(&prompt.confirm_label, ResponseType::Other(CONFIRM_RESPONSE));
        dialog.set_default_response(ResponseType::Cancel);
        let done: Once = Rc::new(RefCell::new(Some(Box::new(done))));
        let on_answer = Rc::clone(&done);
        dialog.connect_response(move |d, response| {
            if let Some(f) = on_answer.borrow_mut().take() {
                f(answer_from_gtk(response));
            }
            // SAFETY: the dialog is ours and nothing uses it after this answer.
            unsafe { d.destroy() };
        });
        // Destroyed without an answer (its window closed): a no, never a yes.
        dialog.connect_destroy(move |_| {
            if let Some(f) = done.borrow_mut().take() {
                f(Confirmation::Declined);
            }
        });
        dialog.show_all();
        cancel.grab_focus();
        Ok(())
    }
}

/// The longest text from a chat title or a path put in a dialog (in characters).
pub const MAX_DIALOG_FIELD: usize = 260;

/// Let native dialogs wrap even a hostname or a path with no spaces.
pub fn wrap_dialog_field(value: &str) -> String {
    let mut out = String::new();
    for (i, c) in value.chars().enumerate() {
        if i != 0 && i.is_multiple_of(DIALOG_LINE) {
            out.push('\u{200b}');
        }
        out.push(c);
    }
    out
}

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

// Keep spaces and escape non-ASCII characters in the native command approval. This makes
// control and direction characters visible without shortening the approved arguments.
fn command_rule_text(value: serde_json::Value) -> String {
    let mut out = String::new();
    for c in value.to_string().chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            out.extend(c.escape_unicode());
        }
    }
    out
}

/// One value in full as a dialog writes it: in quotes, escaped, with places to wrap.
fn shown(value: &str) -> String {
    wrap_dialog_field(&command_rule_text(serde_json::json!(value)))
}

/// How many characters [`shown`] takes, without the wrap marks.
pub fn shown_chars(value: &str) -> usize {
    command_rule_text(serde_json::json!(value)).chars().count()
}

/// The characters [`wrap_dialog_field`] lets stand on one line.
const DIALOG_LINE: usize = 56;
/// The most lines a plug-in's paths, arguments and environment may take together. The dialog can't
/// scroll, so more could push the rest (and the buttons) off a small screen.
pub const MAX_SHOWN_LINES: usize = 24;

fn env_text(name: &str, value: &str) -> String {
    format!("{name}={}", shown(value))
}

/// The lines all of them take in the dialog, escapes counted (the program is named twice).
pub fn shown_lines(
    program: &str,
    script: Option<&str>,
    args: &[String],
    env: &std::collections::BTreeMap<String, String>,
) -> usize {
    [Some(program), Some(program), script]
        .into_iter()
        .flatten()
        .chain(args.iter().map(String::as_str))
        .map(shown_chars)
        .chain(env.iter().map(|(k, v)| k.len() + 1 + shown_chars(v)))
        .map(|chars| chars.div_ceil(DIALOG_LINE).max(1))
        .sum()
}

/// Every item on its own numbered line, so where one ends is never in doubt.
fn numbered(label: &str, none: &str, items: impl Iterator<Item = String>) -> String {
    let lines: Vec<String> = items
        .enumerate()
        .map(|(i, item)| format!("\n  {}. {item}", i + 1))
        .collect();
    if lines.is_empty() {
        format!("{label}: {none}")
    } else {
        format!("{label}:{}", lines.concat())
    }
}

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
                    "In chats using Coding, the model will be able to read the files in this folder, and change them as your edit approval allows (it asks before each change unless you chose otherwise):\n{}\n\nPrivate files, hidden files and links inside it are still never read or changed. {ONLY_IF_YOU}",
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
                        match scope {
                            Scope::Host(_) => "Site",
                            Scope::Folder(_) => "Folder",
                            Scope::Server(_) => "Plug-in",
                        },
                        &[scope.text().to_owned()]
                    )
                ),
                "Always allow".to_owned(),
            ),
            Self::CommandRule(rule, changed) => (
                "Save command approval?".into(),
                format!(
                    "Matching commands can start without asking. Extra arguments after the prefix are allowed. {}{}\n\nExecutable: {}\nArguments must start with: {}\nProject: {}\n\n{ONLY_IF_YOU}",
                    access().text(),
                    if *changed {
                        " A model on another computer may have changed files in this project since it was last checked here."
                    } else {
                        ""
                    },
                    command_rule_text(serde_json::json!(rule.executable)),
                    command_rule_text(serde_json::json!(rule.arg_prefix)),
                    command_rule_text(serde_json::json!(rule.project))
                ),
                "Save command approval".into(),
            ),
            Self::RemoteWorkspace {
                origin,
                capability,
                folders,
            } => {
                let execute = format!(
                    "The model can request programs on your PC, starting in these folders. It receives command output, which can contain file contents. {} Undo cannot reverse command effects. A command may change files, so after each one (except read-only Git), project trust and saved command approvals end for every project, in your workspace or not, and the next run here asks again.",
                    access().text()
                );
                let (label, details) = match capability {
                    Capability::Read => (
                        "Read files",
                        "The model can inspect these folders. File paths, names and contents from lookups are sent to this computer.",
                    ),
                    Capability::Write => (
                        "Change files",
                        "The model can create, edit, move or delete files in these folders on your PC. It receives paths and change results. The selected permission mode controls which edits ask first. Structured edits can be undone while the Undo copy is available. Your own tests and builds may later run what it changes, and one project can load another's files. So after any change it makes, project trust and saved command approvals end for every project, in your workspace or not, and the next run here asks again.",
                    ),
                    Capability::Execute => ("Run commands", execute.as_str()),
                    Capability::Network => unreachable!("network access is unavailable"),
                };
                let folders = folders
                    .iter()
                    .map(|f| wrap_dialog_field(&dialog_text(f)))
                    .collect::<Vec<_>>()
                    .join("\n");
                let http = if origin.starts_with("http://") {
                    "\n\nHTTP cannot prove which machine answers on the network."
                } else {
                    ""
                };
                (
                    format!("Let this computer {}?", label.to_ascii_lowercase()),
                    format!(
                        "Computer:\n{}\n\n{details}{http}\n\nWorkspace folders:\n{folders}",
                        wrap_dialog_field(origin)
                    ),
                    label.to_owned(),
                )
            }
            Self::RemoveRestrictions { rules } => (
                "Remove saved restrictions?".into(),
                format!(
                    "Removing these rules can let models act without asking.\n\n{}",
                    labelled("Rule", rules)
                ),
                "Remove restrictions".into(),
            ),
            Self::StopAsking => (
                "Stop asking before each lookup?".to_owned(),
                format!(
                    "In chats using Coding, the model will read files in your workspace folders without asking you first. Each lookup still shows on the reply. {ONLY_IF_YOU}"
                ),
                "Stop asking".to_owned(),
            ),
            Self::PermissionMode { chat, to } => (
                format!("Use {}?", to.label()),
                if *to == super::mode::Mode::Bypass {
                    let limits = access();
                    format!(
                        "Enable Bypass permissions for {}. Commands run without asking{} Bypass ends when Observatory restarts.",
                        if chat.is_some() {
                            "this chat"
                        } else {
                            "the next chat"
                        },
                        if limits == Access::default() {
                            " and can reach files outside your workspace and access the network."
                                .to_owned()
                        } else {
                            format!(". {}", limits.text())
                        }
                    )
                } else {
                    format!(
                        "{} can apply undoable changes without asking. Saved denies and the command safety floor still apply.",
                        to.label()
                    )
                },
                format!("Use {}", to.label()),
            ),
            Self::EditApproval { to } => (
                format!("{}?", to.label()),
                format!(
                    "In chats using Coding, file changes will be approved like this:\n  {}: {}\n\nMoving, deleting and replacing a whole file are still asked about every time, and every change can be undone from the reply. It stays until you change it in Settings › Developer. {ONLY_IF_YOU}",
                    to.label(),
                    to.summary()
                ),
                "Ask less".to_owned(),
            ),
            Self::AllowUnsignedOllama => (
                "Allow an unsigned Ollama?".to_owned(),
                format!(
                    "Local AI On will also start an ollama.exe that has no signature, so Observatory can't confirm it is Ollama's own program. Only do this if you built Ollama yourself.\n\nA program with a broken signature or one signed by someone else is still refused, and so is an unsigned Ollama installer. It stays until you turn it off in Settings › General › Local AI. {ONLY_IF_YOU}"
                ),
                "Allow unsigned Ollama".to_owned(),
            ),
            Self::McpEnable(launch) => {
                let changed = launch.program.was.is_some()
                    || launch.script.as_ref().is_some_and(|s| s.was.is_some());
                let mut parts = Vec::new();
                if changed {
                    parts.push(
                        "A file of this plug-in is not the one you confirmed before. If you did not update it, choose Cancel."
                            .to_owned(),
                    );
                }
                parts.push(format!(
                    "This runs {} as you. It can do anything you can do on this PC.",
                    shown(&launch.program.path)
                ));
                if launch.unsealed {
                    parts.push(
                        "Its stored settings were not confirmed here: they were copied or changed outside Observatory. Read everything below."
                            .to_owned(),
                    );
                }
                if let Some(why) = launch.unverified {
                    parts.push(format!("Unverified. {why}"));
                }
                parts.push(format!("Plug-in: {}", dialog_text(&launch.name)));
                parts.push(launch.program.lines("Program"));
                if let Some(script) = &launch.script {
                    parts.push(script.lines("Script"));
                }
                parts.push(crate::mcp::config::ONLY_THESE_FILES.to_owned());
                parts.push(numbered(
                    "Arguments",
                    "none",
                    launch.args.iter().map(|a| shown(a)),
                ));
                parts.push(numbered(
                    "Environment",
                    "nothing added",
                    launch.env.iter().map(|(k, v)| env_text(k, v)),
                ));
                parts.push(if launch.tools_on == 0 {
                    format!("Its tools stay off until you switch them on. {ONLY_IF_YOU}")
                } else {
                    format!(
                        "Tools you switched on before: {}, of which {} run without asking. A tool whose description changed is switched off. {ONLY_IF_YOU}",
                        launch.tools_on, launch.tools_allowed
                    )
                });
                (
                    if changed {
                        "Run this changed plug-in?".to_owned()
                    } else {
                        "Enable this plug-in?".to_owned()
                    },
                    parts.join("\n\n"),
                    "Enable plug-in".to_owned(),
                )
            }
            Self::McpToolAllow {
                name,
                tool,
                kind,
                description,
                fingerprint,
                ..
            } => (
                "Run this plug-in tool without asking?".to_owned(),
                format!(
                    "In chats where you switch this plug-in on, the model may use this tool without asking you first:\n  Plug-in: {}\n  Tool: {}\n  Treated as: {}\n  The plug-in's own words: {}\n  Definition (SHA-256): {}\n\nThis window may not show all the plug-in says about the tool. \"Show everything sent to the model\" in Library › Plug-ins does, with the same SHA-256. If the definition changes, the tool is switched off.\n\nThe plug-in runs as you, and Observatory can't limit what its tools do. {ONLY_IF_YOU}",
                    dialog_text(name),
                    shown(tool),
                    kind.label(),
                    if description.is_empty() {
                        "(none)".to_owned()
                    } else {
                        let mut words = description.clone();
                        crate::mcp::config::cut_text(&mut words, MAX_DIALOG_FIELD - 20);
                        wrap_dialog_field(&serde_json::json!(dialog_text(&words)).to_string())
                    },
                    wrap_dialog_field(fingerprint)
                ),
                "Don't ask for this tool".to_owned(),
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
    /// when every field is equal (folder paths compared without case on Windows, with their
    /// case on Linux: see `dev::policy::fold_case`).
    pub fn binding(&self) -> String {
        match self {
            Self::AddFolder { folder } => {
                format!("AddFolder({})", crate::dev::policy::fold_case(folder))
            }
            Self::AlwaysAllow {
                capability,
                tool,
                scope,
            } => format!(
                "AlwaysAllow({},{tool},{:?})",
                capability.id(),
                match scope {
                    Scope::Folder(p) => Scope::Folder(crate::dev::policy::fold_case(p)),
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
