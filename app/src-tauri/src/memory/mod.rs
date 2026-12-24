//! H7: project memory. Short notes about a project, or about me, that I wrote or approved and
//! that go with a message when they fit it. Everything stays on this PC. The design is in
//! `docs/architecture/2026-12-24-project-memory.md`.

pub mod bridge;
pub mod select;
pub mod service;
pub mod settings;
pub mod store;
#[cfg(test)]
mod tests;
pub mod text;

pub use service::MemoryService;
pub use store::Scope;
