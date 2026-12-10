//! The permission engine (review stage S2b; D3, D3a, D17): the single authority for every
//! tool execution.
//!
//! - [`model`]: capabilities (read, write, execute, network), scopes (a folder or a host),
//!   decisions (deny > ask > allow) and the four profiles (Chat Only, Chat + Web, Coding,
//!   Coding + Web; the web ones are unavailable until a web backend exists).
//! - [`engine`]: the decision for one call ([`engine::evaluate`], pure), made from the settings
//!   read right before the tool runs, and the session state (each chat's profile, "Allow for
//!   this chat" approvals, one-time raise tokens).
//! - [`rules`]: saved "Always for this folder" rules in `settings.json`.
//! - [`confirm`]: raising needs a native confirmation shown by Rust ([`confirm::Confirmer`]).
//! - [`grant`]: grants for future subagents, which can only narrow.
//! - [`service`] and [`bridge`]: the owner's commands.
//!
//! Models, prompts, skills, tool output, imported chats and web content never reach any of
//! this: they can't change a profile, a rule or a folder. Only the commands in [`bridge`]
//! (and `dev_folder_add`, `dev_folder_remove`, `settings_save`, `chat_lookup_answer`) change
//! permissions, and every change that widens them is confirmed natively first.
//!
//! Developer-mode visibility is separate: the folder bar, the chips and "Attach from folders"
//! are the owner's own view and actions (they grant the model nothing). Only
//! [`engine::evaluate`] lets a model's tool run.

pub mod bridge;
pub mod confirm;
pub mod engine;
pub mod grant;
pub mod mode;
pub mod model;
pub mod restore;
pub mod rules;
pub mod service;

#[cfg(test)]
mod tests;
