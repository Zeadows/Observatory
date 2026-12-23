//! Known plug-ins the setup form can fill in. Data only: Observatory never downloads, installs
//! or starts anything from here. You install the program yourself, choose its file, and confirm
//! it like any other plug-in.
//!
//! Every entry was checked against the project's own repository on the date it gives.

use serde_json::{Value, json};

pub struct Preset {
    pub id: &'static str,
    /// The name the plug-in gets.
    pub name: &'static str,
    pub summary: &'static str,
    pub project: &'static str,
    pub source: &'static str,
    pub licence: &'static str,
    pub checked: &'static str,
    /// What you run yourself to install it.
    pub install: &'static str,
    /// The program file to choose afterwards.
    pub program: &'static str,
    /// The folder it is pointed at: its only argument.
    pub folder: &'static str,
}

/// The program `uv` installs is a launcher for code in uv's own folder, so the entry is marked
/// "Unverified" (`config::LAUNCHERS`). On Linux it is a `#!` script, which can't be a plug-in's
/// program, so nothing is suggested there.
///
/// Source: README.md, LICENSE and pyproject.toml of the repository (version 3.5.2): MIT,
/// `openzim-mcp <folder>` serves the `.zim` files in the folder over standard input and output.
pub const PRESETS: [Preset; 1] = [Preset {
    id: "offline-library",
    name: "Offline library",
    summary: "Searches and reads .zim files you have downloaded, such as Wikipedia, without going online.",
    project: "OpenZIM MCP",
    source: "https://github.com/cameronrye/openzim-mcp",
    licence: "MIT",
    checked: "2026-12-24",
    install: "uv tool install openzim-mcp",
    program: "openzim-mcp.exe",
    folder: "the folder with your .zim files",
}];

pub fn json() -> Value {
    PRESETS
        .iter()
        .filter(|_| cfg!(windows))
        .map(|p| {
            json!({
                "id": p.id,
                "name": p.name,
                "summary": p.summary,
                "project": p.project,
                "source": p.source,
                "licence": p.licence,
                "checked": p.checked,
                "install": p.install,
                "program": p.program,
                "folder": p.folder,
                "unverified": super::config::unverified_reason(p.program, None, [].into_iter()),
            })
        })
        .collect()
}
