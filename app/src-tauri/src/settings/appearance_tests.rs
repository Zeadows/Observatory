//! S12b: themes, custom CSS, profiles and their files.

use super::*;
use crate::data::picker::FixedPicker;
use crate::settings::service::SettingsService;
use crate::test_support::TempDir;
use observatory_chats::SettingsStore;
use observatory_ollama::OllamaClient;
use std::net::SocketAddr;

/// A settings service whose Ollama is never asked (nothing here saves a model).
fn service(dir: &TempDir) -> SettingsService {
    std::fs::create_dir_all(&dir.0).unwrap();
    SettingsService::new(
        Arc::new(SettingsStore::open(&dir.0).unwrap()),
        OllamaClient::new("127.0.0.1:9".parse::<SocketAddr>().unwrap()).unwrap(),
    )
}

#[test]
fn colours_are_parsed_strictly_into_one_form() {
    for (input, want) in [
        ("#5fd1bf", "#5fd1bf"),
        ("#5FD1BF", "#5fd1bf"),
        ("#abc", "#aabbcc"),
        (" rgb(95, 209, 191) ", "#5fd1bf"),
        ("rgb(95 209 191)", "#5fd1bf"),
        ("rgb(0,0,0)", "#000000"),
    ] {
        assert_eq!(
            parse_colour(input).map(hex).as_deref(),
            Some(want),
            "{input}"
        );
    }
    for bad in [
        "red",
        "#12345",
        "#1234",
        "#5fd1bf80",
        "#ggg",
        "rgb(256, 0, 0)",
        "rgb(1, 2)",
        "rgb(1, 2, 3, 4)",
        "rgb(-1, 2, 3)",
        "rgb(1.5, 2, 3)",
        "rgb(1 2 3 / 0.5)",
        "rgba(1, 2, 3, 1)",
        "var(--accent)",
        "url(https://example.com/x.png)",
        "expression(alert(1))",
        "#fff; background: url(x)",
        "",
    ] {
        assert_eq!(parse_colour(bad), None, "{bad}");
    }
}

#[test]
fn the_contrast_maths_matches_wcag() {
    let r = |a, b| (contrast_ratio(a, b) * 100.0).round() / 100.0;
    assert_eq!(r([0, 0, 0], [255, 255, 255]), 21.0);
    assert_eq!(r([255, 255, 255], [255, 255, 255]), 1.0);
    assert_eq!(r([118, 118, 118], [255, 255, 255]), 4.54);
    assert_eq!(
        contrast_ratio([10, 20, 30], [200, 210, 220]),
        contrast_ratio([200, 210, 220], [10, 20, 30]),
        "order does not matter"
    );
}

#[test]
fn every_preset_passes_aa_for_text() {
    for preset in PRESETS {
        let theme = preset_colours(preset);
        for (fg, bg) in READABILITY_PAIRS {
            let (a, b) = (resolve(&theme, fg), resolve(&theme, bg));
            let (Some(a), Some(b)) = (a, b) else {
                panic!("{preset}: {fg} or {bg} is not a colour");
            };
            let ratio = contrast_ratio(a, b);
            assert!(ratio >= AA_TEXT, "{preset}: {fg} on {bg} is {ratio:.2}");
        }
        // A preset with no custom tokens never warns.
        assert!(readability_warnings(preset, &Map::new()).is_empty());
    }
}

#[test]
fn a_hard_to_read_custom_colour_warns_but_is_kept() {
    let tokens = tokens_value(&json!({"--muted": "#333333"})).unwrap();
    let warnings = readability_warnings("dark", &tokens);
    assert!(!warnings.is_empty());
    assert!(
        warnings[0].starts_with("Muted text on background is hard to read"),
        "{warnings:?}"
    );
    assert!(warnings[0].contains("4.5:1"));
    // Warnings only: the token is still accepted.
    assert_eq!(tokens["--muted"], "#333333");
}

#[test]
fn tokens_are_known_names_with_checked_values() {
    let t = tokens_value(
        &json!({"--sidebar-w": "300px", "--accent": "rgb(1,2,3)", "--msg-size": 16.5}),
    )
    .unwrap();
    assert_eq!(t["--sidebar-w"], "300px");
    assert_eq!(t["--accent"], "#010203");
    assert_eq!(t["--msg-size"], "16.5px");
    assert_eq!(t.len(), 3);
    for (bad, why) in [
        (
            json!({"--titlebar-h": "50px"}),
            "not a setting a theme can change",
        ),
        (json!({"--winbtn-w": "50px"}), "not a setting"),
        (json!({"color": "#fff"}), "not a setting"),
        (json!({"--sidebar-w": "100px"}), "between 200 and 420"),
        (json!({"--sidebar-w": "300em"}), "number of pixels"),
        (
            json!({"--sidebar-w": "calc(1px + 2px)"}),
            "number of pixels",
        ),
        (json!({"--accent": "var(--bad)"}), "not a colour"),
        (json!({"--accent": 5}), "not a colour"),
        (json!([1]), "must be an object"),
    ] {
        let e = tokens_value(&bad).unwrap_err();
        assert!(e.contains(why), "{bad}: {e}");
    }
}

#[test]
fn the_token_list_matches_the_pages() {
    let js = include_str!("../../../ui/js/appearance.js");
    let block = js
        .split("export const TOKEN_SPECS")
        .nth(1)
        .and_then(|s| s.split("});").next())
        .expect("appearance.js has TOKEN_SPECS");
    let names: Vec<&str> = block
        .lines()
        .filter_map(|l| l.trim().strip_prefix('\''))
        .filter_map(|l| l.split('\'').next())
        .collect();
    let ours: Vec<&str> = TOKENS.iter().map(|(n, ..)| *n).collect();
    assert_eq!(names, ours);
    for (name, kind, _) in TOKENS {
        let line = block
            .lines()
            .find(|l| l.contains(&format!("'{name}'")))
            .unwrap();
        match kind {
            Kind::Colour => assert!(line.contains("'colour'"), "{line}"),
            Kind::Px(min, max) => {
                assert!(line.contains(&format!("min: {min}")), "{line}");
                assert!(line.contains(&format!("max: {max}")), "{line}");
            }
        }
    }
}

#[test]
fn custom_css_can_never_load_anything() {
    assert!(check_custom_css(".msg { color: #fff; border-radius: 4px; }").is_ok());
    assert!(check_custom_css("").is_ok());
    for bad in [
        "@import 'https://example.com/x.css';",
        "@IMPORT url(x.css);",
        "body { background: url(https://example.com/x.png) }",
        "body { background: URL( 'x.png' ) }",
        "body { background: u\\72l(x.png) }",
        "body { background: \\75 \\72 \\6c (x.png) }",
        "body { background: ur/**/l(x.png) }",
        "body { background: u\\rl(x.png) }",
        "body { background: image-set('a.png' 1x) }",
        "@font-face { font-family: x; src: url(x.woff2) }",
        "@\\69mport 'x.css';",
        "body { behavior: url(x.htc) }",
        "a { -moz-binding: x }",
        "a { width: expression(alert(1)) }",
        "@namespace svg 'http://www.w3.org/2000/svg';",
        "a\0b",
        // Comment markers inside strings are text, so they can't hide a url(.
        "a{content:\"/*\"} b{background:url(https://example.com/x.png)} c{content:\"*/\"}",
        "a{content:'/*'} b{background:url(x.png)} c{content:'*/'}",
        "a{content:\"/*\"} b{background:u/**/rl(x.png)} c{content:\"*/\"}",
        "a{content:\"\\\"/*\"} b{background:url(x.png)} c{content:\"*/\"}",
        "a { behavior: x }",
        "a{BEHAVIOR:x}",
    ] {
        assert!(check_custom_css(bad).is_err(), "{bad}");
    }
    for fine in [
        "html { scroll-behavior: smooth }",
        ".log { overscroll-behavior: contain }",
        "a::after { content: \"/* not a comment */\" }",
    ] {
        assert!(check_custom_css(fine).is_ok(), "{fine}");
    }
    let e = check_custom_css("@import 'x';").unwrap_err();
    assert!(
        e.starts_with("Custom CSS can't load anything, so it can't use @import"),
        "{e}"
    );
    let big = "a{}".repeat(MAX_CSS_BYTES / 3 + 1);
    assert!(
        check_custom_css(&big)
            .unwrap_err()
            .contains("at most 64 KB")
    );
}

#[test]
fn theme_files_round_trip_and_bad_ones_get_one_plain_reason() {
    let item = json!({"name": " Night owl ", "base": "midnight", "tokens": {"--accent": "#ABC"}});
    let text = file_text(FileKind::Theme, &item).unwrap();
    let back = parse_file(FileKind::Theme, &text).unwrap();
    assert_eq!(
        back,
        json!({"name": "Night owl", "base": "midnight", "tokens": {"--accent": "#aabbcc"}})
    );
    assert!(text.contains("\"observatory\": \"theme\""));
    // A byte-order mark is fine.
    assert!(parse_file(FileKind::Theme, &format!("\u{feff}{text}")).is_ok());
    let file = |extra: Value| {
        let mut v = json!({"observatory": "theme", "version": 1, "name": "x", "base": "dark", "tokens": {}});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        serde_json::to_string(&v).unwrap()
    };
    for (text, why) in [
        ("not json".to_owned(), "it is not valid JSON"),
        (file(json!({"script": "x"})), "Unknown field: script"),
        (
            file(json!({"observatory": "profile"})),
            "not an Observatory theme file",
        ),
        (file(json!({"version": 2})), "newer Observatory"),
        (file(json!({"base": "system"})), "base must be one of"),
        (file(json!({"name": ""})), "needs a name"),
        (file(json!({"name": "x".repeat(61)})), "too long"),
        (file(json!({"name": "a\u{7}b"})), "can't be shown"),
        (
            file(json!({"tokens": {"--accent": "url(x)"}})),
            "not a colour",
        ),
        (file(json!({"tokens": {"--x": "#fff"}})), "not a setting"),
    ] {
        let e = parse_file(FileKind::Theme, &text).unwrap_err();
        assert!(e.starts_with("That ") && e.contains(why), "{text}: {e}");
    }
}

#[test]
fn profiles_never_touch_permissions() {
    for key in PROFILE_REFUSED {
        let e = profile_settings(&json!({ key: true })).unwrap_err();
        assert!(e.contains("never touch permissions"), "{key}: {e}");
    }
    assert!(
        profile_settings(&json!({"appearance": {"customCss": "a{}"}})).is_err(),
        "no custom CSS in a profile"
    );
    assert!(profile_settings(&json!({"interface": {"textSize": "huge"}})).is_err());
    assert!(profile_settings(&json!({"theme": "neon"})).is_err());
    assert!(profile_settings(&json!({"unknown": 1})).is_err());
    // Every built-in profile passes the same checks a saved or imported one does.
    for p in &BUILT_IN {
        let s = (p.settings)();
        assert_eq!(profile_settings(&s).unwrap(), s, "{}", p.id);
        assert!(
            s.as_object()
                .unwrap()
                .keys()
                .all(|k| PROFILE_KEYS.contains(&k.as_str()))
        );
    }
    // A saved profile can't take a built-in's name.
    let e = profile_item(&json!({"name": "coder", "settings": {}}), false).unwrap_err();
    assert!(e.contains("built-in"), "{e}");
    // The standard profile resets every interface choice.
    let standard = (BUILT_IN[0].settings)();
    assert_eq!(
        standard["interface"].as_object().unwrap().len(),
        INTERFACE_CHOICES.len() + INTERFACE_SWITCHES.len()
    );
}

#[test]
fn profile_files_are_checked_like_theme_files() {
    let item = json!({"name": "Mine", "description": "My way", "settings": {"theme": "warm", "interface": {"density": "compact"}}});
    let text = file_text(FileKind::Profile, &item).unwrap();
    assert_eq!(parse_file(FileKind::Profile, &text).unwrap(), item);
    let sneaky = r#"{"observatory":"profile","version":1,"name":"x","settings":{"mode":"developer","allowedFolders":["C:\\"]}}"#;
    let e = parse_file(FileKind::Profile, sneaky).unwrap_err();
    assert!(e.contains("never touch permissions"), "{e}");
    assert!(
        parse_file(FileKind::Theme, &text)
            .unwrap_err()
            .contains("not an Observatory theme file")
    );
}

#[test]
fn applying_a_profile_shows_its_changes_and_undoes_in_one_step() {
    let dir = TempDir::new();
    let svc = service(&dir);
    svc.save(&json!({"interface": {"textSize": "small"}, "appearance": {"tokens": {"--accent": "#123456"}}}))
        .unwrap();
    let before = svc.get().unwrap();

    let preview = svc.profile_preview(&json!({"builtIn": "coder"})).unwrap();
    let keys: Vec<&str> = preview["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["key"].as_str().unwrap())
        .collect();
    assert!(
        keys.contains(&"theme") && keys.contains(&"sendKey") && keys.contains(&"density"),
        "{keys:?}"
    );
    assert_eq!(svc.get().unwrap(), before, "a preview saves nothing");

    let applied = svc.profile_apply(&json!({"builtIn": "coder"})).unwrap();
    assert_eq!(applied["settings"]["theme"], "dark");
    assert_eq!(applied["settings"]["interface"]["sendKey"], "ctrl-enter");
    assert_eq!(
        applied["settings"]["interface"]["textSize"], "small",
        "keys the profile leaves alone stay"
    );
    assert_eq!(applied["changes"], preview["changes"]);

    // One step back: saving `undo` puts back exactly what was there.
    svc.save(&applied["undo"]).unwrap();
    assert_eq!(svc.get().unwrap(), before);

    // A profile with custom tokens: undone too.
    let standard = svc.profile_apply(&json!({"builtIn": "standard"})).unwrap();
    assert_eq!(standard["settings"]["appearance"]["tokens"], json!({}));
    assert_eq!(standard["settings"]["interface"]["textSize"], "default");
    svc.save(&standard["undo"]).unwrap();
    assert_eq!(svc.get().unwrap(), before);

    // Applying the same profile twice changes nothing the second time.
    svc.profile_apply(&json!({"builtIn": "writer"})).unwrap();
    let again = svc.profile_apply(&json!({"builtIn": "writer"})).unwrap();
    assert_eq!(again["changes"], json!([]));

    // Profiles never raise permissions, even when the page sends a crafted one.
    let e = svc
        .profile_apply(&json!({"name": "Sneaky", "settings": {"mode": "developer"}}))
        .unwrap_err();
    assert!(e.contains("never touch permissions"), "{e}");
    assert_eq!(svc.get().unwrap()["mode"], "chat");
    assert!(svc.profile_apply(&json!({"builtIn": "nope"})).is_err());
}

#[test]
fn appearance_saves_are_checked_and_hand_edits_are_cleaned_on_read() {
    let dir = TempDir::new();
    let svc = service(&dir);
    let s = svc.get().unwrap();
    assert_eq!(
        s["appearance"],
        json!({"tokens": {}, "themeName": "", "customCss": "", "customCssOn": false, "themes": [], "profiles": []})
    );
    assert_eq!(s["interface"]["fontFamily"], "default");
    // Themes: the presets are accepted, anything else is refused.
    for t in THEMES {
        assert_eq!(svc.save(&json!({ "theme": t })).unwrap()["theme"], t);
    }
    assert!(svc.save(&json!({"theme": "neon"})).is_err());
    // Custom CSS: checked on save; partial changes merge.
    let s = svc
        .save(&json!({"appearance": {"customCss": "a { color: #fff }", "customCssOn": true}}))
        .unwrap();
    assert_eq!(s["appearance"]["customCssOn"], true);
    let s = svc
        .save(&json!({"appearance": {"themeName": "Mine"}}))
        .unwrap();
    assert_eq!(s["appearance"]["customCss"], "a { color: #fff }", "kept");
    assert!(
        svc.save(&json!({"appearance": {"customCss": "@import 'x';"}}))
            .is_err()
    );
    assert!(svc.save(&json!({"appearance": {"other": 1}})).is_err());
    assert!(
        svc.save(&json!({"interface": {"sidebarSide": "top"}}))
            .is_err()
    );
    assert_eq!(
        svc.save(&json!({"interface": {"sidebarSide": "right"}}))
            .unwrap()["interface"]["sidebarSide"],
        "right"
    );
    // Clearing the CSS switches it off.
    let s = svc.save(&json!({"appearance": {"customCss": ""}})).unwrap();
    assert_eq!(s["appearance"]["customCssOn"], false);
    // Saved lists: names must differ, at most MAX_SAVED.
    let theme = json!({"name": "A", "base": "dark", "tokens": {}});
    assert!(
        svc.save(&json!({"appearance": {"themes": [theme.clone(), theme.clone()]}}))
            .unwrap_err()
            .contains("Names must differ")
    );
    let many: Vec<Value> = (0..=MAX_SAVED)
        .map(|i| json!({"name": format!("T{i}"), "base": "dark", "tokens": {}}))
        .collect();
    assert!(svc.save(&json!({"appearance": {"themes": many}})).is_err());

    // A hand-edited file: bad parts fall back, good parts stay.
    std::fs::write(
        dir.0.join("settings.json"),
        r##"{"version":1,"appearance":{"tokens":{"--accent":"#abc","--bg":"url(x)","--evil":"1"},"customCss":"@import 'https://x/y.css';","customCssOn":true,"themes":[{"name":"ok","base":"dark","tokens":{}},{"name":"bad","base":"neon"}],"profiles":"no"}}"##,
    )
    .unwrap();
    let a = &svc.get().unwrap()["appearance"];
    assert_eq!(a["tokens"], json!({"--accent": "#aabbcc"}));
    assert_eq!(a["customCss"], "");
    assert_eq!(a["customCssOn"], false);
    assert_eq!(a["themes"].as_array().unwrap().len(), 1);
    assert_eq!(a["profiles"], json!([]));
}

fn files(dir: &TempDir, answers: Vec<Option<PathBuf>>) -> Files {
    let data = dir.0.join("data");
    std::fs::create_dir_all(data.join("exports")).unwrap();
    Files {
        picker: Arc::new(FixedPicker::new(answers)),
        chosen: Arc::new(ChosenFolders::default()),
        exports: data.join("exports"),
        backups: data.join("backups"),
        data,
    }
}

#[test]
fn theme_files_are_saved_where_chosen_and_opened_with_checks() {
    let dir = TempDir::new();
    let out = dir.0.join("elsewhere");
    let f = files(&dir, vec![Some(out.clone()), None]);
    let item = json!({"name": "Night owl", "base": "midnight", "tokens": {"--muted": "#333333"}});
    let saved = f.export(FileKind::Theme, &item).unwrap();
    let path = PathBuf::from(saved["path"].as_str().unwrap());
    assert!(path.starts_with(&out));
    assert!(saved["name"].as_str().unwrap().starts_with("night-owl-"));
    assert!(
        saved["name"]
            .as_str()
            .unwrap()
            .ends_with(".observatory-theme.json")
    );
    // Cancelled.
    assert_eq!(
        f.export(FileKind::Theme, &item).unwrap(),
        json!({"cancelled": true})
    );
    // A bad theme is refused before any dialog opens.
    let f = files(&dir, vec![]);
    assert!(
        f.export(FileKind::Theme, &json!({"name": "x", "base": "nope"}))
            .is_err()
    );

    // Opening it again: checked, with readability warnings.
    let f = files(&dir, vec![Some(path.clone()), None]);
    let opened = f.import(FileKind::Theme).unwrap();
    assert_eq!(opened["item"]["name"], "Night owl");
    assert!(!opened["warnings"].as_array().unwrap().is_empty());
    assert_eq!(
        f.import(FileKind::Theme).unwrap(),
        json!({"cancelled": true})
    );

    // Too big, not a theme, or inside the data folder: refused with a plain reason.
    let big = out.join("big.json");
    std::fs::write(&big, " ".repeat(MAX_THEME_FILE as usize + 1)).unwrap();
    let inside = dir.0.join("data").join("chats");
    std::fs::create_dir_all(&inside).unwrap();
    std::fs::write(inside.join("t.json"), "{}").unwrap();
    let f = files(
        &dir,
        vec![
            Some(big),
            Some(inside.join("t.json")),
            Some(out.join("missing.json")),
        ],
    );
    assert!(f.import(FileKind::Theme).unwrap_err().contains("too big"));
    assert!(
        f.import(FileKind::Theme)
            .unwrap_err()
            .contains("data folder")
    );
    assert!(
        f.import(FileKind::Theme)
            .unwrap_err()
            .contains("can't be found")
    );
}

#[test]
fn safe_mode_comes_from_the_argument() {
    let args = |v: &[&str]| v.iter().map(std::ffi::OsString::from).collect::<Vec<_>>();
    assert!(crate::lifecycle::safe_mode_requested(args(&[
        "observatory",
        "--safe-mode"
    ])));
    // The program's own name is never read as the argument (Windows also reads Shift, which a
    // test can't hold, so this is checked elsewhere).
    if !cfg!(windows) {
        assert!(!crate::lifecycle::safe_mode_requested(args(&[
            "--safe-mode"
        ])));
        assert!(!crate::lifecycle::safe_mode_requested(args(&[
            "observatory"
        ])));
    }
}
