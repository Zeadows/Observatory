//! S16: knowledge collections. Files and folders I put in a named collection (Library ›
//! Knowledge) that a chat may search. See
//! `docs/architecture/2026-12-24-knowledge-collections.md`.
//!
//! - [`store`]: `<data>/knowledge/<collection id>/`, atomic, versioned, damaged files kept.
//! - [`passages`]: a document's text cut at headings, pages and paragraphs.
//! - [`index`]: reading the sources, embedding through local Ollama, one job at a time.
//! - [`search`]: the passages for one question.
//! - [`service`] and [`bridge`]: what the page can ask for.
//!
//! Everything stays on this PC: embeddings go through the loopback client only, and a chat whose
//! model runs on another computer is refused before anything is read.

pub mod bridge;
pub mod index;
pub mod limits;
pub mod passages;
pub mod search;
pub mod service;
pub mod store;
#[cfg(test)]
mod tests;

pub use service::KnowledgeService;
