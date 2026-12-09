//! S8b: signed updates (owner's decisions 2026-12-09) through Tauri's official
//! `tauri-plugin-updater`, called from Rust only: the webview gets no `updater:*` permission,
//! only the narrow `updates_*` commands in `bridge.rs`.
//!
//! **What is contacted, when, and what is sent.** This is Observatory's first internet
//! connection of its own. A check is one HTTPS `GET` of [`ENDPOINT`] on github.com (GitHub
//! answers with a redirect to its file server, `*.githubusercontent.com`, which serves the
//! file). The request carries the plugin's `User-Agent` (`tauri-plugin-updater/2.10.1`) and
//! `Accept: application/json`; the address has no placeholders, so Observatory's version, the
//! platform and the architecture are **not** sent (the plugin only fills them in when the
//! address asks for `{{current_version}}`, `{{target}}` or `{{arch}}`). Like any connection it
//! shows GitHub this PC's IP address. The answer (`latest.json`) names the newest version, its
//! notes and the installer's address and signature; Observatory compares versions on this PC.
//! A download is a second `GET`, of the installer named there (also on GitHub).
//!
//! **When.** `updates.mode` (Settings › General › Updates): `ask` (the default) checks once at
//! start-up, then shows the version and notes and asks before downloading; `download` checks
//! and downloads at start-up, then asks to restart; `off` never checks by itself (no request at
//! all; "Check for updates now" still checks once when pressed). Nothing is checked at start-up
//! until the owner has been told all this (`updates.disclosed`, set by the setup's disclosure or
//! the one-time notice).
//!
//! **Trust.** The installer must carry a minisign signature from the owner's update key
//! ([`PUBKEY`], also in `tauri.conf.json`); the plugin refuses anything else before it is run.
//! It runs in the NSIS installer's update mode (`/P /R /UPDATE`): no uninstaller runs, there is
//! no delete box, data and shortcuts are kept (RELEASING.md section 8).

pub mod bridge;
pub mod plugin;
pub mod service;

#[cfg(test)]
mod tests;

/// Where the update information comes from: the public releases-only repository.
pub const ENDPOINT: &str =
    "https://github.com/Zeadows/Observatory-releases/releases/latest/download/latest.json";

/// The host named in the disclosure (the request goes there first).
pub const HOST: &str = "github.com";

/// The owner's update public key (minisign, key ID FED2AEFFE05C5DF1). Public and safe to embed;
/// the private key never leaves the owner's USB.
pub const PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEZFRDJBRUZGRTA1QzVERjEKUldUeFhWemcvNjdTL25jR1VKWGlNdEk1Unl4Z1NuWWRkdXpoWkEzOTJKNGJkRHVrbUZvcUxvclQK";
