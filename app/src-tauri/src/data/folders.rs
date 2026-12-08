//! "Open folder" on the Settings page (`open_folder`): shows one of Observatory's own folders in
//! Explorer, so the log and every file the app writes are one click away (VISION principle 9).
//!
//! Only folders the app itself reported can be opened: Observatory's data folder (chats,
//! uploads, settings, skills), its log folder, and the models folder the Usage tab measured
//! (Ollama's default, or the one the owner typed there). Nothing from a model's reply ever
//! reaches this command. The requested path is canonicalised (which resolves `..`, links and
//! junctions) and must be an existing folder inside a canonicalised allowed root; the check is
//! by path components, so `C:\data2` is not inside `C:\data`.
//!
//! Explorer is started the same way as for links (`external.rs`): the Windows folder's own
//! `explorer.exe`, no shell, the folder as its one argument. Explorer reads commas as
//! separators, so a path with a comma is refused (Copy path still works).

use std::path::{Path, PathBuf};

/// The longest folder path accepted from the page.
pub const MAX_PATH_CHARS: usize = 1000;

const NOT_ALLOWED: &str = "Only Observatory's own folders and the models folder can be opened";

/// Checks a folder the page asked to open against `roots`. Returns the canonical folder.
pub fn allowed_folder(requested: &str, roots: &[PathBuf]) -> Result<PathBuf, String> {
    let text = requested.trim();
    if text.is_empty() {
        return Err("No folder was given".to_owned());
    }
    if text.chars().count() > MAX_PATH_CHARS || text.contains('\0') {
        return Err("That folder path is not valid".to_owned());
    }
    if text.contains(',') {
        return Err(
            "Explorer can't open a path with a comma in it. Use Copy path instead.".to_owned(),
        );
    }
    let path = Path::new(text);
    if !path.is_absolute() {
        return Err(NOT_ALLOWED.to_owned());
    }
    let canonical = path
        .canonicalize()
        .map_err(|_| "That folder doesn't exist (yet)".to_owned())?;
    if !canonical.is_dir() {
        return Err("That is not a folder".to_owned());
    }
    let inside = roots
        .iter()
        .filter_map(|root| root.canonicalize().ok())
        .any(|root| canonical.starts_with(&root));
    if inside {
        Ok(canonical)
    } else {
        Err(NOT_ALLOWED.to_owned())
    }
}

/// The path as Explorer expects it: without the `\\?\` prefix `canonicalize` adds on Windows.
pub fn explorer_path(canonical: &Path) -> String {
    let text = canonical.display().to_string();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        text
    }
}

/// Opens an allowed folder in Explorer. Returns once Explorer has been asked.
pub fn open_folder(requested: &str, roots: &[PathBuf]) -> Result<(), String> {
    let folder = allowed_folder(requested, roots)?;
    crate::external::launch_explorer(&explorer_path(&folder))
        .map_err(|e| format!("Could not open the folder: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;
    use std::fs;

    fn setup() -> (TempDir, PathBuf, PathBuf) {
        let tmp = TempDir::new();
        let data = tmp.0.join("data");
        let models = tmp.0.join("models");
        fs::create_dir_all(data.join("chats")).unwrap();
        fs::create_dir_all(data.join("logs")).unwrap();
        fs::create_dir_all(&models).unwrap();
        fs::create_dir_all(tmp.0.join("data2")).unwrap();
        fs::create_dir_all(tmp.0.join("elsewhere")).unwrap();
        fs::write(data.join("settings.json"), "{}").unwrap();
        (tmp, data, models)
    }

    #[test]
    fn folders_inside_a_root_are_allowed() {
        let (_tmp, data, models) = setup();
        let roots = [data.clone(), models.clone()];
        for ok in [
            data.clone(),
            data.join("chats"),
            data.join("logs"),
            models.clone(),
        ] {
            let got = allowed_folder(&ok.display().to_string(), &roots).unwrap();
            assert_eq!(got, ok.canonicalize().unwrap(), "{}", ok.display());
        }
        // Surrounding spaces are trimmed.
        let padded = format!("  {}  ", data.join("chats").display());
        assert!(allowed_folder(&padded, &roots).is_ok());
    }

    #[test]
    fn folders_outside_every_root_are_refused() {
        let (tmp, data, models) = setup();
        let roots = [data.clone(), models];
        for bad in [
            tmp.0.clone(),
            tmp.0.join("elsewhere"),
            // A sibling whose name starts with the root's name is not inside it.
            tmp.0.join("data2"),
            // `..` is resolved before the check.
            data.join("chats").join("..").join("..").join("elsewhere"),
            std::env::temp_dir(),
        ] {
            assert_eq!(
                allowed_folder(&bad.display().to_string(), &roots),
                Err(NOT_ALLOWED.to_owned()),
                "{}",
                bad.display()
            );
        }
    }

    #[test]
    fn files_missing_folders_and_odd_input_are_refused() {
        let (_tmp, data, _models) = setup();
        let roots = [data.clone()];
        let file = data.join("settings.json").display().to_string();
        assert_eq!(
            allowed_folder(&file, &roots),
            Err("That is not a folder".to_owned())
        );
        let missing = data.join("uploads").display().to_string();
        assert_eq!(
            allowed_folder(&missing, &roots),
            Err("That folder doesn't exist (yet)".to_owned())
        );
        assert!(allowed_folder("", &roots).is_err());
        assert!(allowed_folder("   ", &roots).is_err());
        assert_eq!(
            allowed_folder("chats", &roots),
            Err(NOT_ALLOWED.to_owned()),
            "relative paths are refused"
        );
        assert!(allowed_folder(&format!("{}\0x", data.display()), &roots).is_err());
        assert!(allowed_folder(&format!("{},x", data.display()), &roots).is_err());
        let long = format!("{}{}", data.display(), "a".repeat(MAX_PATH_CHARS));
        assert!(allowed_folder(&long, &roots).is_err());
    }

    #[test]
    fn missing_roots_allow_nothing() {
        let (tmp, data, _models) = setup();
        let roots = [tmp.0.join("not-there")];
        assert_eq!(
            allowed_folder(&data.display().to_string(), &roots),
            Err(NOT_ALLOWED.to_owned())
        );
        assert_eq!(
            allowed_folder(&data.display().to_string(), &[]),
            Err(NOT_ALLOWED.to_owned())
        );
    }

    #[test]
    fn explorer_gets_a_plain_path() {
        assert_eq!(explorer_path(Path::new(r"\\?\C:\Users\x")), r"C:\Users\x");
        assert_eq!(
            explorer_path(Path::new(r"\\?\UNC\server\share\x")),
            r"\\server\share\x"
        );
        assert_eq!(explorer_path(Path::new(r"C:\plain")), r"C:\plain");
    }
}
