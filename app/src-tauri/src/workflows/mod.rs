//! Workflows (Labs): a node graph built into Observatory. Design:
//! `docs/architecture/2026-12-24-workflows.md`.
//!
//! - `model.rs`: the document and its limits. `catalogue.rs`: every box as data. `graph.rs`:
//!   sockets, wires, loops and order.
//! - `run.rs`: the engine, on its own thread, one run at a time. `live.rs`: what the page sees of
//!   it. `boxes/`: what each box does.
//! - `review.rs`: what a workflow can do, and which computer its models are on.
//! - `store.rs`: files on disk. `files.rs`: reading and writing what I chose for a box.
//! - `service.rs`: what the page asks for; `bridge.rs`: the commands.
//!
//! Nothing runs or is loaded until the page asks.

pub mod boxes;
pub mod bridge;
pub mod catalogue;
pub mod files;
pub mod graph;
pub mod live;
pub mod model;
pub mod review;
pub mod run;
pub mod service;
pub mod store;
pub mod templates;
pub mod value;

#[cfg(test)]
mod tests;
