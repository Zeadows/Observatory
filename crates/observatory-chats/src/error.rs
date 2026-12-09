//! Errors in plain words.

use std::fmt;
use std::io;
use std::path::PathBuf;

#[derive(Debug)]
pub enum ChatError {
    /// The id is not 24 lowercase hex characters. Nothing on disk was touched.
    InvalidId(String),
    /// The chat exists but has no message with this id (or no messages at all).
    MessageNotFound { chat_id: String, message_id: String },
    /// The chat file exists but is not a chat LOCAL could have written.
    Damaged { path: PathBuf, reason: String },
    /// The file was written by a newer version (see `local_v1`) and is never saved over here.
    /// `reason` is a whole sentence for the owner.
    ReadOnly { path: PathBuf, reason: String },
    /// S6a: saving would make the file larger than a chat can be read back
    /// ([`crate::MAX_CHAT_FILE_BYTES`]), so nothing was written. `versions`: the chat keeps
    /// versions of messages (they take room too).
    TooLarge {
        path: PathBuf,
        len: u64,
        versions: bool,
    },
    /// Reading or writing the disk failed.
    Io {
        action: &'static str,
        path: PathBuf,
        source: io::Error,
    },
}

impl ChatError {
    pub(crate) fn io(action: &'static str, path: impl Into<PathBuf>, source: io::Error) -> Self {
        Self::Io {
            action,
            path: path.into(),
            source,
        }
    }
}

impl fmt::Display for ChatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidId(id) => write!(f, "\"{id}\" is not a valid chat id"),
            Self::MessageNotFound {
                chat_id,
                message_id,
            } if message_id.is_empty() => write!(f, "Chat {chat_id} has no messages"),
            Self::MessageNotFound {
                chat_id,
                message_id,
            } => write!(f, "Chat {chat_id} has no message {message_id}"),
            Self::Damaged { path, reason } => write!(
                f,
                "The chat file {} is damaged and could not be read: {reason}",
                path.display()
            ),
            Self::ReadOnly { reason, .. } => f.write_str(reason),
            Self::TooLarge { len, versions, .. } => {
                let what = if *versions {
                    "This chat is too large to keep more versions"
                } else {
                    "This chat is too large to save more"
                };
                write!(
                    f,
                    "{what}: it would be {} MB, over the {} MB limit for one chat. Start a new chat to carry on. Nothing in this chat was changed.",
                    len.div_ceil(1024 * 1024),
                    crate::MAX_CHAT_FILE_BYTES / (1024 * 1024)
                )
            }
            Self::Io {
                action,
                path,
                source,
            } => write!(f, "Could not {action} {}: {source}", path.display()),
        }
    }
}

impl std::error::Error for ChatError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

pub type Result<T> = std::result::Result<T, ChatError>;
