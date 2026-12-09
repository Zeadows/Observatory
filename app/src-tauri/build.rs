//! Declares the app's own commands so each must be granted explicitly in
//! `capabilities/default.json` (Tauri denies any command not granted there), and stages the
//! page for embedding (see `stage_ui`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::{env, fs, io};

const COMMANDS: &[&str] = &[
    // S1b: start-up faults, asked first by the page
    "startup_status",
    "telemetry_snapshot",
    "telemetry_history",
    "selftest_report",
    "selftest_mode",
    "app_info",
    "log_ui_error",
    "chat_models",
    "chats_list",
    "chat_get",
    "chat_create",
    "chat_rename",
    "chat_delete",
    "chat_send",
    "chat_edit",
    "chat_regenerate",
    "chat_stop",
    // Pin, export, delete all, "Copy request (JSON)", "Ask before each lookup"
    "chat_pin",
    "chat_export",
    "chats_delete_all",
    "chat_request_body",
    "chat_lookup_answer",
    // S1a: damaged chat files listed and moved aside (Settings › Data)
    "chats_damaged",
    "chat_move_aside",
    "settings_get",
    "settings_save",
    "settings_save_model",
    "models_details",
    "models_loaded",
    "models_unload",
    "open_external",
    "upload_add",
    "upload_text",
    "upload_image",
    "upload_delete",
    "side_chat_send",
    "side_chat_stop",
    "preview_create",
    "usage_get",
    "import_default_path",
    "import_preview",
    "import_run",
    "open_folder",
    // 2d-3/4: skills and Developer mode
    "skills_list",
    "skills_audit",
    "skills_switch",
    "skills_save",
    "skills_delete",
    "skills_core",
    "dev_folder_add",
    "dev_folder_remove",
    "dev_browse",
    "dev_attach",
    "dev_pdf_bytes",
];

/// Copies the page (`app/ui`) into `gen/ui`, leaving out `app/ui/tests`, so the tests and their
/// fixtures are not embedded in the app. `tauri.conf.json`'s `frontendDist` points at `gen/ui`.
/// A plain copy, not a bundler: the files are embedded exactly as written. Files are only
/// rewritten when their content changed, with the source's modification time, so the copy
/// never makes Cargo think something changed again.
fn stage_ui() {
    let manifest_dir =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let source = manifest_dir.join("../ui");
    let staged = manifest_dir.join("gen/ui");
    // A directory here is scanned recursively by Cargo (including tests/, which used to be
    // embedded and tracked anyway). The staged index.html is listed so that a deleted `gen/ui`
    // is staged again.
    println!("cargo:rerun-if-changed={}", source.display());
    println!(
        "cargo:rerun-if-changed={}",
        staged.join("index.html").display()
    );
    sync_dir(&source, &staged, &["tests"])
        .unwrap_or_else(|error| panic!("failed to copy app/ui into gen/ui: {error}"));
}

/// Makes `to` hold exactly what `from` holds, minus the top-level names in `skip`.
fn sync_dir(from: &Path, to: &Path, skip: &[&str]) -> io::Result<()> {
    fs::create_dir_all(to)?;
    let mut kept = HashSet::new();
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        if skip.iter().any(|s| name == *s) {
            continue;
        }
        let source = entry.path();
        let target = to.join(&name);
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            return Err(io::Error::other(format!(
                "{} is a link; app/ui must hold only plain files and folders",
                source.display()
            )));
        }
        if file_type.is_dir() {
            if target.is_file() {
                fs::remove_file(&target)?;
            }
            sync_dir(&source, &target, &[])?;
        } else {
            if target.is_dir() {
                fs::remove_dir_all(&target)?;
            }
            let bytes = fs::read(&source)?;
            if fs::read(&target).ok().as_deref() != Some(bytes.as_slice()) {
                fs::write(&target, &bytes)?;
                let modified = fs::metadata(&source)?.modified()?;
                fs::File::options()
                    .write(true)
                    .open(&target)?
                    .set_modified(modified)?;
            }
        }
        kept.insert(name);
    }
    for entry in fs::read_dir(to)? {
        let entry = entry?;
        if kept.contains(&entry.file_name()) {
            continue;
        }
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(entry.path())?;
        } else {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

fn main() {
    stage_ui();
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("failed to run tauri-build");
}
