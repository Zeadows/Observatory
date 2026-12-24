//! `SettingsService` against a fake Ollama, ported from LOCAL's `tests/settings.test.js` and
//! the settings parts of `tests/validation.test.js`. Never talks to the real Ollama, except
//! the ignored read-only test at the end.

use super::*;
use crate::test_support::{FakeOllama, TempDir, json_reply};
use std::net::SocketAddr;

const FIXTURE_MODEL: &str = "example-vision:8b";

/// The multimodal fixture (Q4_K_S, 128K max, num_ctx 8192, vision + thinking, Gemma's
/// sampling values and stop), `plain:latest` with nothing set, a cloud model, and a loaded list.
fn fake() -> FakeOllama {
    FakeOllama::start(|req, s| match req.path.as_str() {
        "/api/show" => match req.body["model"].as_str().unwrap_or("") {
            FIXTURE_MODEL => json_reply(
                s,
                200,
                &json!({
                    "details": {"family": "gemma4", "parameter_size": "8.0B", "quantization_level": "Q4_K_S", "format": "gguf"},
                    "model_info": {"general.architecture": "gemma4", "gemma4.context_length": 131072},
                    "parameters": "num_ctx 8192\ntemperature 1\ntop_k 64\ntop_p 0.95\nstop \"<turn|>\"",
                    "capabilities": ["completion", "vision", "thinking"],
                }),
            ),
            "plain:latest" => json_reply(s, 200, &json!({"capabilities": ["completion"]})),
            "gpt-oss:120b-cloud" => {
                json_reply(s, 200, &json!({"remote_host": "https://ollama.com"}))
            }
            _ => json_reply(s, 404, &json!({"error": "model 'x' not found"})),
        },
        "/api/ps" => json_reply(
            s,
            200,
            &json!({"models": [{"name": FIXTURE_MODEL, "size": 6_000_000_000u64, "size_vram": 5_500_000_000u64,
                "context_length": 8192, "expires_at": "2026-12-09T15:00:00Z"}]}),
        ),
        "/api/generate" => json_reply(s, 200, &json!({"done": true, "done_reason": "unload"})),
        _ => json_reply(s, 404, &json!({"error": "not found"})),
    })
}

fn service(addr: SocketAddr, dir: &TempDir) -> SettingsService {
    SettingsService::new(
        Arc::new(SettingsStore::open(&dir.0).unwrap()),
        OllamaClient::new(addr).unwrap(),
    )
}

fn err(r: Result<Value, String>) -> String {
    r.expect_err("expected a refusal")
}

#[test]
fn electricity_price_can_be_saved_and_reset() {
    let dir = TempDir::new();
    let svc = service("127.0.0.1:9".parse().unwrap(), &dir);
    let saved = svc.save(&json!({"energyCostPerKwh": 0.35})).unwrap();
    assert_eq!(saved["energyCostPerKwh"], 0.35);
    assert!(svc.save(&json!({"energyCostPerKwh": -1})).is_err());
    assert_eq!(svc.get().unwrap()["energyCostPerKwh"], 0.35);
    let reset = svc.save(&json!({"energyCostPerKwh": null})).unwrap();
    assert!(reset["energyCostPerKwh"].is_null());
}

#[test]
fn knowledge_limits_save_validate_and_reset() {
    let dir = TempDir::new();
    let svc = service("127.0.0.1:9".parse().unwrap(), &dir);
    let saved = svc
        .save(&json!({"knowledgeLimits": {"fileMib": 40, "passages": 500}}))
        .unwrap();
    assert_eq!(
        saved["knowledgeLimits"],
        json!({"fileMib": 40, "files": 2000, "passages": 500, "answerTokens": 1500})
    );
    for bad in [
        json!({"fileMib": 0}),
        json!({"answerTokens": 100_000}),
        json!({"files": 1.5}),
        json!({"other": 1}),
        json!("big"),
    ] {
        assert!(svc.save(&json!({ "knowledgeLimits": bad })).is_err());
    }
    assert_eq!(svc.get().unwrap()["knowledgeLimits"]["passages"], 500);
    let reset = svc.save(&json!({"knowledgeLimits": null})).unwrap();
    assert_eq!(
        reset["knowledgeLimits"],
        json!({"fileMib": 20, "files": 2000, "passages": 10000, "answerTokens": 1500})
    );
}

#[test]
fn memory_settings_save_validate_and_reset() {
    let dir = TempDir::new();
    let svc = service("127.0.0.1:9".parse().unwrap(), &dir);
    let saved = svc
        .save(&json!({"memory": {"project": true, "answerTokens": 900}}))
        .unwrap();
    assert_eq!(
        saved["memory"],
        json!({"about": false, "project": true, "propose": false, "answerTokens": 900})
    );
    assert!(
        svc.save(&json!({"memory": {"answerTokens": 5}})).is_err()
            && svc.save(&json!({"memory": {"other": 1}})).is_err()
    );
    assert_eq!(svc.get().unwrap()["memory"]["answerTokens"], 900);
    let reset = svc.save(&json!({"memory": null})).unwrap();
    assert_eq!(reset["memory"]["project"], false);
    assert_eq!(reset["memory"]["answerTokens"], 600);
}

#[test]
fn defaults_are_locals() {
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let s = svc.get().unwrap();
    assert_eq!(s["model"], "");
    assert_eq!(s["theme"], "system");
    assert_eq!(s["showReasoning"], false);
    assert_eq!(s["perModel"], json!({}));
    assert_eq!(s.as_object().unwrap().len(), 40);
    assert_eq!(s["workspaceEmbeddingModel"], "");
    assert_eq!(s["workspaceEmbeddingCpu"], true);
    assert_eq!(s["autoCompact"], true);
    assert_eq!(s["workspaceCodeCheck"], json!({"mode": "automatic"}));
    assert_eq!(s["energyCostPerKwh"], Value::Null);
    assert_eq!(s["gameMode"], true);
    assert_eq!(s["gameModeUnload"], true);
    assert_eq!(s["remoteOllama"], Value::Null);
    assert_eq!(s["compatibleServer"], Value::Null, "off until added");
    assert_eq!(s["effort"], "medium");
    assert_eq!(s["chatEffort"], json!({}));
    assert_eq!(s["transcriptDetail"], "normal");
    assert_eq!(s["defaultPermissionMode"], "manual");
    assert_eq!(s["trustedTestProjects"], json!([]));
    assert_eq!(
        s["commandLimits"],
        json!({"seconds": 120, "outputBytes": 8192, "perReply": 20, "blockServices": false})
    );
    assert_eq!(
        s["knowledgeLimits"],
        json!({"fileMib": 20, "files": 2000, "passages": 10000, "answerTokens": 1500})
    );
    assert_eq!(
        s["memory"],
        json!({"about": false, "project": false, "propose": false, "answerTokens": 600})
    );
    assert_eq!(s["commandRules"], json!([]));
    assert_eq!(s["editApproval"], "askEach");
    assert_eq!(s["developer"]["requested"], false);
    assert_eq!(s["askBeforeLookup"], false);
    assert_eq!(s["modelsFolder"], "");
    assert_eq!(s["localDataFolder"], "");
    assert_eq!(
        s["interface"],
        json!({"textSize": "default", "density": "comfortable", "sendKey": "enter", "sideChat": "closed", "chatWidth": "comfortable", "composerHint": true, "monitorStrip": false, "renderMaths": true, "colourCode": true,
            // S12b
            "fontFamily": "default", "lineSpacing": "default", "sidebarSide": "left", "sidebarStart": "remember",
            "statusChip": "right", "stripPlace": "top", "motion": "system", "chipAttach": true, "chipThinking": true,
            "chipContext": true, "chipModel": true, "chipSideChat": true, "chipKnowledge": true,
            "showLabs": true, "labArena": true, "labBench": true, "labWorkflows": true})
    );
    assert_eq!(
        switches(&s["localAi"]),
        json!({"startOnOpen": false, "stopOnClose": true, "allowUnsigned": false})
    );
    fixed_switches_are_reported(&s["localAi"]);
    assert_eq!(s["updates"], json!({"mode": "ask", "disclosed": false}));
    assert_eq!(s["setup"], Value::Null);
    assert_eq!(s["backupReminder"], "off");
    assert_eq!(s["lastBackupAt"], Value::Null);
}

#[test]
fn workspace_context_and_fast_check_settings_save_validate_and_reset() {
    let dir = TempDir::new();
    let fake = fake();
    let svc = service(fake.addr, &dir);
    let custom = json!({"mode": "custom", "program": "cargo", "args": ["check", "--offline"]});
    let saved = svc.save(&json!({"workspaceEmbeddingModel": "example-embed:latest", "workspaceCodeCheck": custom})).unwrap();
    assert_eq!(saved["workspaceEmbeddingModel"], "example-embed:latest");
    assert_eq!(saved["workspaceCodeCheck"], custom);
    assert!(
        svc.save(&json!({"workspaceEmbeddingModel": "a model name"}))
            .is_err()
    );
    assert!(
        svc.save(
            &json!({"workspaceCodeCheck": {"mode": "custom", "program": "../cargo", "args": []}})
        )
        .is_err()
    );
    // H5: a cloud model would send workspace text off this PC.
    for cloud in [
        "example-embed:cloud",
        "example-embed-cloud",
        "EXAMPLE:CLOUD",
    ] {
        let refused = svc
            .save(&json!({"workspaceEmbeddingModel": cloud}))
            .unwrap_err();
        assert!(refused.contains("Cloud models"), "{cloud}: {refused}");
    }
    let saved = svc.get().unwrap();
    assert_eq!(saved["workspaceEmbeddingModel"], "example-embed:latest");
    assert_eq!(saved["workspaceCodeCheck"], custom);
    // Off is accepted in any case and stored as "off".
    let off = svc
        .save(&json!({"workspaceEmbeddingModel": "Off"}))
        .unwrap();
    assert_eq!(off["workspaceEmbeddingModel"], "off");
    let reset = svc
        .save(&json!({"workspaceEmbeddingModel": "", "workspaceCodeCheck": null}))
        .unwrap();
    assert_eq!(reset["workspaceEmbeddingModel"], "");
    let switches = svc
        .save(&json!({"autoCompact": false, "workspaceEmbeddingCpu": false}))
        .unwrap();
    assert_eq!(switches["autoCompact"], false);
    assert_eq!(switches["workspaceEmbeddingCpu"], false);
    let switches = svc
        .save(&json!({"autoCompact": true, "workspaceEmbeddingCpu": true}))
        .unwrap();
    assert_eq!(switches["autoCompact"], true);
    assert_eq!(switches["workspaceEmbeddingCpu"], true);
    assert_eq!(reset["workspaceCodeCheck"], json!({"mode": "automatic"}));
}

/// The Local AI switches without S9's `fixed` (present only where the system fixes some).
fn switches(local_ai: &Value) -> Value {
    let mut v = local_ai.clone();
    if let Some(o) = v.as_object_mut() {
        o.remove("fixed");
    }
    v
}

/// S9: Windows fixes no switch (the reply has no `fixed`); Linux reports "Stop on close" as
/// always on and "Allow an unsigned Ollama" as always off, each with the reason.
fn fixed_switches_are_reported(local_ai: &Value) {
    if cfg!(target_os = "linux") {
        assert_eq!(local_ai["stopOnClose"], true);
        assert_eq!(local_ai["allowUnsigned"], false);
        let why = local_ai["fixed"]["stopOnClose"].as_str().unwrap();
        assert!(
            why.contains("always stops when Observatory closes"),
            "{why}"
        );
        let why = local_ai["fixed"]["allowUnsigned"].as_str().unwrap();
        assert!(why.contains("checks who owns the program"), "{why}");
    } else {
        assert!(local_ai.get("fixed").is_none(), "{local_ai}");
    }
}

/// S8a: the setup's progress, the Local AI switches and the backup reminder are checked and
/// saved; `lastBackupAt` can't be written from the page.
#[test]
fn s8a_setup_local_ai_and_reminder_are_checked_and_saved() {
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let s = svc
        .save(&json!({
            "setup": {"state": "active", "step": "model", "path": "custom"},
            "localAi": {"startOnOpen": true},
            "backupReminder": "monthly",
            "interface": {"sideChat": "open"},
        }))
        .unwrap();
    assert_eq!(
        s["setup"],
        json!({"state": "active", "step": "model", "path": "custom", "noticeDismissed": false})
    );
    assert_eq!(
        switches(&s["localAi"]),
        json!({"startOnOpen": true, "stopOnClose": true, "allowUnsigned": false}),
        "the other switch keeps its value"
    );
    assert_eq!(s["backupReminder"], "monthly");
    assert_eq!(s["interface"]["sideChat"], "open");
    // S12a: the chat width is saved like the other interface choices.
    let s = svc
        .save(&json!({"interface": {"chatWidth": "wide"}}))
        .unwrap();
    assert_eq!(s["interface"]["chatWidth"], "wide");
    assert_eq!(
        s["interface"]["sideChat"], "open",
        "the other choices are kept"
    );
    if cfg!(target_os = "linux") {
        // S9: fixed on Linux: refused with the reason, and nothing is stored.
        let e = err(svc.save(&json!({"localAi": {"stopOnClose": false}})));
        assert!(
            e.starts_with("This can't be changed on this system."),
            "{e}"
        );
        assert!(e.contains("always stops when Observatory closes"), "{e}");
        let e = err(svc.save(&json!({"localAi": {"allowUnsigned": true}})));
        assert!(e.contains("checks who owns the program"), "{e}");
        let s = svc.get().unwrap();
        assert_eq!(s["localAi"]["stopOnClose"], true);
        fixed_switches_are_reported(&s["localAi"]);
        // Saving the fixed value itself is fine.
        svc.save(&json!({"localAi": {"stopOnClose": true}}))
            .unwrap();
    } else {
        let s = svc
            .save(&json!({"localAi": {"stopOnClose": false}}))
            .unwrap();
        assert_eq!(
            s["localAi"],
            json!({"startOnOpen": true, "stopOnClose": false, "allowUnsigned": false})
        );
    }
    let s = svc.save(&json!({"setup": "skip"})).unwrap();
    assert_eq!(s["setup"], "skip");
    for (body, message) in [
        (
            json!({"setup": {"state": "finished"}}),
            "state must be one of: active, paused, done, skipped",
        ),
        (
            json!({"setup": {"step": "../../etc"}}),
            "step must be one of: welcome, system, ollama, model, find, prefs, tour, done",
        ),
        (json!({"setup": {"who": "me"}}), "Unknown setup field: who"),
        (
            json!({"setup": "later"}),
            "setup must be \"skip\" or an object",
        ),
        (
            json!({"localAi": {"startOnOpen": "yes"}}),
            "A Local AI setting must be true or false",
        ),
        (
            json!({"localAi": {"host": "0.0.0.0"}}),
            "Unknown Local AI setting: host",
        ),
        (json!({"localAi": true}), "localAi must be an object"),
        (
            json!({"backupReminder": "daily"}),
            "Backup reminder must be one of: off, weekly, monthly",
        ),
        (
            json!({"interface": {"sideChat": "sometimes"}}),
            "Side chat when Chat opens must be one of: closed, open",
        ),
        (
            json!({"interface": {"sideChat": "remember"}}),
            "Side chat when Chat opens must be one of: closed, open",
        ),
        (
            json!({"interface": {"chatWidth": "huge"}}),
            "Chat width must be one of: comfortable, wide, full",
        ),
        (
            json!({"lastBackupAt": "2026-12-09T00:00:00.000Z"}),
            "Unknown field: lastBackupAt",
        ),
    ] {
        assert_eq!(err(svc.save(&body)), message, "{body}");
    }
    let s = svc.get().unwrap();
    assert_eq!(s["setup"], "skip", "nothing refused was saved");
    assert_eq!(s["lastBackupAt"], Value::Null);
}

#[test]
fn interface_choices_and_ask_before_lookup_are_checked_and_merged() {
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let s = svc
        .save(&json!({"interface": {"textSize": "large"}, "askBeforeLookup": true}))
        .unwrap();
    assert_eq!(s["interface"]["textSize"], "large");
    assert_eq!(
        s["interface"]["sendKey"], "enter",
        "other keys keep their values"
    );
    assert_eq!(s["askBeforeLookup"], true);
    let s = svc
        .save(&json!({"interface": {"sendKey": "ctrl-enter", "composerHint": false, "density": "compact", "renderMaths": false}}))
        .unwrap();
    assert_eq!(
        s["interface"],
        json!({"textSize": "large", "density": "compact", "sendKey": "ctrl-enter", "sideChat": "closed", "chatWidth": "comfortable", "composerHint": false, "monitorStrip": false, "renderMaths": false, "colourCode": true,
            // S12b
            "fontFamily": "default", "lineSpacing": "default", "sidebarSide": "left", "sidebarStart": "remember",
            "statusChip": "right", "stripPlace": "top", "motion": "system", "chipAttach": true, "chipThinking": true,
            "chipContext": true, "chipModel": true, "chipSideChat": true, "chipKnowledge": true,
            "showLabs": true, "labArena": true, "labBench": true, "labWorkflows": true})
    );
    for (body, message) in [
        (
            json!({"interface": {"textSize": "huge"}}),
            "Text size must be one of: small, default, large, larger",
        ),
        (
            json!({"interface": {"sendKey": "shift"}}),
            "Send key must be one of: enter, ctrl-enter",
        ),
        (
            json!({"interface": {"composerHint": "no"}}),
            "Show the key hint must be true or false",
        ),
        (
            json!({"interface": {"renderMaths": 1}}),
            "Render maths must be true or false",
        ),
        (
            json!({"interface": {"colourCode": "on"}}),
            "Colour code must be true or false",
        ),
        (
            json!({"interface": {"zoom": 2}}),
            "Unknown interface setting: zoom",
        ),
        (json!({"interface": "big"}), "interface must be an object"),
        (
            json!({"askBeforeLookup": 1}),
            "Ask before each lookup must be true or false",
        ),
    ] {
        assert_eq!(err(svc.save(&body)), message);
    }
    // Nothing refused was saved; LOCAL's keys are untouched.
    let s = svc.get().unwrap();
    assert_eq!(s["interface"]["textSize"], "large");
    assert_eq!(s["theme"], "system");
    // On disk the file stays LOCAL's ten keys first, then these.
    let text = std::fs::read_to_string(dir.0.join("settings.json")).unwrap();
    assert!(text.find("\"skills\"").unwrap() < text.find("\"askBeforeLookup\"").unwrap());
}

/// S10: the Monitor strip switch is saved and merged like the other interface choices, and
/// the pop-out window's state is the core's own (the page can't write it).
#[test]
fn s10_the_monitor_strip_is_a_checked_interface_switch() {
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let s = svc
        .save(&json!({"interface": {"monitorStrip": true}}))
        .unwrap();
    assert_eq!(s["interface"]["monitorStrip"], true);
    assert_eq!(s["interface"]["sendKey"], "enter", "other keys kept");
    assert_eq!(
        err(svc.save(&json!({"interface": {"monitorStrip": "on"}}))),
        "Monitor strip on Chat must be true or false"
    );
    assert_eq!(svc.get().unwrap()["interface"]["monitorStrip"], true);
    let s = svc
        .save(&json!({"interface": {"monitorStrip": false}}))
        .unwrap();
    assert_eq!(
        s["interface"]["monitorStrip"], false,
        "reset to the default"
    );
    assert_eq!(
        err(svc.save(&json!({"monitorWindow": {"alwaysOnTop": true}}))),
        err(svc.save(&json!({"someOtherKey": 1}))).replace("someOtherKey", "monitorWindow"),
        "refused like any key the page may not write"
    );
    assert!(svc.get().unwrap().get("monitorWindow").is_none());
}

#[test]
fn theme_instructions_and_reasoning_are_saved() {
    // LOCAL: settings.test.js "theme and custom instructions are saved".
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let s = svc
        .save(&json!({"theme": "light", "systemPrompt": "Use British English."}))
        .unwrap();
    assert_eq!(s["theme"], "light");
    assert_eq!(s["systemPrompt"], "Use British English.");
    assert_eq!(svc.get().unwrap()["systemPrompt"], "Use British English.");
    assert_eq!(
        err(svc.save(&json!({"systemPrompt": "x".repeat(20_001)}))),
        "Custom instructions is too long (max 20000 characters)"
    );
    // Length counts like JavaScript (UTF-16 units): 10,000 emoji are 20,000 units.
    assert!(
        svc.save(&json!({"systemPrompt": "😀".repeat(10_000)}))
            .is_ok()
    );
    assert!(
        svc.save(&json!({"systemPrompt": "😀".repeat(10_001)}))
            .is_err()
    );
    assert_eq!(
        svc.save(&json!({"systemPrompt": ""})).unwrap()["systemPrompt"],
        ""
    );
    let s = svc
        .save(&json!({"theme": "dark", "showReasoning": true}))
        .unwrap();
    assert_eq!(s["theme"], "dark");
    assert_eq!(s["showReasoning"], true);
    assert!(
        fake.requests.lock().unwrap().is_empty(),
        "no Ollama call for these"
    );
}

#[test]
fn settings_values_are_checked() {
    // LOCAL: validation.test.js "settings values are checked" and "unknown fields are refused".
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    assert_eq!(
        err(svc.save(&json!({"theme": "neon"}))),
        "Theme must be one of: system, dark, light, midnight, high-contrast, warm"
    );
    assert_eq!(
        err(svc.save(&json!({"showReasoning": "yes"}))),
        "Show reasoning must be true or false"
    );
    assert_eq!(
        err(svc.save(&json!({"model": "no/such:model"}))),
        "model 'x' not found"
    );
    assert_eq!(
        err(svc.save(&json!({"model": "../../etc"}))),
        "Invalid model name"
    );
    assert_eq!(err(svc.save(&json!({"model": 5}))), "Invalid model name");
    assert_eq!(
        err(svc.save(&json!({"model": "gpt-oss:120b-cloud"}))),
        "Cloud models are not available in this app"
    );
    assert_eq!(
        err(svc.save(&json!({"theme": "dark", "tools": ["shell"]}))),
        "Unknown field: tools"
    );
    assert_eq!(
        err(svc.save(&json!({"systemPrompt": 7}))),
        "Custom instructions must be text"
    );
    assert_eq!(
        err(svc.save(&json!({"mode": "root"}))),
        "Mode must be one of: chat, developer"
    );
    assert_eq!(
        err(svc.save(&json!({"maxLookups": 0}))),
        "Lookups per reply must be between 1 and 50"
    );
    assert_eq!(
        err(svc.save(&json!({"maxLookups": 2.5}))),
        "Lookups per reply must be a whole number"
    );
    assert_eq!(err(svc.save(&json!([1, 2]))), "Body must be a JSON object");
    // One bad field refuses the whole change: nothing was saved.
    assert_eq!(
        err(svc.save(&json!({"theme": "dark", "showReasoning": 1}))),
        "Show reasoning must be true or false"
    );
    assert_eq!(svc.get().unwrap()["theme"], "system");
    // S2b (03 F4): settings_save may only keep or lower permissions. Switching to Developer
    // mode (the Coding profile) is a raise and is refused, with nothing else in the body saved.
    assert_eq!(
        err(svc.save(&json!({"mode": "developer", "maxLookups": 15}))),
        crate::permissions::service::RAISE_MODE
    );
    let s = svc.get().unwrap();
    assert_eq!(
        (s["mode"].as_str(), s["maxLookups"].as_u64()),
        (Some("chat"), Some(20))
    );
    let s = svc.save(&json!({"maxLookups": 15})).unwrap();
    assert_eq!(s["maxLookups"].as_u64(), Some(15));
    // Already Developer (a confirmed raise or an older file): saving it again changes nothing
    // and is accepted; switching back to Chat is a lowering and always works.
    svc.store.update(|s| s.set("mode", "developer")).unwrap();
    assert_eq!(
        svc.save(&json!({"mode": "developer"})).unwrap()["mode"],
        "developer"
    );
    assert_eq!(svc.save(&json!({"mode": "chat"})).unwrap()["mode"], "chat");
    // Turning "Ask before each lookup" off is a raise too; on is a lowering.
    assert_eq!(
        svc.save(&json!({"askBeforeLookup": true})).unwrap()["askBeforeLookup"],
        true
    );
    assert_eq!(
        err(svc.save(&json!({"askBeforeLookup": false}))),
        crate::permissions::service::RAISE_ASK
    );
    assert_eq!(svc.get().unwrap()["askBeforeLookup"], true);
}

#[test]
fn switching_the_default_model_checks_it_exists() {
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let s = svc.save(&json!({"model": "plain:latest"})).unwrap();
    assert_eq!(s["model"], "plain:latest");
    assert_eq!(svc.get().unwrap()["model"], "plain:latest");
    let calls = fake.requests.lock().unwrap().clone();
    assert_eq!(
        calls,
        [("/api/show".to_owned(), json!({"model": "plain:latest"}))]
    );
}

#[test]
fn h1_tool_use_overrides_are_checked_kept_by_the_options_reset_and_reset_on_their_own() {
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let m = FIXTURE_MODEL;
    let s = svc
        .save_model(&json!({"model": m, "tools": {"thinking": "on", "budget": 4}}))
        .unwrap();
    assert_eq!(
        s["perModel"][m]["tools"],
        json!({"thinking": "on", "budget": 4})
    );
    // One key back to the profile's default.
    let s = svc
        .save_model(&json!({"model": m, "tools": {"budget": null}}))
        .unwrap();
    assert_eq!(s["perModel"][m]["tools"], json!({"thinking": "on"}));
    // The generation options' reset keeps thinking and tool use.
    svc.save_model(&json!({"model": m, "think": true, "options": {"temperature": 0.5}}))
        .unwrap();
    let s = svc.save_model(&json!({"model": m, "reset": true})).unwrap();
    assert_eq!(s["perModel"][m]["tools"], json!({"thinking": "on"}));
    assert_eq!(s["perModel"][m]["think"], true);
    assert_eq!(s["perModel"][m]["options"], json!({}));
    // Reset tool use: the key goes.
    let s = svc.save_model(&json!({"model": m, "tools": null})).unwrap();
    assert!(s["perModel"][m].get("tools").is_none());
    for (tools, message) in [
        (
            json!({"budget": 0}),
            "Lookup budget must be a whole number from 1 to 50",
        ),
        (
            json!({"thinking": "max"}),
            "Thinking during lookups must be off, plan or on",
        ),
        (
            json!({"calling": "text"}),
            "Tool calling must be native or off",
        ),
        (json!({"colour": 1}), "Unknown tool setting: colour"),
        (json!([1]), "tools must be an object"),
    ] {
        assert_eq!(
            err(svc.save_model(&json!({"model": m, "tools": tools}))),
            message
        );
    }
}

#[test]
fn generation_options_are_range_checked() {
    // LOCAL: validation.test.js "generation options are range-checked".
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let m = FIXTURE_MODEL;
    for (options, message) in [
        (
            json!({"temperature": 5}),
            "temperature must be between 0 and 2",
        ),
        (
            json!({"num_ctx": 100}),
            "num_ctx must be between 512 and 262144",
        ),
        (json!({"top_k": 1.5}), "top_k must be a whole number"),
        (json!({"mirostat": 1}), "Unknown option: mirostat"),
        (
            json!({"temperature": "hot"}),
            "temperature must be a number",
        ),
        (
            json!({"presence_penalty": -2.5}),
            "presence_penalty must be between -2 and 2",
        ),
        (
            json!({"num_predict": -2}),
            "num_predict must be between -1 and 131072",
        ),
    ] {
        assert_eq!(
            err(svc.save_model(&json!({"model": m, "options": options}))),
            message
        );
    }
    assert_eq!(
        err(svc.save_model(&json!({"model": m, "options": [1]}))),
        "options must be an object"
    );
    assert_eq!(
        err(svc.save_model(&json!({"model": m, "think": "on"}))),
        "Thinking must be true or false"
    );
    assert_eq!(
        err(svc.save_model(&json!({"model": m, "reset": 1}))),
        "reset must be true or false"
    );
    assert_eq!(
        err(svc.save_model(&json!({"model": "../x"}))),
        "Invalid model name"
    );
    assert_eq!(err(svc.save_model(&json!({}))), "Invalid model name");
    assert_eq!(
        err(svc.save_model(&json!({"model": m, "extra": 1}))),
        "Unknown field: extra"
    );
    assert_eq!(svc.get().unwrap()["perModel"], json!({}), "nothing saved");

    let ok = svc
        .save_model(&json!({"model": m, "think": true, "options": {"temperature": 0.7}}))
        .unwrap();
    assert_eq!(
        ok["perModel"][m],
        json!({"think": true, "options": {"temperature": 0.7}})
    );
    let cleared = svc
        .save_model(&json!({"model": m, "options": {"temperature": null}}))
        .unwrap();
    assert_eq!(cleared["perModel"][m]["options"], json!({}));
    assert_eq!(cleared["perModel"][m]["think"], true, "thinking kept");
    // Setting an option never needs Ollama (LOCAL does not check the model here).
    assert!(fake.requests.lock().unwrap().is_empty());
}

#[test]
fn h4_effort_patches_preserve_independent_changes_and_level_resets() {
    let fake = fake();
    let data = TempDir::new();
    let svc = service(fake.addr, &data);
    let model = FIXTURE_MODEL;
    let patch = |value| {
        svc.save_model(&json!({"model": model, "effortPatch": value}))
            .unwrap()
    };
    patch(json!({"medium": {"lookups": 6}, "high": {"checks": 1}}));
    let saved = patch(json!({"medium": {"steps": 12}}));
    assert_eq!(
        saved["perModel"][model]["effort"],
        json!({
            "medium": {"lookups": 6, "steps": 12}, "high": {"checks": 1}
        })
    );
    let saved = patch(json!({"medium": null}));
    assert_eq!(
        saved["perModel"][model]["effort"],
        json!({"high": {"checks": 1}})
    );
    let saved = patch(json!({"high": null}));
    assert!(saved["perModel"][model].get("effort").is_none());
}

#[test]
fn h4_model_thinking_overrides_effort_until_reset() {
    let fake = fake();
    let data = TempDir::new();
    let svc = service(fake.addr, &data);
    let model = FIXTURE_MODEL;
    svc.save_model(
        &json!({"model": model, "effort": {"high": {"thinking": "plan"}}, "think": false}),
    )
    .unwrap();
    let bundle = |level: &str| {
        svc.model_details(model).unwrap()["effortLevels"]
            .as_array()
            .unwrap()
            .iter()
            .find(|bundle| bundle["effort"] == level)
            .unwrap()["thinking"]
            .clone()
    };
    assert_eq!(bundle("high"), "off");
    svc.save_model(&json!({"model": model, "think": true}))
        .unwrap();
    assert_eq!(bundle("low"), "on");
    let saved = svc
        .save_model(&json!({"model": model, "think": null}))
        .unwrap();
    assert!(saved["perModel"][model].get("think").is_none());
    assert_eq!(bundle("high"), "plan");
    assert_eq!(bundle("medium"), "recover");
}

#[test]
fn reset_clears_options_but_keeps_the_thinking_choice() {
    // LOCAL: settings.test.js "reset to recommended clears options but keeps the thinking
    // choice".
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let m = FIXTURE_MODEL;
    svc.save_model(
        &json!({"model": m, "think": true, "options": {"temperature": 0.3, "top_k": 10}}),
    )
    .unwrap();
    let r = svc.save_model(&json!({"model": m, "reset": true})).unwrap();
    assert_eq!(r["perModel"][m], json!({"think": true, "options": {}}));
    // No thinking choice yet: reset leaves none.
    let r = svc
        .save_model(&json!({"model": "plain:latest", "reset": true}))
        .unwrap();
    assert_eq!(r["perModel"]["plain:latest"], json!({"options": {}}));
}

/// The picker's pins live with the model's other choices: kept by the options reset, cleared by
/// unpinning, and nothing but true or false is taken.
#[test]
fn a_pinned_model_is_saved_kept_by_reset_and_unpinned() {
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let m = FIXTURE_MODEL;
    let s = svc
        .save_model(&json!({"model": m, "pinned": true}))
        .unwrap();
    assert_eq!(s["perModel"][m], json!({"options": {}, "pinned": true}));
    let s = svc.save_model(&json!({"model": m, "reset": true})).unwrap();
    assert_eq!(s["perModel"][m]["pinned"], true);
    let s = svc
        .save_model(&json!({"model": m, "pinned": false}))
        .unwrap();
    assert!(s["perModel"][m].get("pinned").is_none());
    assert_eq!(
        err(svc.save_model(&json!({"model": m, "pinned": "yes"}))),
        "Pinned must be true or false"
    );
}

/// Fit to this PC and the Generation settings write the same `num_ctx`: a manual edit takes
/// over from an accepted fit, and a fit accepted afterwards gives the manual value back.
#[test]
fn a_manual_context_survives_reapplying_and_resetting_a_fit() {
    use crate::models::fit::Change;
    let fake = fake();
    let dir = TempDir::new();
    let store = Arc::new(SettingsStore::open(&dir.0).unwrap());
    let svc = SettingsService::new(Arc::clone(&store), OllamaClient::new(fake.addr).unwrap());
    let m = FIXTURE_MODEL;
    let manual = |n: u64| {
        svc.save_model(&json!({"model": m, "options": {"num_ctx": n}}))
            .unwrap()
    };
    let apply = |context: u64| {
        let change = Change::ApplyModel {
            name: m.into(),
            context,
            gaming: Some(1024),
            fingerprint: r#"{"gpu":"g","models":"m","ollama":"1","ram":"1"}"#.into(),
            gpu: true,
        };
        change.validate().unwrap();
        change.save(&store).unwrap();
    };
    let context = || {
        let prefs = svc.get().unwrap()["perModel"][m].clone();
        (
            prefs["options"]["num_ctx"].as_u64(),
            prefs["pcFit"].is_null(),
        )
    };

    manual(4096);
    apply(8192);
    assert_eq!(context(), (Some(8192), false));
    // The edit takes over: the accepted fit, and its gaming size, are gone.
    manual(6144);
    assert_eq!(context(), (Some(6144), true));
    apply(16384);
    assert_eq!(context(), (Some(16384), false));
    Change::ResetModel { name: m.into() }.save(&store).unwrap();
    assert_eq!(context(), (Some(6144), true));
}

#[test]
fn per_model_choices_are_written_in_locals_order() {
    let fake = fake();
    let dir = TempDir::new();
    let store = Arc::new(SettingsStore::open(&dir.0).unwrap());
    let svc = SettingsService::new(Arc::clone(&store), OllamaClient::new(fake.addr).unwrap());
    svc.save_model(
        &json!({"model": "a:1", "think": true, "options": {"num_ctx": 4096, "temperature": 0.5}}),
    )
    .unwrap();
    // LOCAL assigns `options` before `think`, so a new entry lists options first.
    let text = std::fs::read_to_string(store.file()).unwrap();
    assert!(
        text.contains(
            "\"a:1\": {\n      \"options\": {\n        \"num_ctx\": 4096,\n        \"temperature\": 0.5\n      },\n      \"think\": true\n    }"
        ),
        "{text}"
    );
}

#[test]
fn model_details_show_what_the_model_tab_needs() {
    // LOCAL: settings.test.js "model details show what the Model tab needs" and "unknown
    // models have no recorded hash or budget".
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let model = svc.model_details(FIXTURE_MODEL).unwrap();
    eprintln!("DETAILS {model}");
    assert_eq!(model["quantization"], "Q4_K_S");
    assert_eq!(model["maxContext"], 131_072);
    assert_eq!(model["configuredContext"], 8192);
    assert_eq!(model["vision"], true);
    assert_eq!(model["tools"], false);
    assert_eq!(model["thinking"], true);
    assert_eq!(model["knownSha256"], Value::Null);
    assert_eq!(model["contextBudget"], Value::Null);
    assert_eq!(model["parameters"]["temperature"], 1.0);
    assert_eq!(model["parameters"]["top_k"], 64.0);
    assert_eq!(model["parameters"]["stop"], json!(["<turn|>"]));
    assert_eq!(
        model["cardDefaults"],
        json!({}),
        "the model sets all three itself"
    );
    assert_eq!(model["note"], Value::Null);

    let plain = svc.model_details("plain:latest").unwrap();
    assert_eq!(plain["knownSha256"], Value::Null);
    assert_eq!(plain["contextBudget"], Value::Null);
    assert_eq!(plain["configuredContext"], Value::Null);
    assert_eq!(plain["cardDefaults"], json!({}));
    assert_eq!(plain["thinking"], false);
    assert_eq!(
        svc.model_details("bad name"),
        Err("Invalid model name".to_owned())
    );
    assert_eq!(
        svc.model_details("gpt-oss:120b-cloud"),
        Err("Cloud models are not available in this app".to_owned())
    );
}

#[test]
fn loaded_models_and_unload_one_model_only() {
    // LOCAL: settings.test.js "unload sends keep_alive 0 for that one model only".
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let loaded = svc.loaded().unwrap();
    assert_eq!(
        loaded,
        json!([{"name": FIXTURE_MODEL, "size": 6_000_000_000u64, "sizeVram": 5_500_000_000u64,
            "contextLength": 8192, "expiresAt": "2026-12-09T15:00:00Z"}])
    );
    fake.requests.lock().unwrap().clear();
    assert_eq!(svc.unload(FIXTURE_MODEL), Ok(true));
    assert_eq!(
        *fake.requests.lock().unwrap(),
        [(
            "/api/generate".to_owned(),
            json!({"model": FIXTURE_MODEL, "keep_alive": 0})
        )]
    );
    assert_eq!(svc.unload("../x"), Err("Invalid model name".to_owned()));
}

#[test]
fn ollama_being_off_is_a_plain_error() {
    let addr = SocketAddr::from(([127, 0, 0, 1], 9)); // nothing listens on the discard port
    let dir = TempDir::new();
    let svc = service(addr, &dir);
    let e = svc.loaded().unwrap_err();
    eprintln!("OFF {e}");
    assert!(!e.is_empty());
    assert!(svc.model_details("plain:latest").is_err());
    assert!(svc.save(&json!({"model": "plain:latest"})).is_err());
    assert!(svc.get().is_ok(), "reading settings never needs Ollama");
}

#[test]
fn sampling_parameters_apply_unless_an_override_is_saved() {
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let details = svc.client.model_details(FIXTURE_MODEL).unwrap();
    let defaults = svc.store.get().unwrap();
    let setup = resolve_setup(&defaults, details.clone());
    assert!(setup.options.is_empty());
    assert_eq!(setup.details.parameters["temperature"], 1.0);
    assert_eq!(setup.context_limit, Some(8192));

    svc.save_model(&json!({"model": FIXTURE_MODEL, "options": {"temperature": 0.4}}))
        .unwrap();
    let saved = svc.store.get().unwrap();
    let setup = resolve_setup(&saved, details);
    assert_eq!(
        setup.options,
        json!({"temperature": 0.4}).as_object().unwrap().clone()
    );
    assert_eq!(setup.context_limit, Some(8192));
}

/// S1b: the models folder and LOCAL's data folder live in `settings.json` (they used to be only
/// in the page's localStorage), with an empty value meaning the default.
#[test]
fn folder_settings_are_saved_checked_and_reset_to_the_default() {
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    // S9: full folder paths look different on each system; the rules are the same.
    let models = crate::paths::MODELS_FOLDER_EXAMPLE;
    let local = if cfg!(windows) {
        r"E:\LOCAL\data"
    } else {
        "/srv/local/data"
    };
    let s = svc
        .save(&json!({"modelsFolder": format!("  {models}  "), "localDataFolder": local}))
        .unwrap();
    assert_eq!(s["modelsFolder"], models);
    assert_eq!(s["localDataFolder"], local);
    // Stored as Observatory's own keys, kept with the rest of the file.
    let stored = std::fs::read_to_string(dir.0.join("settings.json")).unwrap();
    assert!(
        stored.contains(&format!(r#""modelsFolder": {}"#, json!(models))),
        "{stored}"
    );
    assert_eq!(svc.get().unwrap()["modelsFolder"], models);

    for (body, error) in [
        (
            json!({"modelsFolder": "models"}),
            format!("Use a full folder path, such as {models}"),
        ),
        (
            json!({"modelsFolder": 7}),
            "Models folder must be text".to_owned(),
        ),
        (
            json!({"localDataFolder": "relative"}),
            format!(
                "Use a full folder path, such as {}",
                crate::paths::LOCAL_FOLDER_EXAMPLE
            ),
        ),
        (
            json!({"localDataFolder": "C:\\a\u{0}b"}),
            "That folder path is not valid".to_owned(),
        ),
    ] {
        assert_eq!(err(svc.save(&body)), error, "{body}");
    }
    assert_eq!(svc.get().unwrap()["modelsFolder"], models, "unchanged");

    let s = svc
        .save(&json!({"modelsFolder": "", "localDataFolder": "  "}))
        .unwrap();
    assert_eq!(s["modelsFolder"], "");
    assert_eq!(s["localDataFolder"], "");
}

/// A hand-edited folder setting that is not a full path is ignored (the default is used).
#[test]
fn a_hand_edited_bad_folder_setting_reads_as_the_default() {
    let fake = fake();
    let dir = TempDir::new();
    std::fs::create_dir_all(&dir.0).unwrap();
    std::fs::write(
        dir.0.join("settings.json"),
        r#"{"modelsFolder": "relative\\path", "localDataFolder": 5}"#,
    )
    .unwrap();
    let s = service(fake.addr, &dir).get().unwrap();
    assert_eq!(s["modelsFolder"], "");
    assert_eq!(s["localDataFolder"], "");
}

/// Read-only: details and loaded models of the real local Ollama. Never chats, loads or
/// unloads anything.
#[test]
#[ignore = "talks to the real Ollama on 127.0.0.1:11434 (read-only)"]
fn real_ollama_details_and_loaded() {
    let dir = TempDir::new();
    let svc = SettingsService::new(
        Arc::new(SettingsStore::open(&dir.0).unwrap()),
        OllamaClient::default_local(),
    );
    eprintln!("LOADED {:?}", svc.loaded());
    eprintln!("DEFAULT {:?}", svc.model_details(FIXTURE_MODEL));
}

// ---- S1a: settings.json itself (byte-order mark, damage, wrong shape, newer version) --------

fn copies(dir: &TempDir) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(&dir.0)
        .unwrap()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with("settings.damaged"))
        .collect();
    names.sort();
    names
}

#[test]
fn a_settings_file_with_a_byte_order_mark_keeps_its_values() {
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let mut bytes = b"\xEF\xBB\xBF".to_vec();
    bytes.extend_from_slice(br#"{"version": 1, "theme": "light", "systemPrompt": "Be brief."}"#);
    std::fs::write(dir.0.join("settings.json"), bytes).unwrap();
    let s = svc.get().unwrap();
    assert_eq!(s["theme"], "light");
    assert_eq!(s["systemPrompt"], "Be brief.");
    assert!(s.get("fileState").is_none(), "nothing wrong: {s}");
    svc.save(&json!({"showReasoning": true})).unwrap();
    assert_eq!(svc.get().unwrap()["theme"], "light");
    assert!(copies(&dir).is_empty());
}

#[test]
fn a_damaged_or_wrong_shape_settings_file_is_named_and_copied_before_the_reset() {
    let fake = fake();
    for (i, text) in ["{ not json", "[1,2]", r#"{"perModel": [], "theme": 3}"#]
        .into_iter()
        .enumerate()
    {
        let dir = TempDir::new();
        let svc = service(fake.addr, &dir);
        std::fs::write(dir.0.join("settings.json"), text).unwrap();
        let state = &svc.get().unwrap()["fileState"];
        assert!(
            state["problem"]
                .as_str()
                .unwrap()
                .contains("settings.damaged-"),
            "{i}: {state}"
        );
        assert_eq!(state["readOnly"], Value::Null);
        assert_eq!(
            state["folder"].as_str().unwrap(),
            dir.0.display().to_string()
        );
        svc.save(&json!({"theme": "dark"})).unwrap();
        let kept = copies(&dir);
        assert_eq!(kept.len(), 1, "{i}: {kept:?}");
        assert_eq!(std::fs::read_to_string(dir.0.join(&kept[0])).unwrap(), text);
        // Fixed: only the kept copy is mentioned now.
        let state = &svc.get().unwrap()["fileState"];
        assert_eq!(state["problem"], Value::Null);
        assert_eq!(state["setAside"], json!(kept));
    }
}

#[test]
fn a_settings_file_from_a_newer_version_is_read_but_every_save_is_refused() {
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let text = r#"{"version": 3, "theme": "dark", "perModel": {"x": []}, "newThing": true}"#;
    std::fs::write(dir.0.join("settings.json"), text).unwrap();
    let s = svc.get().unwrap();
    assert_eq!(s["theme"], "dark");
    assert!(
        s["fileState"]["readOnly"]
            .as_str()
            .unwrap()
            .contains("newer version")
    );
    let e = err(svc.save(&json!({"theme": "light"})));
    assert!(e.contains("read-only"), "{e}");
    assert_eq!(
        std::fs::read_to_string(dir.0.join("settings.json")).unwrap(),
        text
    );
    assert!(copies(&dir).is_empty());
}

/// S8b: the update choices are checked and saved key by key, each with its default; turning
/// "Allow an unsigned Ollama" on is refused here (it needs the native confirmation), off is not.
#[test]
fn s8b_updates_are_checked_and_saved_and_allow_unsigned_is_refused() {
    let fake = fake();
    let dir = TempDir::new();
    let svc = service(fake.addr, &dir);
    let s = svc.save(&json!({"updates": {"mode": "off"}})).unwrap();
    assert_eq!(s["updates"], json!({"mode": "off", "disclosed": false}));
    let s = svc.save(&json!({"updates": {"disclosed": true}})).unwrap();
    assert_eq!(
        s["updates"],
        json!({"mode": "off", "disclosed": true}),
        "the other key keeps its value"
    );
    let s = svc.save(&json!({"updates": {"mode": "download"}})).unwrap();
    assert_eq!(s["updates"]["mode"], "download");
    // Reset puts the default back.
    let s = svc.save(&json!({"updates": {"mode": "ask"}})).unwrap();
    assert_eq!(s["updates"]["mode"], "ask");
    for (body, message) in [
        (
            json!({"updates": {"mode": "always"}}),
            "Updates must be one of: ask, download, off",
        ),
        (
            json!({"updates": {"when": 1}}),
            "Unknown updates setting: when",
        ),
        (json!({"updates": "off"}), "updates must be an object"),
        (
            json!({"updates": {"disclosed": "yes"}}),
            "disclosed must be true or false",
        ),
    ] {
        assert_eq!(svc.save(&body).unwrap_err(), message, "{body}");
    }
    assert_eq!(
        svc.save(&json!({"localAi": {"allowUnsigned": true}}))
            .unwrap_err(),
        // S9: on Linux the switch doesn't exist, so the plain reason instead.
        crate::local_ai::fixed_refusal(crate::local_ai::ALLOW_UNSIGNED, true)
            .unwrap_or_else(|| crate::permissions::service::RAISE_UNSIGNED.to_owned())
    );
    let s = svc
        .save(&json!({"localAi": {"allowUnsigned": false}}))
        .unwrap();
    assert_eq!(s["localAi"]["allowUnsigned"], false);
}

/// Polish C: the model a reply uses when none is named (the side chat). One that can only
/// embed is passed over, as in the chat picker.
#[test]
fn an_embedding_only_model_is_never_the_default_reply_model() {
    let fake = FakeOllama::start(|req, s| match req.path.as_str() {
        "/api/tags" => json_reply(
            s,
            200,
            &json!({"models": [{"name": "embed:latest"}, {"name": "plain:latest"}]}),
        ),
        "/api/show" => match req.body["model"].as_str().unwrap_or("") {
            "embed:latest" => json_reply(s, 200, &json!({"capabilities": ["embedding"]})),
            "plain:latest" => json_reply(s, 200, &json!({"capabilities": ["completion"]})),
            _ => json_reply(s, 404, &json!({"error": "not found"})),
        },
        _ => json_reply(s, 404, &json!({})),
    });
    let client = OllamaClient::new(fake.addr).unwrap();
    let dir = TempDir::new();
    let store = SettingsStore::open(&dir.0).unwrap();
    let pick = |saved: &str, installed: &[&str]| {
        let settings = store.update(|s| s.set("model", saved)).unwrap();
        let names: Vec<String> = installed.iter().map(|n| (*n).to_owned()).collect();
        model_for_settings(
            &settings,
            || {
                let mut list = client.list_models()?;
                list.retain(|model| names.contains(&model.name));
                Ok(list)
            },
            |name| client.model_details(name),
        )
    };
    let both = ["embed:latest", "plain:latest"];
    assert_eq!(pick("", &both).unwrap(), "plain:latest");
    assert_eq!(pick("embed:latest", &both).unwrap(), "plain:latest");
    assert_eq!(pick("plain:latest", &both).unwrap(), "plain:latest");
    // One whose details can't be read is used as saved: unknown can chat.
    assert_eq!(pick("gone:latest", &both).unwrap(), "gone:latest");
    assert!(
        pick("", &["embed:latest"])
            .unwrap_err()
            .contains("only make embeddings")
    );
    assert_eq!(pick("", &[]).unwrap_err(), "Install a model first");
}
