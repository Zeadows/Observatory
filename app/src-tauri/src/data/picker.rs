//! Choosing a folder for a backup, a restore or an export (S3, owner decisions D3 and D13).
//!
//! The page never sends a path for these. The command asks a [`FolderPicker`] in Rust: in the
//! app that is [`NativePicker`], the system folder dialog from the official
//! `tauri-plugin-dialog`, used from Rust only (the webview has no dialog or fs permission, and
//! `tauri-plugin-fs` is not registered). Tests pass a picker that returns set paths.
//!
//! Whatever the picker returns then goes through [`check_chosen`], the one rule for every
//! chosen folder: a full path on a local drive (not a UNC share, a device path or a mapped
//! network drive), no link or junction anywhere along it, an existing folder (a backup or an
//! export may also name one that can be created), and not inside Observatory's data folder,
//! except the exports folder for exports and the automatic backups folder for a restore.
//!
//! A folder that passed is remembered for the session in [`ChosenFolders`], so "Open folder"
//! can show it (`open_folder` accepts only folders the app itself reported).

use crate::win_fs::{is_link, is_network_drive};
#[cfg(windows)]
use std::path::Prefix;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// What the folder is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Backup,
    Restore,
    Export,
    /// S16: files or a folder for a knowledge collection. They are only read, and checked by
    /// the workspace lookups' own rules (`knowledge::index::new_source`), not `check_chosen`.
    Knowledge,
}

impl Purpose {
    fn title(self) -> &'static str {
        match self {
            Self::Backup => "Choose where to save the backup",
            Self::Restore => "Choose the backup folder to restore (Observatory-backup-…)",
            Self::Export => "Choose where to save the export",
            Self::Knowledge => "Choose a folder to add",
        }
    }
}

/// Asks the owner for a folder. `None` when they cancelled.
pub trait FolderPicker: Send + Sync {
    fn pick(&self, purpose: Purpose, title: &str, start: Option<&Path>) -> Option<PathBuf>;

    /// S12b: asks for one file to open (a theme or profile to import), showing files with one
    /// of `extensions`. `None` when cancelled; a picker that can't show one always cancels.
    /// The caller checks the file (`settings::appearance::read_chosen_file`).
    fn pick_file(
        &self,
        _title: &str,
        _extensions: &[&str],
        _start: Option<&Path>,
    ) -> Option<PathBuf> {
        None
    }

    /// D20: asks for a plug-in's program (`exe_only`: Windows programs) or its script (any
    /// file). The caller checks the file (`mcp::launch::check_file`).
    fn pick_program(&self, title: &str, _exe_only: bool) -> Option<PathBuf> {
        self.pick_file(title, &[], None)
    }

    /// S16: asks for one or more files of any kind. Empty when cancelled.
    fn pick_files(&self, _title: &str) -> Vec<PathBuf> {
        Vec::new()
    }

    /// S17: asks where to save a file, with `name` filled in. `None` when cancelled. The caller
    /// checks the path (`workflows::files::check_target`).
    fn pick_save(&self, _title: &str, _name: &str) -> Option<PathBuf> {
        None
    }
}

/// The system folder dialog (tauri-plugin-dialog, Rust side only), over the main window.
/// NOT TESTED automatically: it needs a real window.
pub struct NativePicker<R: tauri::Runtime> {
    app: tauri::AppHandle<R>,
}

impl<R: tauri::Runtime> NativePicker<R> {
    pub fn new(app: tauri::AppHandle<R>) -> Self {
        Self { app }
    }
}

impl<R: tauri::Runtime> FolderPicker for NativePicker<R> {
    fn pick(&self, _purpose: Purpose, title: &str, start: Option<&Path>) -> Option<PathBuf> {
        use tauri::Manager;
        use tauri_plugin_dialog::DialogExt;
        let mut dialog = self.app.dialog().file().set_title(title);
        if let Some(dir) = start.filter(|d| d.is_dir()) {
            dialog = dialog.set_directory(dir);
        }
        if let Some(window) = self.app.get_webview_window("main") {
            dialog = dialog.set_parent(&window);
        }
        // Commands run on a blocking thread (bridge_util), never the main one.
        dialog.blocking_pick_folder()?.into_path().ok()
    }

    fn pick_file(&self, title: &str, extensions: &[&str], start: Option<&Path>) -> Option<PathBuf> {
        use tauri::Manager;
        use tauri_plugin_dialog::DialogExt;
        let mut dialog = self
            .app
            .dialog()
            .file()
            .set_title(title)
            .add_filter("Observatory files", extensions);
        if let Some(dir) = start.filter(|d| d.is_dir()) {
            dialog = dialog.set_directory(dir);
        }
        if let Some(window) = self.app.get_webview_window("main") {
            dialog = dialog.set_parent(&window);
        }
        dialog.blocking_pick_file()?.into_path().ok()
    }

    fn pick_program(&self, title: &str, exe_only: bool) -> Option<PathBuf> {
        use tauri::Manager;
        use tauri_plugin_dialog::DialogExt;
        let mut dialog = self.app.dialog().file().set_title(title);
        if exe_only {
            dialog = dialog.add_filter("Programs", &["exe"]);
        }
        if let Some(window) = self.app.get_webview_window("main") {
            dialog = dialog.set_parent(&window);
        }
        dialog.blocking_pick_file()?.into_path().ok()
    }

    fn pick_files(&self, title: &str) -> Vec<PathBuf> {
        use tauri::Manager;
        use tauri_plugin_dialog::DialogExt;
        let mut dialog = self.app.dialog().file().set_title(title);
        if let Some(window) = self.app.get_webview_window("main") {
            dialog = dialog.set_parent(&window);
        }
        dialog
            .blocking_pick_files()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|f| f.into_path().ok())
            .collect()
    }

    fn pick_save(&self, title: &str, name: &str) -> Option<PathBuf> {
        use tauri::Manager;
        use tauri_plugin_dialog::DialogExt;
        let mut dialog = self
            .app
            .dialog()
            .file()
            .set_title(title)
            .set_file_name(name);
        if let Some(window) = self.app.get_webview_window("main") {
            dialog = dialog.set_parent(&window);
        }
        dialog.blocking_save_file()?.into_path().ok()
    }
}

/// A picker that is always cancelled (tests, and where no window can show a dialog).
pub struct NoPicker;

impl FolderPicker for NoPicker {
    fn pick(&self, _purpose: Purpose, _title: &str, _start: Option<&Path>) -> Option<PathBuf> {
        None
    }
}

/// Returns set answers in turn (tests): `None` is a cancelled dialog.
#[cfg(test)]
pub struct FixedPicker(pub Mutex<std::collections::VecDeque<Option<PathBuf>>>);

#[cfg(test)]
impl FixedPicker {
    pub fn new(answers: impl IntoIterator<Item = Option<PathBuf>>) -> Self {
        Self(Mutex::new(answers.into_iter().collect()))
    }
}

#[cfg(test)]
impl FolderPicker for FixedPicker {
    fn pick(&self, _purpose: Purpose, _title: &str, _start: Option<&Path>) -> Option<PathBuf> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front()
            .flatten()
    }

    fn pick_file(
        &self,
        _title: &str,
        _extensions: &[&str],
        _start: Option<&Path>,
    ) -> Option<PathBuf> {
        self.pick(Purpose::Restore, "", None)
    }

    fn pick_files(&self, _title: &str) -> Vec<PathBuf> {
        self.pick(Purpose::Knowledge, "", None)
            .into_iter()
            .collect()
    }

    fn pick_save(&self, _title: &str, _name: &str) -> Option<PathBuf> {
        self.pick(Purpose::Export, "", None)
    }
}

/// The title the dialog shows for `purpose`.
pub fn title_for(purpose: Purpose) -> &'static str {
    purpose.title()
}

/// Folders chosen this session (for "Open folder").
#[derive(Debug, Default)]
pub struct ChosenFolders(Mutex<Vec<PathBuf>>);

impl ChosenFolders {
    pub fn add(&self, path: &Path) {
        let mut list = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if !list.iter().any(|p| p == path) {
            list.push(path.to_path_buf());
        }
    }

    pub fn all(&self) -> Vec<PathBuf> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// The longest folder path accepted.
const MAX_CHARS: usize = 1000;

fn canonical_or_self(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

/// Checks a chosen folder for `purpose` (see the module notes). `data` is Observatory's data
/// folder, `exports` and `backups` its exports and automatic backups folders. Returns the folder.
pub fn check_chosen(
    path: &Path,
    purpose: Purpose,
    data: &Path,
    exports: &Path,
    backups: &Path,
) -> Result<PathBuf, String> {
    let text = path.as_os_str().to_string_lossy();
    if text.chars().count() > MAX_CHARS || text.contains('\0') {
        return Err("That folder path is not valid.".to_owned());
    }
    let mut components = path.components();
    // Windows: a drive letter. Linux (S9): a full path from `/` (network file systems are
    // refused below by their type).
    #[cfg(windows)]
    let local = match components.next() {
        Some(Component::Prefix(p)) => matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)),
        _ => false,
    };
    #[cfg(not(windows))]
    let local = matches!(components.next(), Some(Component::RootDir));
    if !local || !path.is_absolute() {
        return Err(if cfg!(windows) {
            "Choose a folder on a drive of this PC (such as D:\\Backups), not a network share."
        } else {
            "Choose a folder on this computer (a full path such as /home/you/Backups), not a network share."
        }
        .to_owned());
    }
    if components.any(|c| matches!(c, Component::ParentDir | Component::CurDir)) {
        return Err("That folder path is not valid.".to_owned());
    }
    if is_network_drive(path) {
        return Err(
            "That folder is on a network drive. Choose a folder on a drive of this PC.".to_owned(),
        );
    }
    // No link or junction anywhere along the path (each part that exists is checked).
    let mut nearest = None;
    for ancestor in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        match std::fs::symlink_metadata(ancestor) {
            Ok(m) if is_link(&m) && ancestor.parent().is_some() => {
                return Err(format!(
                    "{} is a link or junction. Choose the real folder instead.",
                    ancestor.display()
                ));
            }
            Ok(m) => {
                if !m.is_dir() {
                    return Err(format!("{} is a file, not a folder.", ancestor.display()));
                }
                nearest = Some(ancestor.to_path_buf());
            }
            Err(_) => break,
        }
    }
    let exists = nearest.as_deref() == Some(path);
    if purpose == Purpose::Restore && !exists {
        return Err("That folder does not exist.".to_owned());
    }
    let Some(nearest) = nearest else {
        return Err("That drive does not exist.".to_owned());
    };
    // Inside the data folder? (Compared on real paths, by component.)
    let real =
        canonical_or_self(&nearest).join(path.strip_prefix(&nearest).unwrap_or(Path::new("")));
    let inside = |root: &Path| real.starts_with(canonical_or_self(root));
    if inside(data) {
        let allowed = match purpose {
            Purpose::Export => inside(exports),
            Purpose::Restore => inside(backups) && !same(&real, backups),
            Purpose::Backup | Purpose::Knowledge => false,
        };
        if !allowed {
            return Err(match purpose {
                Purpose::Backup => "That folder is inside Observatory's own data folder. Choose a folder elsewhere, ideally on another drive.",
                Purpose::Restore => "That folder is inside Observatory's own data folder. Choose a backup folder (Observatory-backup-…) or one of the automatic backups.",
                Purpose::Knowledge => "That folder is inside Observatory's own data folder. Choose a folder elsewhere.",
                Purpose::Export => "That folder is inside Observatory's own data folder. Choose the exports folder or a folder elsewhere.",
            }
            .to_owned());
        }
    }
    Ok(path.to_path_buf())
}

fn same(a: &Path, b: &Path) -> bool {
    canonical_or_self(a) == canonical_or_self(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;
    use std::fs;

    fn setup() -> (TempDir, PathBuf, PathBuf, PathBuf) {
        let tmp = TempDir::new();
        let data = tmp.0.join("data");
        for d in [
            "data/exports",
            "data/backups/pre-import-1",
            "data/chats",
            "elsewhere",
        ] {
            fs::create_dir_all(tmp.0.join(d)).unwrap();
        }
        let exports = data.join("exports");
        let backups = data.join("backups");
        (tmp, data, exports, backups)
    }

    #[test]
    fn local_folders_outside_the_data_folder_are_accepted() {
        let (tmp, data, exports, backups) = setup();
        let ok = |p: &Path, purpose| check_chosen(p, purpose, &data, &exports, &backups);
        assert!(ok(&tmp.0.join("elsewhere"), Purpose::Backup).is_ok());
        assert!(
            ok(&tmp.0.join("elsewhere/new/deeper"), Purpose::Backup).is_ok(),
            "creatable"
        );
        assert!(ok(&tmp.0.join("elsewhere"), Purpose::Restore).is_ok());
        assert!(
            ok(&exports, Purpose::Export).is_ok(),
            "the default export folder"
        );
        assert!(
            ok(&backups.join("pre-import-1"), Purpose::Restore).is_ok(),
            "an automatic backup"
        );
    }

    #[test]
    fn network_relative_missing_and_data_folders_are_refused() {
        let (tmp, data, exports, backups) = setup();
        let bad = |p: &str, purpose| check_chosen(Path::new(p), purpose, &data, &exports, &backups);
        for p in [
            r"\\server\share\x",
            r"\\?\UNC\server\share",
            r"\\.\pipe\x",
            "relative\\x",
            r"C:x",
        ] {
            assert!(bad(p, Purpose::Backup).is_err(), "{p}");
        }
        let check = |p: &Path, purpose| check_chosen(p, purpose, &data, &exports, &backups);
        assert!(check(&tmp.0.join("missing"), Purpose::Restore).is_err());
        assert!(check(&data, Purpose::Backup).is_err());
        assert!(check(&data.join("chats"), Purpose::Backup).is_err());
        assert!(check(&data.join("chats"), Purpose::Export).is_err());
        assert!(check(&data.join("chats"), Purpose::Restore).is_err());
        assert!(
            check(&backups, Purpose::Restore).is_err(),
            "the folder of backups itself"
        );
        assert!(
            check(
                &tmp.0.join("elsewhere").join("..").join("data"),
                Purpose::Backup
            )
            .is_err()
        );
        fs::write(tmp.0.join("afile"), "x").unwrap();
        assert!(check(&tmp.0.join("afile"), Purpose::Backup).is_err());
        assert!(check(&tmp.0.join("afile/below"), Purpose::Backup).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn a_junction_on_the_way_is_refused() {
        let (tmp, data, exports, backups) = setup();
        let link = tmp.0.join("link");
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(tmp.0.join("elsewhere"))
            .output()
            .unwrap();
        assert!(made.status.success(), "mklink /J failed");
        for p in [link.clone(), link.join("below")] {
            let got = check_chosen(&p, Purpose::Backup, &data, &exports, &backups);
            assert!(
                got.unwrap_err().contains("link or junction"),
                "{}",
                p.display()
            );
        }
    }

    /// S9: on Linux a symlink on the way is refused the same way, and only full paths count.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_symlink_on_the_way_is_refused_on_linux() {
        let (tmp, data, exports, backups) = setup();
        let link = tmp.0.join("link");
        std::os::unix::fs::symlink(tmp.0.join("elsewhere"), &link).unwrap();
        for p in [link.clone(), link.join("below")] {
            let got = check_chosen(&p, Purpose::Backup, &data, &exports, &backups);
            assert!(
                got.unwrap_err().contains("link or junction"),
                "{}",
                p.display()
            );
        }
        let relative = check_chosen(
            Path::new("Backups/x"),
            Purpose::Backup,
            &data,
            &exports,
            &backups,
        );
        assert!(relative.unwrap_err().contains("/home/you/Backups"));
    }
}
