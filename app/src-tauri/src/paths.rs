//! Every path Observatory uses, resolved in one place (owner decision D13, review 07 R-G7).
//!
//! The data folder is decided once at start-up (`%APPDATA%\com.zead.observatory` from Tauri's
//! `app_data_dir`, or a temporary folder in the self-tests) and [`AppPaths::under`] derives
//! everything else from it. Services are given the path they need; nothing derives a path from
//! another store's folder. To move a folder later (D13 defers that), change it here.
//!
//! Two stores still build their own sub-path from the data folder inside crates this module
//! cannot change without touching their owners' code: `observatory-chats` (`ChatStore` →
//! `chats/`, `UploadStore` → `uploads/`, `SettingsStore` → `settings.json`) and `applog`
//! (`Logger::open` → `logs/`). The tests below pin them to the values here, so a change on
//! either side fails a test instead of splitting the layout.
//!
//! Settings that are paths (the Ollama models folder, the old import folder) live in
//! `settings.json` (see `settings/service.rs`, keys [`MODELS_FOLDER_KEY`] and
//! [`LOCAL_FOLDER_KEY`]), so backup and reset reach them. They used to live only in the
//! page's `localStorage`; the page moves an old value over once (`js/settings/migrate.js`).

use std::path::{Path, PathBuf};

/// The file the running app holds an exclusive OS lock on (see `lifecycle/lock.rs`). It stays
/// empty; deleting it while the app is closed is harmless.
pub const LOCK_FILE: &str = "observatory.lock";

/// S3: the data manifest's file name (store schema versions and the migrations applied).
pub const DATA_MANIFEST: &str = "observatory-data.json";

/// Example paths for validation errors for the old import folder setting.
#[cfg(windows)]
pub const LOCAL_FOLDER_EXAMPLE: &str = r"C:\Apps\data";
#[cfg(not(windows))]
pub const LOCAL_FOLDER_EXAMPLE: &str = "/home/me/data";

/// S9: the example models folder shown when a typed folder is not a full path.
#[cfg(windows)]
pub const MODELS_FOLDER_EXAMPLE: &str = r"D:\Ollama\models";
/// S9: the example models folder shown when a typed folder is not a full path.
#[cfg(not(windows))]
pub const MODELS_FOLDER_EXAMPLE: &str = "/home/you/ollama-models";

/// `settings.json` key (Observatory's own): the Ollama models folder the owner chose for
/// Settings › Usage. Empty or missing means Ollama's default ([`ollama_models_default`]).
pub const MODELS_FOLDER_KEY: &str = "modelsFolder";
/// `settings.json` key (Observatory's own): the folder the removed import used (Polish C).
/// Nothing reads that folder any more. The key stays so existing settings files keep the same
/// shape.
pub const LOCAL_FOLDER_KEY: &str = "localDataFolder";

/// Observatory's folders and files under one data folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppPaths {
    /// The data folder itself.
    pub data: PathBuf,
    /// One `<id>.json` per chat.
    pub chats: PathBuf,
    /// Attached files, in LOCAL's layout.
    pub uploads: PathBuf,
    /// The owner's skills (seeded with the starter skills on first start).
    pub skills: PathBuf,
    /// One JSON line per skill load, refusal or change, and its one older copy.
    pub skills_audit: PathBuf,
    pub skills_audit_old: PathBuf,
    /// LOCAL's settings file plus Observatory's own keys.
    pub settings: PathBuf,
    /// `observatory.log` and its two older files.
    pub logs: PathBuf,
    /// Chat exports ("Export chat…").
    pub exports: PathBuf,
    /// Held locked while the app runs, so a second process never writes the same data.
    pub lock_file: PathBuf,
    /// S3: the data manifest, one schema version per store (`data/manifest.rs`).
    pub manifest: PathBuf,
    /// S3: deleted chats kept for 30 days, one folder per chat (`data/trash.rs`).
    pub trash: PathBuf,
    /// S3: automatic backups taken before a migration or a restore (older ones also before an
    /// import, which was removed in Polish C).
    pub backups: PathBuf,
    /// S3: a restore waiting for the next start, and its working folders (`data/restore.rs`).
    pub restore: PathBuf,
    /// S8b: the one-click Ollama install's download (deleted after it ran or failed).
    pub downloads: PathBuf,
    /// H2: checkpoints of the files the model changed, so each change can be undone.
    pub checkpoints: PathBuf,
    /// D20: each plug-in's own working folder, by its id.
    pub plugins: PathBuf,
    /// D20: the key that seals confirmed plug-ins (`mcp/seal.rs`). Never backed up or exported.
    pub plugins_key: PathBuf,
    /// H5: rebuildable vectors for local workspace retrieval.
    pub workspace_embeddings: PathBuf,
    /// Linux: temporary files and caches of the commands the model runs. With the workspace
    /// folders, the only place on disk they may write (`dev/commands/sandbox.rs`).
    pub sandbox: PathBuf,
    /// S13: measurements from local model tests, keyed by model digest.
    pub model_tests: PathBuf,
    /// S16: knowledge collections, one folder each (`knowledge/store.rs`).
    pub knowledge: PathBuf,
    /// S17: workflows, one folder each, and what was chosen for them (`workflows/store.rs`).
    pub workflows: PathBuf,
    /// S17: what I agreed each workflow may do. Not state: a restored workflow asks again.
    pub workflow_reviews: PathBuf,
    /// H7: notes about each project and about me (`memory/store.rs`).
    pub memory: PathBuf,
}

impl AppPaths {
    /// The layout under `data`.
    pub fn under(data: impl Into<PathBuf>) -> Self {
        let data = data.into();
        Self {
            chats: data.join("chats"),
            uploads: data.join("uploads"),
            skills: data.join("skills"),
            skills_audit: data.join("skills-audit.jsonl"),
            skills_audit_old: data.join("skills-audit.old.jsonl"),
            settings: data.join("settings.json"),
            logs: data.join("logs"),
            exports: data.join("exports"),
            lock_file: data.join(LOCK_FILE),
            manifest: data.join(DATA_MANIFEST),
            trash: data.join("trash"),
            backups: data.join("backups"),
            restore: data.join("restore"),
            downloads: data.join("downloads"),
            checkpoints: data.join("checkpoints"),
            plugins: data.join("plugins"),
            plugins_key: data.join("plugins.key"),
            workspace_embeddings: data.join("workspace-embeddings"),
            sandbox: data.join("sandbox"),
            model_tests: data.join("model-tests.json"),
            knowledge: data.join("knowledge"),
            workflows: data.join("workflows"),
            workflow_reviews: data.join("workflow-reviews.json"),
            memory: data.join("memory"),
            data,
        }
    }
}

/// Where the log goes when `<data>/logs` cannot be used (it is a file, or the data folder
/// cannot be written): `Logger::open` on this base writes into `%TEMP%\Observatory\logs`.
pub fn fallback_log_base() -> PathBuf {
    std::env::temp_dir().join("Observatory")
}

/// Ollama's default models folder, `<home>\.ollama\models`. Observatory deliberately does not
/// read `OLLAMA_MODELS` (see `data/usage.rs`).
pub fn ollama_models_default(home: &Path) -> PathBuf {
    home.join(".ollama").join("models")
}

/// The self-tests' folders under their temporary root: the data folder and the WebView's
/// own profile (so neither the owner's data nor their cached page settings are touched).
pub fn selftest_data(root: &Path) -> PathBuf {
    root.join("data")
}

pub fn selftest_webview(root: &Path) -> PathBuf {
    root.join("webview")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;
    use observatory_chats::{ChatStore, SettingsStore, UploadStore};

    #[test]
    fn every_path_is_under_the_data_folder() {
        let root = if cfg!(windows) { r"C:\data" } else { "/data" };
        let p = AppPaths::under(root);
        for path in [
            &p.chats,
            &p.uploads,
            &p.skills,
            &p.skills_audit,
            &p.skills_audit_old,
            &p.settings,
            &p.logs,
            &p.exports,
            &p.lock_file,
            &p.manifest,
            &p.trash,
            &p.backups,
            &p.restore,
            &p.downloads,
            &p.workspace_embeddings,
            &p.sandbox,
            &p.plugins,
            &p.plugins_key,
            &p.model_tests,
            &p.knowledge,
            &p.workflows,
            &p.workflow_reviews,
            &p.memory,
        ] {
            assert_eq!(path.parent(), Some(p.data.as_path()), "{}", path.display());
        }
        assert_eq!(p.lock_file, Path::new(root).join("observatory.lock"));
    }

    /// The stores that still build their own sub-path agree with this module.
    #[test]
    fn the_stores_use_the_same_layout() {
        let dir = TempDir::new();
        let p = AppPaths::under(&dir.0);
        assert_eq!(ChatStore::open(&p.data).unwrap().dir(), p.chats);
        assert_eq!(UploadStore::new(&p.data).dir(), p.uploads);
        assert_eq!(SettingsStore::open(&p.data).unwrap().file(), p.settings);
        assert_eq!(crate::applog::Logger::open(&p.data).unwrap().dir(), p.logs);
        let fallback = crate::applog::Logger::open(&TempDir::new().0).unwrap();
        assert!(fallback.dir().ends_with("logs"));
        let _ = std::fs::remove_dir_all(&dir.0);
    }

    /// No production source builds an Observatory sub-path itself (review 07 R-G7). Test code
    /// (after `#[cfg(test)]` and in `*tests.rs` files) may.
    ///
    /// It is a line scanner, so it has limits. It flags a line that both builds a path
    /// (`.join(`, `.push(`, `format!(`, `Path::new(`, `PathBuf::from(`) and names a known folder
    /// (`"chats"`, or `\chats` / `/chats` inside a string). It misses a name held in a constant
    /// or variable defined elsewhere, and a call split over several lines with the name on a
    /// line of its own, so new path code still needs a look in review.
    #[test]
    fn no_other_module_builds_observatory_paths() {
        let names = [
            "\"chats\"",
            "\"uploads\"",
            "\"skills\"",
            "\"logs\"",
            "\"exports\"",
            "\"settings.json\"",
            "\"skills-audit",
            "\"webview\"",
            "observatory.lock",
            "observatory-data.json",
            "\"trash\"",
            "\"backups\"",
            "\"restore\"",
            "\"downloads\"",
            "\"knowledge\"",
            "\"workflows\"",
            "\"workflow-reviews.json\"",
            "\"memory\"",
        ];
        let folders = [
            "chats",
            "uploads",
            "skills",
            "logs",
            "exports",
            "settings.json",
        ];
        let builders = [
            ".join(",
            ".push(",
            "format!(",
            "Path::new(",
            "PathBuf::from(",
        ];
        // `applog/mod.rs` keeps its own `join("logs")` (pinned by the test above).
        // Matched by the path under `src/`, so another `mod.rs` is still scanned.
        let allowed = ["paths.rs", "applog/mod.rs"];
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let src = root.clone();
        let mut found = Vec::new();
        let mut stack = vec![root];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                let under_src = path
                    .strip_prefix(&src)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                if !name.ends_with(".rs")
                    || name.ends_with("tests.rs")
                    || allowed.contains(&under_src.as_str())
                {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                let production = text.split("#[cfg(test)]").next().unwrap_or_default();
                for (n, line) in production.lines().enumerate() {
                    let code = line.split("//").next().unwrap_or_default();
                    let builds = builders.iter().any(|b| code.contains(b));
                    let names_a_folder = names.iter().any(|w| code.contains(w))
                        || folders.iter().any(|f| {
                            code.contains(&format!("\\\\{f}")) || code.contains(&format!("/{f}"))
                        });
                    if builds && names_a_folder {
                        found.push(format!("{}:{}: {}", path.display(), n + 1, line.trim()));
                    }
                }
            }
        }
        assert!(
            found.is_empty(),
            "paths built outside paths.rs:\n{}",
            found.join("\n")
        );
    }
}
