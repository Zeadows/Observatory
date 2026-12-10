//! Chat: the main conversation. The service (turns, tool loop, storage) is tested against a fake
//! Ollama; `bridge` wraps it in Tauri commands. The contract is
//! `docs/architecture/2026-12-09-phase2c-chat-contract.md`.

pub mod bridge;
/// S5: estimates, the truncation check and manual summaries.
pub mod context;
pub mod request_body;
pub mod request_record;
pub mod service;
pub mod tool_permissions;

#[cfg(test)]
mod storage_tests;
