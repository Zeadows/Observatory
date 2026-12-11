//! S12b: personalisation. Checks everything Settings › Appearance, the "Edit appearance" mode
//! and app profiles save, and reads and writes theme and profile files.
//!
//! This module is the source of truth: the page only ever shows and previews; a value reaches
//! `settings.json` (or a file) only after it passed here, and stored values are checked again
//! on every read ([`clean`]), so a hand-edited file can't slip anything past the page.
//!
//! - **Tokens** (the custom theme): only the design tokens in [`TOKENS`] (the ones
//!   `app/ui/js/appearance.js` offers; a test keeps the two lists equal). A colour must be
//!   `#rgb`, `#rrggbb` or `rgb(r, g, b)` and is stored as `#rrggbb`: nothing else (no `url(`,
//!   no `var(`, no expressions, no transparency) is a colour. A size is a number of pixels
//!   inside the token's bounds, stored as `"<n>px"`.
//! - **Custom CSS** (off by default): at most [`MAX_CSS_BYTES`]; refused when, after comments
//!   and CSS escapes are undone, it holds `@import`, `url(` or another way to load something
//!   ([`check_custom_css`]). The page applies it as a constructed stylesheet (the CSP blocks
//!   `<style>` elements), and the CSP's `img-src`/`font-src` would block a load anyway.
//! - **Themes as files** and **profiles as files**: known keys only, the same checks as a save,
//!   and a size cap; a refused file gets one plain reason.
//! - **Profiles** never change permissions: `mode`, the allowed folders, lookups, "Ask before
//!   each lookup", Local AI and updates are simply not part of a profile ([`PROFILE_REFUSED`]).
//!   Applying one goes through the normal save (so its checks run again) and hands back what
//!   undoes it in one step.

use crate::data::picker::{ChosenFolders, FolderPicker, Purpose, check_chosen, title_for};
use crate::settings::service::{boolean, interface_changes, interface_label, only_keys};
use observatory_chats::{INTERFACE_CHOICES, INTERFACE_SWITCHES, now_iso, write_atomic};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Every theme the `theme` setting may hold: `system` follows the system's light or dark,
/// the others are the presets in `css/tokens.css`.
pub const THEMES: [&str; 6] = [
    "system",
    "dark",
    "light",
    "midnight",
    "high-contrast",
    "warm",
];
/// The presets a custom theme can start from (every theme but `system`).
pub const PRESETS: [&str; 5] = ["dark", "light", "midnight", "high-contrast", "warm"];

/// What kind of value a token takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Colour,
    /// Pixels, from the first to the second number.
    Px(f64, f64),
}

/// The tokens a custom theme may set: `(name, kind, label)`. The six main colours come first.
pub const TOKENS: [(&str, Kind, &str); 33] = [
    ("--accent", Kind::Colour, "Accent"),
    ("--bg", Kind::Colour, "Background"),
    ("--surface", Kind::Colour, "Panels"),
    ("--text", Kind::Colour, "Text"),
    ("--muted", Kind::Colour, "Muted text"),
    ("--border", Kind::Colour, "Borders"),
    ("--text-2", Kind::Colour, "Secondary text"),
    ("--surface-2", Kind::Colour, "Raised panels"),
    ("--on-accent", Kind::Colour, "Text on the accent"),
    ("--bg-titlebar", Kind::Colour, "Top bar"),
    ("--bg-sidebar", Kind::Colour, "Sidebar"),
    ("--bg-composer", Kind::Colour, "Message box"),
    ("--bg-hover", Kind::Colour, "Under the pointer"),
    ("--bg-selected", Kind::Colour, "Selected"),
    ("--bg-chip-hover", Kind::Colour, "Chip under the pointer"),
    ("--ok", Kind::Colour, "Good"),
    ("--warn", Kind::Colour, "Warning"),
    ("--bad", Kind::Colour, "Error"),
    ("--sidebar-w", Kind::Px(200.0, 420.0), "Sidebar width"),
    (
        "--sidebar-item-h",
        Kind::Px(26.0, 48.0),
        "Sidebar row height",
    ),
    ("--sidebar-pad", Kind::Px(0.0, 24.0), "Sidebar padding"),
    ("--nav-icon", Kind::Px(14.0, 26.0), "Icon size"),
    ("--chip-h", Kind::Px(24.0, 40.0), "Chip height"),
    ("--chip-pad", Kind::Px(4.0, 20.0), "Chip padding"),
    ("--r-chip", Kind::Px(0.0, 999.0), "Chip rounding"),
    ("--r-composer", Kind::Px(0.0, 32.0), "Message box rounding"),
    ("--composer-pad", Kind::Px(4.0, 24.0), "Message box padding"),
    ("--send-size", Kind::Px(28.0, 44.0), "Send button size"),
    ("--msg-size", Kind::Px(12.0, 24.0), "Message text size"),
    ("--msg-gap", Kind::Px(8.0, 48.0), "Space between messages"),
    ("--bubble-r", Kind::Px(0.0, 28.0), "Bubble rounding"),
    ("--panel-w", Kind::Px(280.0, 480.0), "Panel width"),
    (
        "--composer-max-h",
        Kind::Px(160.0, 600.0),
        "Message box height limit",
    ),
];

/// Custom CSS may be at most 64 KB.
pub const MAX_CSS_BYTES: usize = 64 * 1024;
/// A theme file may be at most 32 KB, a profile file 64 KB.
pub const MAX_THEME_FILE: u64 = 32 * 1024;
pub const MAX_PROFILE_FILE: u64 = 64 * 1024;
/// At most this many saved themes and saved profiles.
pub const MAX_SAVED: usize = 24;
/// A theme or profile name: 1 to 60 characters.
pub const MAX_NAME: usize = 60;
const MAX_DESCRIPTION: usize = 200;

/// The keys a profile may set. Everything else is refused (with [`PROFILE_REFUSED`] for the
/// ones that touch permissions).
pub const PROFILE_KEYS: [&str; 4] = ["theme", "showReasoning", "interface", "appearance"];
/// Keys a profile may never hold: permissions, Developer mode and what reaches the network.
pub const PROFILE_REFUSED: [&str; 9] = [
    "mode",
    "allowedFolders",
    "maxLookups",
    "askBeforeLookup",
    "editApproval",
    "localAi",
    "updates",
    "model",
    "systemPrompt",
];

// ---- colours and contrast ------------------------------------------------------------------

/// Parses a colour the strict way: `#rgb`, `#rrggbb`, or `rgb(r, g, b)` / `rgb(r g b)` with
/// whole numbers 0–255. Anything else (names, `var(`, `url(`, transparency, expressions) is
/// refused.
pub fn parse_colour(text: &str) -> Option<[u8; 3]> {
    let t = text.trim();
    if t.len() > 32 {
        return None;
    }
    if let Some(hex) = t.strip_prefix('#') {
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let digit = |i: usize, n: usize| u8::from_str_radix(&hex[i..i + n], 16).ok();
        return match hex.len() {
            3 => Some([digit(0, 1)? * 17, digit(1, 1)? * 17, digit(2, 1)? * 17]),
            6 => Some([digit(0, 2)?, digit(2, 2)?, digit(4, 2)?]),
            _ => None,
        };
    }
    let inner = t
        .strip_prefix("rgb(")
        .or_else(|| t.strip_prefix("RGB("))?
        .strip_suffix(')')?;
    let parts: Vec<&str> = if inner.contains(',') {
        inner.split(',').map(str::trim).collect()
    } else {
        inner.split_whitespace().collect()
    };
    if parts.len() != 3 {
        return None;
    }
    let mut out = [0u8; 3];
    for (slot, part) in out.iter_mut().zip(&parts) {
        if part.is_empty() || part.len() > 3 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *slot = part.parse::<u8>().ok()?;
    }
    Some(out)
}

/// A colour as stored: `#rrggbb`, lower case.
pub fn hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// WCAG relative luminance.
fn luminance(c: [u8; 3]) -> f64 {
    let lin = |v: u8| {
        let s = f64::from(v) / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

/// WCAG contrast ratio, 1 to 21.
pub fn contrast_ratio(a: [u8; 3], b: [u8; 3]) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// AA for normal text.
pub const AA_TEXT: f64 = 4.5;

/// The text-on-background pairs checked for readability: `(text, background)`.
pub const READABILITY_PAIRS: [(&str, &str); 14] = [
    ("--text", "--bg"),
    ("--text", "--surface"),
    ("--text", "--surface-2"),
    ("--text", "--bg-sidebar"),
    ("--text", "--bg-titlebar"),
    ("--text", "--bg-composer"),
    ("--text-2", "--bg"),
    ("--text-2", "--surface"),
    ("--muted", "--bg"),
    ("--muted", "--surface"),
    ("--muted", "--bg-sidebar"),
    ("--accent", "--bg"),
    ("--accent", "--surface"),
    ("--on-accent", "--accent"),
];

/// The colour tokens of each preset, read from `css/tokens.css` (the dark block, then the
/// preset's own block on top), with `var(--x)` followed.
pub fn preset_colours(preset: &str) -> HashMap<String, String> {
    const CSS: &str = include_str!("../../../ui/css/tokens.css");
    let mut out = css_block(CSS, ":root {");
    if preset != "dark" {
        out.extend(css_block(CSS, &format!(":root[data-theme=\"{preset}\"]")));
    }
    out
}

/// The custom properties of the first `{ … }` after `selector`.
fn css_block(css: &str, selector: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(at) = css.find(selector) else {
        return out;
    };
    let from = at + selector.len() - usize::from(selector.ends_with('{'));
    let Some(open) = css[from..].find('{').map(|i| from + i) else {
        return out;
    };
    let Some(close) = css[open..].find('}').map(|i| open + i) else {
        return out;
    };
    // Comments out first (they hold colons and semicolons of their own).
    let mut body = String::new();
    let mut rest = &css[open + 1..close];
    while let Some(start) = rest.find("/*") {
        body.push_str(&rest[..start]);
        rest = rest[start..]
            .find("*/")
            .map_or("", |end| &rest[start + end + 2..]);
    }
    body.push_str(rest);
    for decl in body.split(';') {
        if let Some((k, v)) = decl.trim().split_once(':')
            && k.trim().starts_with("--")
        {
            out.insert(k.trim().to_owned(), v.trim().to_owned());
        }
    }
    out
}

/// A token's colour in `theme` (custom tokens over the preset), following `var(--x)`.
fn resolve(theme: &HashMap<String, String>, token: &str) -> Option<[u8; 3]> {
    let mut name = token.to_owned();
    for _ in 0..6 {
        let v = theme.get(&name)?;
        match v.strip_prefix("var(").and_then(|r| r.strip_suffix(')')) {
            Some(next) => name = next.trim().to_owned(),
            None => return parse_colour(v),
        }
    }
    None
}

fn token_label(name: &str) -> &'static str {
    match name {
        "--surface-2" => "raised panels",
        "--bg-sidebar" => "the sidebar",
        "--bg-titlebar" => "the top bar",
        "--bg-composer" => "the message box",
        _ => TOKENS
            .iter()
            .find(|(n, ..)| *n == name)
            .map_or("a colour", |(_, _, l)| l),
    }
}

/// Readability warnings for a custom theme on `base`: each text/background pair under AA that
/// the theme's own tokens touch, as a plain sentence. Warnings never block anything.
pub fn readability_warnings(base: &str, tokens: &Map<String, Value>) -> Vec<String> {
    let mut theme = preset_colours(base);
    for (k, v) in tokens {
        if let Some(s) = v.as_str() {
            theme.insert(k.clone(), s.to_owned());
        }
    }
    let mut out = Vec::new();
    for (fg, bg) in READABILITY_PAIRS {
        if !tokens.contains_key(fg) && !tokens.contains_key(bg) {
            continue;
        }
        if let (Some(a), Some(b)) = (resolve(&theme, fg), resolve(&theme, bg)) {
            let r = contrast_ratio(a, b);
            if r < AA_TEXT {
                let fg_label = token_label(fg);
                out.push(format!(
                    "{}{} on {} is hard to read ({:.1}:1; at least 4.5:1 is needed).",
                    fg_label[..1].to_uppercase(),
                    &fg_label[1..],
                    token_label(bg).to_lowercase(),
                    (r * 10.0).floor() / 10.0
                ));
            }
        }
    }
    out
}

// ---- checking values -----------------------------------------------------------------------

fn token_spec(name: &str) -> Option<&'static (&'static str, Kind, &'static str)> {
    TOKENS.iter().find(|(n, ..)| *n == name)
}

/// Checks one token value; returns it as stored.
pub fn token_value(name: &str, value: &Value) -> Result<String, String> {
    let Some((_, kind, label)) = token_spec(name) else {
        return Err(format!("{name} is not a setting a theme can change"));
    };
    match *kind {
        Kind::Colour => value
            .as_str()
            .and_then(parse_colour)
            .map(hex)
            .ok_or_else(|| format!("{label} is not a colour: use #rrggbb or rgb(r, g, b)")),
        Kind::Px(min, max) => {
            let n = match value {
                Value::Number(n) => n.as_f64(),
                Value::String(s) => {
                    let t = s.trim();
                    let t = t.strip_suffix("px").unwrap_or(t);
                    (!t.is_empty()
                        && t.len() <= 8
                        && t.bytes().all(|b| b.is_ascii_digit() || b == b'.'))
                    .then(|| t.parse::<f64>().ok())
                    .flatten()
                }
                _ => None,
            }
            .filter(|n| n.is_finite())
            .ok_or_else(|| format!("{label} must be a number of pixels"))?;
            if n < min || n > max {
                return Err(format!("{label} must be between {min} and {max} pixels"));
            }
            let n = (n * 10.0).round() / 10.0;
            Ok(if n.fract() == 0.0 {
                format!("{}px", n as i64)
            } else {
                format!("{n}px")
            })
        }
    }
}

/// Checks a token map; returns it as stored (canonical values, the order of [`TOKENS`]).
pub fn tokens_value(value: &Value) -> Result<Map<String, Value>, String> {
    let Some(o) = value.as_object() else {
        return Err("The theme's tokens must be an object".to_owned());
    };
    let mut checked = HashMap::new();
    for (k, v) in o {
        checked.insert(k.as_str(), token_value(k, v)?);
    }
    let mut out = Map::new();
    for (name, ..) in TOKENS {
        if let Some(v) = checked.remove(name) {
            out.insert(name.to_owned(), Value::String(v));
        }
    }
    Ok(out)
}

/// A theme or profile name: 1 to 60 characters, no control characters. Returns it trimmed.
pub fn name_value(value: Option<&Value>, what: &str) -> Result<String, String> {
    let Some(s) = value.and_then(Value::as_str) else {
        return Err(format!("The {what} needs a name"));
    };
    let s = s.trim();
    if s.is_empty() {
        return Err(format!("The {what} needs a name"));
    }
    if s.chars().count() > MAX_NAME {
        return Err(format!(
            "The {what}'s name is too long (max {MAX_NAME} characters)"
        ));
    }
    if s.chars().any(char::is_control) {
        return Err(format!(
            "The {what}'s name has characters that can't be shown"
        ));
    }
    Ok(s.to_owned())
}

/// Undoes CSS comments and escapes and lower-cases the rest, so a disguised `url(` or
/// `@import` is seen for what it is. Comment markers inside quoted strings are plain text,
/// as in real CSS, so `"/*"` can't hide what follows it.
fn css_plain(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let chars: Vec<char> = css.chars().collect();
    let mut quote: Option<char> = None;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            // An unescaped newline ends a string too (CSS treats it as a bad string).
            if c == q || c == '\n' {
                quote = None;
            }
        } else if c == '"' || c == '\'' {
            quote = Some(c);
        }
        if quote.is_none() && c == '/' && chars.get(i + 1) == Some(&'*') {
            // A comment: skipped (an unclosed one runs to the end, as in CSS).
            i += 2;
            while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            i += 2;
            continue;
        }
        if c == '\\' {
            let mut j = i + 1;
            let mut digits = String::new();
            while j < chars.len() && digits.len() < 6 && chars[j].is_ascii_hexdigit() {
                digits.push(chars[j]);
                j += 1;
            }
            if !digits.is_empty() {
                if j < chars.len() && chars[j].is_whitespace() {
                    j += 1;
                }
                let decoded = u32::from_str_radix(&digits, 16)
                    .ok()
                    .and_then(char::from_u32)
                    .unwrap_or('\u{fffd}');
                out.extend(decoded.to_lowercase());
                i = j;
                continue;
            }
            match chars.get(i + 1) {
                Some('\n') => i += 2,
                Some(&next) => {
                    out.extend(next.to_lowercase());
                    i += 2;
                }
                None => i += 1,
            }
            continue;
        }
        out.extend(c.to_lowercase());
        i += 1;
    }
    out
}

/// What custom CSS may never contain, after [`css_plain`]: each with the plain reason.
const CSS_REFUSED: [(&str, &str); 8] = [
    ("@import", "@import (it loads another stylesheet)"),
    ("url(", "url(…) (it loads a file or a web address)"),
    ("image-set(", "image-set(…) (it loads pictures)"),
    ("image(", "image(…) (it loads pictures)"),
    ("src(", "src(…) (it loads a file)"),
    ("expression(", "expression(…)"),
    ("-moz-binding", "-moz-binding"),
    ("@namespace", "@namespace"),
];

/// True when the old IE `behavior:` property is used as a property in its own right, so
/// `scroll-behavior` and `overscroll-behavior` stay allowed. `squeezed` has no whitespace.
fn uses_behavior_property(squeezed: &str) -> bool {
    squeezed.match_indices("behavior:").any(|(at, _)| {
        !squeezed[..at]
            .chars()
            .next_back()
            .is_some_and(|p| p == '-' || p == '_' || p.is_alphanumeric())
    })
}

/// Checks custom CSS: at most 64 KB, and nothing that could load anything.
pub fn check_custom_css(css: &str) -> Result<(), String> {
    if css.len() > MAX_CSS_BYTES {
        return Err(format!(
            "Custom CSS is too long ({} KB; at most 64 KB)",
            css.len().div_ceil(1024)
        ));
    }
    if css.contains('\0') {
        return Err("Custom CSS has a character that can't be used (a null)".to_owned());
    }
    let plain = css_plain(css);
    let squeezed: String = plain.chars().filter(|c| !c.is_whitespace()).collect();
    for (needle, what) in CSS_REFUSED {
        if plain.contains(needle) || squeezed.contains(needle) {
            return Err(format!(
                "Custom CSS can't load anything, so it can't use {what}. Remove it and try again."
            ));
        }
    }
    if uses_behavior_property(&squeezed) {
        return Err(
            "Custom CSS can't use the old behavior property. Remove it and try again.".to_owned(),
        );
    }
    Ok(())
}

/// Checks a theme `{ name, base, tokens }` (in a file, the wrapper keys too). Returns it as
/// stored.
pub fn theme_item(value: &Value, in_file: bool) -> Result<Value, String> {
    let Some(o) = value.as_object() else {
        return Err("A theme must be a JSON object".to_owned());
    };
    let mut allowed = vec!["name", "base", "tokens"];
    if in_file {
        allowed.extend(["observatory", "version"]);
        if o.get("observatory").and_then(Value::as_str) != Some("theme") {
            return Err("This is not an Observatory theme file".to_owned());
        }
        if o.get("version").and_then(Value::as_u64) != Some(1) {
            return Err(
                "This theme file is from a newer Observatory (or its version is missing)"
                    .to_owned(),
            );
        }
    }
    only_keys(o, &allowed)?;
    let name = name_value(o.get("name"), "theme")?;
    let base = o.get("base").and_then(Value::as_str).unwrap_or("");
    if !PRESETS.contains(&base) {
        return Err(format!(
            "The theme's base must be one of: {}",
            PRESETS.join(", ")
        ));
    }
    let tokens = tokens_value(o.get("tokens").unwrap_or(&json!({})))?;
    Ok(json!({ "name": name, "base": base, "tokens": tokens }))
}

/// Checks the settings a profile holds; returns them as stored. Permission keys are refused
/// with the reason; `appearance` may hold only `tokens`.
pub fn profile_settings(value: &Value) -> Result<Value, String> {
    let Some(o) = value.as_object() else {
        return Err("A profile's settings must be an object".to_owned());
    };
    if let Some(k) = o.keys().find(|k| PROFILE_REFUSED.contains(&k.as_str())) {
        return Err(format!(
            "A profile can't change {k}: profiles never touch permissions, Developer mode, the model, your instructions or what reaches the internet"
        ));
    }
    only_keys(o, &PROFILE_KEYS)?;
    let mut out = Map::new();
    if let Some(v) = o.get("theme") {
        if !v.as_str().is_some_and(|t| THEMES.contains(&t)) {
            return Err(format!("Theme must be one of: {}", THEMES.join(", ")));
        }
        out.insert("theme".to_owned(), v.clone());
    }
    if let Some(v) = o.get("showReasoning") {
        out.insert(
            "showReasoning".to_owned(),
            Value::Bool(boolean(v, "Show reasoning")?),
        );
    }
    if let Some(v) = o.get("interface") {
        let mut ui = Map::new();
        for (k, v) in interface_changes(v)? {
            ui.insert(k, v.to_serde_json());
        }
        out.insert("interface".to_owned(), Value::Object(ui));
    }
    if let Some(v) = o.get("appearance") {
        let Some(a) = v.as_object() else {
            return Err("A profile's appearance must be an object".to_owned());
        };
        only_keys(a, &["tokens"])?;
        let tokens = tokens_value(a.get("tokens").unwrap_or(&json!({})))?;
        out.insert("appearance".to_owned(), json!({ "tokens": tokens }));
    }
    Ok(Value::Object(out))
}

/// Checks a profile `{ name, description?, settings }` (in a file, the wrapper keys too).
pub fn profile_item(value: &Value, in_file: bool) -> Result<Value, String> {
    let Some(o) = value.as_object() else {
        return Err("A profile must be a JSON object".to_owned());
    };
    let mut allowed = vec!["name", "description", "settings"];
    if in_file {
        allowed.extend(["observatory", "version"]);
        if o.get("observatory").and_then(Value::as_str) != Some("profile") {
            return Err("This is not an Observatory profile file".to_owned());
        }
        if o.get("version").and_then(Value::as_u64) != Some(1) {
            return Err(
                "This profile file is from a newer Observatory (or its version is missing)"
                    .to_owned(),
            );
        }
    }
    only_keys(o, &allowed)?;
    let name = name_value(o.get("name"), "profile")?;
    if BUILT_IN.iter().any(|p| p.name.eq_ignore_ascii_case(&name)) {
        return Err(format!(
            "\"{name}\" is the name of a built-in profile. Choose another name."
        ));
    }
    let description = match o.get("description") {
        None => String::new(),
        Some(v) => {
            let s = v
                .as_str()
                .ok_or("A profile's description must be text")?
                .trim();
            if s.chars().count() > MAX_DESCRIPTION || s.chars().any(char::is_control) {
                return Err(format!(
                    "A profile's description must be plain text of at most {MAX_DESCRIPTION} characters"
                ));
            }
            s.to_owned()
        }
    };
    let settings = profile_settings(o.get("settings").unwrap_or(&json!({})))?;
    Ok(json!({ "name": name, "description": description, "settings": settings }))
}

/// A list of saved themes or profiles: at most [`MAX_SAVED`], each checked, names unique.
fn saved_list(
    value: &Value,
    what: &str,
    check: fn(&Value, bool) -> Result<Value, String>,
) -> Result<Vec<Value>, String> {
    let Some(list) = value.as_array() else {
        return Err(format!("The saved {what}s must be a list"));
    };
    if list.len() > MAX_SAVED {
        return Err(format!("At most {MAX_SAVED} {what}s can be saved"));
    }
    let mut out: Vec<Value> = Vec::new();
    for item in list {
        let item = check(item, false)?;
        let name = item["name"].as_str().unwrap_or_default();
        if out.iter().any(|o| {
            o["name"]
                .as_str()
                .is_some_and(|n| n.eq_ignore_ascii_case(name))
        }) {
            return Err(format!(
                "Two {what}s are called \"{name}\". Names must differ."
            ));
        }
        out.push(item);
    }
    Ok(out)
}

/// The keys of the stored `appearance` object, with their defaults.
pub fn appearance_defaults() -> Map<String, Value> {
    let mut o = Map::new();
    o.insert("tokens".to_owned(), json!({}));
    o.insert("themeName".to_owned(), json!(""));
    o.insert("customCss".to_owned(), json!(""));
    o.insert("customCssOn".to_owned(), json!(false));
    o.insert("themes".to_owned(), json!([]));
    o.insert("profiles".to_owned(), json!([]));
    o
}

/// Checks one key of a partial `appearance` change; returns its stored value.
fn appearance_key(key: &str, v: &Value) -> Result<Value, String> {
    Ok(match key {
        "tokens" => Value::Object(tokens_value(v)?),
        "themeName" => {
            if v.as_str() == Some("") {
                json!("")
            } else {
                json!(name_value(Some(v), "theme")?)
            }
        }
        "customCss" => {
            let s = v.as_str().ok_or("Custom CSS must be text")?;
            check_custom_css(s)?;
            json!(s)
        }
        "customCssOn" => json!(boolean(v, "Use custom CSS")?),
        "themes" => Value::Array(saved_list(v, "theme", theme_item)?),
        "profiles" => Value::Array(saved_list(v, "profile", profile_item)?),
        _ => return Err(format!("Unknown appearance setting: {key}")),
    })
}

/// Checks a partial `appearance` change from the page: known keys, each checked.
pub fn appearance_changes(value: &Value) -> Result<Vec<(String, Value)>, String> {
    let Some(o) = value.as_object() else {
        return Err("appearance must be an object".to_owned());
    };
    o.iter()
        .map(|(k, v)| Ok((k.clone(), appearance_key(k, v)?)))
        .collect()
}

/// The stored `appearance` object, checked again (a hand-edited file): every key present; a
/// value that fails its check falls back to its default (one bad token drops only itself; bad
/// custom CSS is dropped and switched off).
pub fn clean(raw: &Value) -> Value {
    let mut out = appearance_defaults();
    let Some(o) = raw.as_object() else {
        return Value::Object(out);
    };
    for (key, default) in appearance_defaults() {
        let Some(v) = o.get(&key) else { continue };
        let value = match key.as_str() {
            "tokens" => v.as_object().map(|t| {
                let mut kept = Map::new();
                for (name, ..) in TOKENS {
                    if let Some(ok) = t.get(name).and_then(|x| token_value(name, x).ok()) {
                        kept.insert(name.to_owned(), Value::String(ok));
                    }
                }
                Value::Object(kept)
            }),
            "themes" | "profiles" => v.as_array().map(|list| {
                let check = if key == "themes" {
                    theme_item
                } else {
                    profile_item
                };
                let mut kept: Vec<Value> = Vec::new();
                for item in list.iter().take(MAX_SAVED) {
                    if let Ok(item) = check(item, false)
                        && !kept.iter().any(|k| k["name"] == item["name"])
                    {
                        kept.push(item);
                    }
                }
                Value::Array(kept)
            }),
            _ => appearance_key(&key, v).ok(),
        };
        out.insert(key, value.unwrap_or(default));
    }
    if out["customCss"] == json!("") {
        out.insert("customCssOn".to_owned(), json!(false));
    }
    Value::Object(out)
}

// ---- profiles ------------------------------------------------------------------------------

/// A built-in profile.
pub struct BuiltIn {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// Advice the profile can't set itself (a profile never chooses the model).
    pub tip: &'static str,
    pub settings: fn() -> Value,
}

/// Every interface choice at its default, and no custom tokens: the "Standard" profile.
fn standard() -> Value {
    let mut ui = Map::new();
    for (k, _, d) in INTERFACE_CHOICES {
        ui.insert(k.to_owned(), json!(d));
    }
    for (k, d) in INTERFACE_SWITCHES {
        ui.insert(k.to_owned(), json!(d));
    }
    json!({ "theme": "system", "showReasoning": false, "interface": ui, "appearance": { "tokens": {} } })
}

pub const BUILT_IN: [BuiltIn; 5] = [
    BuiltIn {
        id: "standard",
        name: "Standard",
        description: "Observatory as it comes: every appearance and interface choice back to its default.",
        tip: "",
        settings: standard,
    },
    BuiltIn {
        id: "beginner",
        name: "Beginner",
        description: "Larger text, roomy spacing, the key hint shown, fewer controls in the message box and Labs hidden.",
        tip: "",
        settings: || {
            json!({
                "showReasoning": false,
                "interface": {
                    "textSize": "large", "density": "comfortable", "composerHint": true, "sendKey": "enter",
                    "chipThinking": false, "chipContext": false, "monitorStrip": false, "sidebarStart": "open",
                    "lineSpacing": "relaxed", "showLabs": false
                }
            })
        },
    },
    BuiltIn {
        id: "coder",
        name: "Coder",
        description: "Dark, compact and wide, Ctrl+Enter sends (so Enter starts a new line), reasoning shown and the Monitor strip on.",
        tip: "",
        settings: || {
            json!({
                "theme": "dark",
                "showReasoning": true,
                "interface": {
                    "density": "compact", "chatWidth": "wide", "sendKey": "ctrl-enter", "colourCode": true,
                    "renderMaths": true, "monitorStrip": true, "stripPlace": "top", "chipContext": true, "chipThinking": true
                }
            })
        },
    },
    BuiltIn {
        id: "writer",
        name: "Writer",
        description: "The warm theme, a serif font, relaxed lines at a comfortable width, and a quiet message box.",
        tip: "",
        settings: || {
            json!({
                "theme": "warm",
                "showReasoning": false,
                "interface": {
                    "fontFamily": "georgia", "lineSpacing": "relaxed", "textSize": "large", "chatWidth": "comfortable",
                    "monitorStrip": false, "chipContext": false, "sidebarStart": "folded"
                }
            })
        },
    },
    BuiltIn {
        id: "low-power",
        name: "Low power",
        description: "Less work for the PC: no animations, the Monitor strip off, and no maths drawing or code colouring.",
        tip: "Use a small model (about 1 to 4 billion parameters) in the model picker: it needs less memory and power.",
        settings: || {
            json!({
                "interface": {
                    "motion": "reduced", "monitorStrip": false, "renderMaths": false, "colourCode": false
                }
            })
        },
    },
];

/// The built-in profiles for the page.
pub fn built_in_json() -> Value {
    Value::Array(
        BUILT_IN
            .iter()
            .map(|p| {
                json!({
                    "id": p.id, "name": p.name, "description": p.description,
                    "tip": p.tip, "settings": (p.settings)(), "builtIn": true,
                })
            })
            .collect(),
    )
}

/// Which profile the page means: `{ builtIn: "<id>" }` or a full profile (checked).
pub fn profile_from_request(value: &Value) -> Result<Value, String> {
    if let Some(id) = value.get("builtIn") {
        let p = BUILT_IN
            .iter()
            .find(|p| Some(p.id) == id.as_str())
            .ok_or("There is no built-in profile by that name")?;
        return Ok(json!({ "name": p.name, "tip": p.tip, "settings": (p.settings)() }));
    }
    profile_item(value, false)
}

/// What applying a profile would do, against the settings the page sees (`current`): the
/// changes (`{ key, label, from, to }`), the partial save that applies them, and the partial
/// save that undoes them.
pub struct Plan {
    pub changes: Vec<Value>,
    pub apply: Map<String, Value>,
    pub undo: Map<String, Value>,
}

fn label_of(key: &str) -> String {
    match key {
        "theme" => "Theme".to_owned(),
        "showReasoning" => "Show the model’s reasoning".to_owned(),
        "tokens" => "Custom colours and sizes".to_owned(),
        k => interface_label(k).to_owned(),
    }
}

/// Plans `settings` (a checked profile's settings) over `current`.
pub fn plan(current: &Value, settings: &Value) -> Plan {
    let mut plan = Plan {
        changes: Vec::new(),
        apply: Map::new(),
        undo: Map::new(),
    };
    let change = |key: &str, from: &Value, to: &Value| json!({ "key": key, "label": label_of(key), "from": from, "to": to });
    for key in ["theme", "showReasoning"] {
        if let Some(to) = settings.get(key) {
            let from = current.get(key).cloned().unwrap_or(Value::Null);
            if &from != to {
                plan.changes.push(change(key, &from, to));
                plan.apply.insert(key.to_owned(), to.clone());
                plan.undo.insert(key.to_owned(), from);
            }
        }
    }
    if let Some(ui) = settings.get("interface").and_then(Value::as_object) {
        let (mut apply, mut undo) = (Map::new(), Map::new());
        for (k, to) in ui {
            let from = current["interface"].get(k).cloned().unwrap_or(Value::Null);
            if &from != to {
                plan.changes.push(change(k, &from, to));
                apply.insert(k.clone(), to.clone());
                undo.insert(k.clone(), from);
            }
        }
        if !apply.is_empty() {
            plan.apply
                .insert("interface".to_owned(), Value::Object(apply));
            plan.undo
                .insert("interface".to_owned(), Value::Object(undo));
        }
    }
    if let Some(to) = settings.get("appearance").and_then(|a| a.get("tokens")) {
        let from = current["appearance"]
            .get("tokens")
            .cloned()
            .unwrap_or_else(|| json!({}));
        if &from != to {
            plan.changes.push(change("tokens", &from, to));
            plan.apply
                .insert("appearance".to_owned(), json!({ "tokens": to }));
            plan.undo
                .insert("appearance".to_owned(), json!({ "tokens": from }));
        }
    }
    plan
}

// ---- files ---------------------------------------------------------------------------------

/// Themes or profiles, as files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Theme,
    Profile,
}

impl FileKind {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "theme" => Ok(Self::Theme),
            "profile" => Ok(Self::Profile),
            _ => Err("kind must be one of: theme, profile".to_owned()),
        }
    }
    fn word(self) -> &'static str {
        match self {
            Self::Theme => "theme",
            Self::Profile => "profile",
        }
    }
    fn cap(self) -> u64 {
        match self {
            Self::Theme => MAX_THEME_FILE,
            Self::Profile => MAX_PROFILE_FILE,
        }
    }
    fn check(self, v: &Value, in_file: bool) -> Result<Value, String> {
        match self {
            Self::Theme => theme_item(v, in_file),
            Self::Profile => profile_item(v, in_file),
        }
    }
}

/// The text of a theme or profile file for a checked `item`.
pub fn file_text(kind: FileKind, item: &Value) -> Result<String, String> {
    let item = kind.check(item, false)?;
    let mut o = Map::new();
    o.insert("observatory".to_owned(), json!(kind.word()));
    o.insert("version".to_owned(), json!(1));
    if let Some(fields) = item.as_object() {
        o.extend(fields.clone());
    }
    let text = serde_json::to_string_pretty(&Value::Object(o)).map_err(|e| e.to_string())? + "\n";
    if text.len() as u64 > kind.cap() {
        return Err(format!("That {} is too big to save as a file", kind.word()));
    }
    Ok(text)
}

/// Reads and checks a theme or profile file's text. Refusals are one plain reason.
pub fn parse_file(kind: FileKind, text: &str) -> Result<Value, String> {
    let w = kind.word();
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let value: Value = serde_json::from_str(text)
        .map_err(|_| format!("That file is not a {w}: it is not valid JSON."))?;
    kind.check(&value, true)
        .map_err(|why| format!("That {w} file can't be used. {why}."))
}

/// What theme and profile files need: the folder dialog (Rust only) and the folders.
pub struct Files {
    pub picker: Arc<dyn FolderPicker>,
    pub chosen: Arc<ChosenFolders>,
    pub data: PathBuf,
    pub exports: PathBuf,
    pub backups: PathBuf,
}

impl Files {
    /// Saves `item` as a file in a folder the owner picks. `{ cancelled: true }` when they
    /// cancelled; otherwise `{ path, folder, name }`.
    pub fn export(&self, kind: FileKind, item: &Value) -> Result<Value, String> {
        let text = file_text(kind, item)?;
        let Some(picked) = self.picker.pick(
            Purpose::Export,
            title_for(Purpose::Export),
            Some(&self.exports),
        ) else {
            return Ok(json!({ "cancelled": true }));
        };
        let folder = check_chosen(
            &picked,
            Purpose::Export,
            &self.data,
            &self.exports,
            &self.backups,
        )?;
        self.chosen.add(&folder);
        std::fs::create_dir_all(&folder)
            .map_err(|e| format!("Could not create the folder: {e}"))?;
        let ext = format!("observatory-{}.json", kind.word());
        let name = item["name"].as_str().unwrap_or(kind.word());
        let base = crate::chat::service::export_name(name, &now_iso(), &ext);
        let mut path = folder.join(&base);
        let mut n = 2;
        while path.exists() {
            let stem = base.trim_end_matches(&format!(".{ext}"));
            path = folder.join(format!("{stem}-{n}.{ext}"));
            n += 1;
        }
        write_atomic(&path, text.as_bytes()).map_err(|e| e.to_string())?;
        Ok(json!({
            "path": path.display().to_string(),
            "folder": folder.display().to_string(),
            "name": path.file_name().map(|n| n.to_string_lossy().into_owned()),
        }))
    }

    /// Asks for a file, then reads and checks it. `{ cancelled: true }`, or `{ kind, item,
    /// warnings }` (readability warnings for a theme's colours; they never block).
    pub fn import(&self, kind: FileKind) -> Result<Value, String> {
        let title = match kind {
            FileKind::Theme => "Choose a theme file (.observatory-theme.json)",
            FileKind::Profile => "Choose a profile file (.observatory-profile.json)",
        };
        let Some(file) = self.picker.pick_file(title, &["json"], Some(&self.exports)) else {
            return Ok(json!({ "cancelled": true }));
        };
        let text = read_chosen_file(&file, kind.cap(), kind.word(), |dir| {
            check_chosen(
                dir,
                Purpose::Export,
                &self.data,
                &self.exports,
                &self.backups,
            )
            .map(|_| ())
        })?;
        let item = parse_file(kind, &text)?;
        let warnings = match kind {
            FileKind::Theme => readability_warnings(
                item["base"].as_str().unwrap_or("dark"),
                item["tokens"].as_object().unwrap_or(&Map::new()),
            ),
            FileKind::Profile => Vec::new(),
        };
        Ok(json!({ "kind": kind.word(), "item": item, "warnings": warnings }))
    }
}

/// Reads a file the owner chose: its folder passes `check_folder` (a local drive, no links,
/// not inside the data folder but the exports folder), it is a plain file (not a link) and at
/// most `cap` bytes.
pub fn read_chosen_file(
    file: &Path,
    cap: u64,
    what: &str,
    check_folder: impl Fn(&Path) -> Result<(), String>,
) -> Result<String, String> {
    let parent = file
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or("That file path is not valid.")?;
    check_folder(parent)?;
    let meta =
        std::fs::symlink_metadata(file).map_err(|_| "That file can't be found.".to_owned())?;
    if crate::win_fs::is_link(&meta) || !meta.is_file() {
        return Err(
            "That is not a plain file (a link or a folder). Choose the file itself.".to_owned(),
        );
    }
    if meta.len() > cap {
        return Err(format!(
            "That file is too big for a {what} (at most {} KB).",
            cap / 1024
        ));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(file)
        .and_then(|f| f.take(cap + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("Could not read that file: {e}"))?;
    if bytes.len() as u64 > cap {
        return Err(format!(
            "That file is too big for a {what} (at most {} KB).",
            cap / 1024
        ));
    }
    String::from_utf8(bytes).map_err(|_| format!("That file is not a {what}: it is not text."))
}

#[cfg(test)]
#[path = "appearance_tests.rs"]
mod tests;
