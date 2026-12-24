//! Release plumbing checks (stage S4, decision D7): one version source, what the app embeds and
//! what the installer ships. Reads files from the repository only.

use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn tauri_conf() -> Value {
    let text = fs::read_to_string(manifest_dir().join("tauri.conf.json")).expect("tauri.conf.json");
    serde_json::from_str(&text).expect("tauri.conf.json is JSON")
}

#[test]
fn installer_version_comes_from_cargo() {
    // Without a "version" key Tauri uses this crate's version, which is the workspace's.
    match tauri_conf().get("version") {
        None => {}
        Some(v) => assert_eq!(
            v.as_str(),
            Some(env!("CARGO_PKG_VERSION")),
            "tauri.conf.json's version must be removed or match Cargo's"
        ),
    }
}

#[test]
fn version_is_written_once_in_the_workspace() {
    let root = manifest_dir().join("../..");
    let workspace = fs::read_to_string(root.join("Cargo.toml")).expect("root Cargo.toml");
    let section = workspace
        .split("[workspace.package]")
        .nth(1)
        .expect("root Cargo.toml has [workspace.package]");
    let version_line = section
        .lines()
        .find(|line| line.trim_start().starts_with("version"))
        .expect("[workspace.package] has a version");
    assert_eq!(
        version_line.trim(),
        format!("version = \"{}\"", env!("CARGO_PKG_VERSION"))
    );
    // The root is a virtual manifest (no [package]) since the egui crate was retired, so every
    // crate is a workspace member. Check every member, read from the workspace itself, so a
    // member added later is covered too.
    assert!(
        !workspace.contains("[package]"),
        "the root Cargo.toml is a virtual workspace; a root crate would need checking here"
    );
    let members: Vec<&str> = workspace
        .split("members = [")
        .nth(1)
        .and_then(|rest| rest.split(']').next())
        .expect("root Cargo.toml lists the workspace members")
        .split(',')
        .map(|m| m.trim().trim_matches('"'))
        .filter(|m| !m.is_empty())
        .collect();
    for member in [
        "crates/observatory-core",
        "crates/observatory-ollama",
        "crates/observatory-chats",
        "crates/observatory-tray-icon",
        "app/src-tauri",
    ] {
        assert!(members.contains(&member), "{member} is a workspace member");
    }
    for member in members {
        let manifest = format!("{member}/Cargo.toml");
        let text = fs::read_to_string(root.join(&manifest)).expect(&manifest);
        let package = text
            .split("[package]")
            .nth(1)
            .and_then(|rest| rest.split("\n[").next())
            .unwrap_or_else(|| panic!("{manifest} has a [package] section"));
        assert!(
            package
                .lines()
                .any(|l| l.trim() == "version.workspace = true"),
            "{manifest} must take its version from the workspace"
        );
    }
}

/// tauri-cli copies the desktop's indicator library, which needs GPL-3.0-only ones, into the
/// AppImage when the app's own manifest names Tauri's tray feature (see `observatory-tray-icon`).
#[test]
fn the_tray_icon_is_not_switched_on_in_the_apps_own_manifest() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let read = |path: &str| fs::read_to_string(root.join(path)).expect(path);
    let tauri = |text: &str| {
        text.lines()
            .find(|l| l.starts_with("tauri = "))
            .expect("a tauri dependency")
            .to_owned()
    };
    let app = tauri(&read("app/src-tauri/Cargo.toml"));
    let tray = tauri(&read("crates/observatory-tray-icon/Cargo.toml"));
    assert!(!app.contains("tray-icon"), "{app}");
    assert!(tray.contains("\"tray-icon\""), "{tray}");
    let version = |line: &str| {
        line.split('"')
            .find(|p| p.starts_with('='))
            .map(str::to_owned)
    };
    assert_eq!(version(&app), version(&tray), "one version of Tauri");
}

fn files_below(dir: &Path, skip_top: &[&str]) -> BTreeSet<String> {
    fn walk(base: &Path, dir: &Path, skip_top: &[&str], out: &mut BTreeSet<String>) {
        for entry in fs::read_dir(dir).expect("readable folder") {
            let entry = entry.expect("entry");
            let path = entry.path();
            let rel = path
                .strip_prefix(base)
                .expect("below base")
                .to_string_lossy()
                .replace('\\', "/");
            if dir == base && skip_top.iter().any(|s| rel == *s) {
                continue;
            }
            if path.is_dir() {
                walk(base, &path, skip_top, out);
            } else {
                out.insert(rel);
            }
        }
    }
    let mut out = BTreeSet::new();
    walk(dir, dir, skip_top, &mut out);
    out
}

#[test]
fn embedded_page_is_app_ui_without_its_tests() {
    let conf = tauri_conf();
    assert_eq!(conf["build"]["frontendDist"], "gen/ui");
    let source = manifest_dir().join("../ui");
    let staged = manifest_dir().join("gen/ui");
    assert!(
        source.join("tests").is_dir(),
        "app/ui/tests is still where the Node tests run"
    );
    assert!(
        !staged.join("tests").exists(),
        "the tests must not be embedded"
    );
    let want = files_below(&source, &["tests"]);
    let have = files_below(&staged, &[]);
    assert!(want.contains("index.html"));
    assert_eq!(have, want, "gen/ui must hold exactly app/ui minus tests/");
    for rel in &want {
        assert_eq!(
            fs::read(source.join(rel)).expect("source file"),
            fs::read(staged.join(rel)).expect("staged file"),
            "{rel} differs between app/ui and gen/ui"
        );
    }
}

/// RFC 7396 JSON merge patch, which is how Tauri applies `tauri.<platform>.conf.json` over
/// `tauri.conf.json` (a `null` removes the key).
fn merge_patch(target: &mut Value, patch: &Value) {
    let Value::Object(patch) = patch else {
        *target = patch.clone();
        return;
    };
    if !target.is_object() {
        *target = Value::Object(serde_json::Map::new());
    }
    let map = target.as_object_mut().expect("an object");
    for (key, value) in patch {
        if value.is_null() {
            map.remove(key);
        } else {
            merge_patch(map.entry(key.clone()).or_insert(Value::Null), value);
        }
    }
}

/// The shipped licence files, as published name -> source file, for one platform's config.
fn shipped_resources(conf: &Value) -> BTreeSet<(String, String)> {
    conf["bundle"]["resources"]
        .as_object()
        .expect("resources map")
        .iter()
        .map(|(source, target)| {
            (
                target.as_str().expect("a name").to_owned(),
                source.trim_start_matches("../../").to_owned(),
            )
        })
        .collect()
}

/// S9: each platform ships its own third-party lists under the same names: Windows the
/// Windows-target lists, Linux the Linux-target lists and the AppImage's system libraries.
#[test]
fn each_platform_ships_its_own_third_party_lists() {
    let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
    let windows = shipped_resources(&tauri_conf());
    assert_eq!(
        windows,
        BTreeSet::from([
            pair("LICENSE-APACHE", "LICENSE-APACHE"),
            pair("LICENSE-MIT", "LICENSE-MIT"),
            pair("THIRD-PARTY-LICENSES.txt", "THIRD-PARTY-LICENSES.txt"),
            pair("THIRD-PARTY-NOTICES.md", "THIRD-PARTY-NOTICES.md"),
        ])
    );
    let mut linux = tauri_conf();
    let overlay = fs::read_to_string(manifest_dir().join("tauri.linux.conf.json"))
        .expect("tauri.linux.conf.json");
    merge_patch(&mut linux, &serde_json::from_str(&overlay).expect("JSON"));
    let linux = shipped_resources(&linux);
    assert_eq!(
        linux,
        BTreeSet::from([
            pair("LICENSE-APACHE", "LICENSE-APACHE"),
            pair("LICENSE-MIT", "LICENSE-MIT"),
            pair("THIRD-PARTY-LICENSES.txt", "THIRD-PARTY-LICENSES-linux.txt"),
            pair("THIRD-PARTY-NOTICES.md", "THIRD-PARTY-NOTICES-linux.md"),
            pair(
                "THIRD-PARTY-SYSTEM-LIBRARIES.md",
                "THIRD-PARTY-SYSTEM-LIBRARIES-linux.md"
            ),
        ])
    );
    let repo = manifest_dir().join("../..");
    for (_, source) in windows.iter().chain(&linux) {
        assert!(repo.join(source).is_file(), "{source} is missing");
    }
    let notices = fs::read_to_string(repo.join("THIRD-PARTY-NOTICES-linux.md")).unwrap();
    for crate_name in ["| gtk |", "| webkit2gtk |", "| glib |"] {
        assert!(
            notices.contains(crate_name),
            "the Linux list lacks {crate_name}"
        );
    }
    assert!(!notices.contains("| webview2-com |"));
}

#[test]
fn installer_ships_licences_and_uses_the_hooks() {
    let conf = tauri_conf();
    let bundle = &conf["bundle"];
    let resources = bundle["resources"].as_object().expect("resources map");
    for name in [
        "LICENSE-MIT",
        "LICENSE-APACHE",
        "THIRD-PARTY-NOTICES.md",
        "THIRD-PARTY-LICENSES.txt",
    ] {
        let (source, _) = resources
            .iter()
            .find(|(_, target)| target.as_str() == Some(name))
            .unwrap_or_else(|| panic!("{name} is not in bundle.resources"));
        assert!(
            manifest_dir().join(source).is_file(),
            "{source} (shipped as {name}) is missing"
        );
    }

    let nsis = &bundle["windows"]["nsis"];
    assert_eq!(nsis["installMode"], "currentUser");
    assert_eq!(nsis["installerHooks"], "nsis/hooks.nsh");
    let hooks = fs::read_to_string(manifest_dir().join("nsis/hooks.nsh")).expect("hooks.nsh");
    for needle in [
        "!pragma warning error 6000",
        "!macro NSIS_HOOK_PREUNINSTALL",
        "!macro NSIS_HOOK_POSTUNINSTALL",
        "!macro NSIS_HOOK_PREFINISHPAGE",
        "StrCpy $DeleteAppDataCheckboxState 0",
        "Call un.ObsRemoveDataFolder",
    ] {
        assert!(hooks.contains(needle), "hooks.nsh lost `{needle}`");
    }
    assert!(
        !hooks
            .lines()
            .any(|l| l.trim_start().to_ascii_lowercase().starts_with("rmdir /r")),
        "only data-safety.nsh may delete recursively, after its checks"
    );
    // D6: Microsoft's signed bootstrapper is embedded (the download mode fetches it over plain
    // HTTP and runs it unchecked), and hooks.nsh repairs a runtime registered as 0.0.0.0
    assert_eq!(
        bundle["windows"]["webviewInstallMode"]["type"],
        "embedBootstrapper"
    );
    for needle in [
        "!include \"${TAURIDIR}\\nsis\\webview2-repair.nsh\"",
        "Section \"-ObsWebView2Repair\"",
        "Call ObsWebView2NeedsRepair",
    ] {
        assert!(hooks.contains(needle), "hooks.nsh lost `{needle}`");
    }
}
