//! Diagnostics: the page's error reports and app info, the headless self-tests and the fake
//! Ollama they (and the service tests) use.

pub mod bridge;
pub mod fake_ollama;
pub mod selftest;
pub mod selftest_context;
pub mod selftest_history;
pub mod selftest_preview;
