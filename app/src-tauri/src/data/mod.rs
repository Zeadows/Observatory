//! Settings › Usage and Settings › Data: disk and per-model usage, "Open
//! folder" for Observatory's own folders, and (S3) the data manifest and migrations, backups,
//! restore, the trash and the folder picker.

pub mod backup;
pub mod bridge;
pub mod folders;
pub mod layout;
pub mod manifest;
pub mod picker;
/// M3: Undo records and workspace search vectors in Settings › Data.
pub mod recovery;
pub mod restore;
#[cfg(test)]
#[path = "s3_fixture_tests.rs"]
pub mod s3_fixture;
pub mod safety;
pub mod trash;
pub mod usage;
