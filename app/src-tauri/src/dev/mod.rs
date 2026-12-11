//! Developer mode (2d-4): the path policy, the four read-only lookups, the folder settings and
//! file picker, and their commands. H2: the write tools (`edits`), their checkpoints and undo,
//! the line diff, and the only code here that changes the disk (`fsops`).

pub mod bridge;
pub mod checkpoints;
pub mod code_checks;
pub mod commands;
pub mod context;
pub mod diff;
pub mod edits;
pub mod effort;
pub mod fsops;
pub mod model_profiles;
pub mod policy;
pub mod service;
pub mod tools;
