//! S17: the Workflows box "Send to chat" adds text to a chat. Nothing is sent to a model: the
//! text waits in the chat for the next message.
//!
//! It is saved as a question that names the workflow and a reply holding the text, so the chat
//! reads normally. The reply records no request, so its machine is unknown and the rules for
//! chat history on another computer (`switch.rs`) apply to it.

use super::{ChatService, NOT_FOUND, check_chat_id, store_error};
use observatory_chats::{AssistantReply, Message, new_message_id, now_iso};

impl ChatService {
    /// Adds `text` to `chat`, or to a new chat named after the workflow. Returns the chat's id
    /// and title.
    pub fn add_from_workflow(
        &self,
        chat: Option<&str>,
        workflow: &str,
        text: &str,
    ) -> Result<(String, String), String> {
        let id = match chat {
            Some(id) => {
                check_chat_id(id)?;
                id.to_owned()
            }
            None => self.store.create("").map_err(store_error)?.id().to_owned(),
        };
        let _turn = self.claim(&id)?;
        let question = Message::user(&format!("From the workflow “{workflow}”"), Vec::new());
        let reply = Message::assistant(AssistantReply {
            id: new_message_id(),
            content: text.to_owned(),
            created_at: now_iso(),
            ..AssistantReply::default()
        });
        let saved = self
            .store
            .update(&id, |c| {
                if chat.is_none() {
                    c.set_title(workflow);
                }
                let messages = c.messages_mut();
                messages.push(question);
                messages.push(reply);
                true
            })
            .map_err(store_error)?
            .ok_or_else(|| NOT_FOUND.to_owned())?;
        Ok((id, saved.title().to_owned()))
    }
}
