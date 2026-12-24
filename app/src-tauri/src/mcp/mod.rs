//! Plug-ins: local tool servers that speak MCP (the Model Context Protocol) over their standard
//! input and output (D20, `docs/architecture/2026-12-09-d20-mcp-design.md`).
//!
//! **What a plug-in is.** An ordinary program that runs as you, with everything your account can
//! do. Nothing here is a sandbox, and no text in the app may say or suggest that it is. What
//! this module does give: you name every program yourself, a native confirmation shows exactly
//! what will run, the file is checked by hash before every start, the program ends with its
//! whole process tree, and every tool call goes through the permission engine.
//!
//! - [`config`]: what is stored (`mcpServers` in `settings.json`), checked every time it is read;
//! - [`seal`]: proof that a stored entry was confirmed here, so a copied file enables nothing;
//! - [`launch`]: the checks before every start and the start itself, never through a shell;
//! - [`client`]: a small hand-written client for one protocol version ([`client::PROTOCOL`]);
//! - [`manager`]: running plug-ins (started when needed, stopped when idle, on error, at exit);
//! - [`offer`]: which tools a reply is offered, and how the model sees them;
//! - [`service`] and [`bridge`]: my own commands, the only way to add, change or enable one;
//! - [`presets`]: known plug-ins the setup form can fill in (nothing is downloaded or started).
//!
//! A model, a skill, a tool's output, an import or a restored backup can never add or enable a
//! plug-in. There is no discovery, no other app's configuration is read, and there are no
//! remote servers.

pub mod bridge;
pub mod client;
pub mod config;
pub mod launch;
pub mod manager;
pub mod offer;
pub mod presets;
pub mod seal;
pub mod service;

#[cfg(test)]
pub(crate) mod tests;
