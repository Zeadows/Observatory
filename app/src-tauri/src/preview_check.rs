//! The core's check of a preview page: a Rust port of LOCAL's `server/preview/check.js` and of
//! the allowlist it shares with the page (`public/js/preview-allowlist.js`, ported to
//! `app/ui/js/chat/preview-allowlist.js`).
//!
//! The page's sanitiser (`app/ui/js/chat/preview-sanitize.js`) writes pages in one narrow,
//! regular format. This reads that format strictly and refuses anything else. It is a second
//! line, not the only one: the preview's own policy (sandbox, no scripts, no addresses, see
//! `preview_service.rs`) still applies to whatever is shown.
//!
//! Accepted format (LOCAL's words):
//!   `<!doctype html><html attrs><head>(title|style|meta)*</head><body attrs>content</body></html>`
//!   tags: `<name attrs> ... </name>`, void HTML tags have no end tag, every attribute is
//!   ` name="value"`; text and values: no raw `<` `>` `"`, and `&` only as `&amp;` `&lt;` `&gt;`
//!   `&quot;` `&nbsp;`; `<style>`: CSS that passes [`css_text_looks_safe`]; inside `<svg>` only
//!   allowlisted SVG parts.
//!
//! The lists here and in the page's `preview-allowlist.js` must stay the same: both are checked
//! against `app/ui/tests/fixtures/preview-allowlist.json` (a Rust test and a Node test).
//! LOCAL's regular expressions are written out by hand (no regex crate); JavaScript's `\s` and
//! `\w` are matched exactly ([`js_space`], [`js_word`]).

/// Page structure (exactly once, in this order).
pub const STRUCTURE: [&str; 3] = ["html", "head", "body"];

/// HTML elements kept, with their allowed attributes on top of [`GLOBAL_ATTRS`].
pub const HTML_ELEMENTS: &[(&str, &[&str])] = &[
    ("title", &[]),
    ("style", &[]),
    ("meta", &["charset", "name", "content"]),
    ("a", &[]),
    ("abbr", &[]),
    ("address", &[]),
    ("article", &[]),
    ("aside", &[]),
    ("b", &[]),
    ("bdi", &[]),
    ("bdo", &[]),
    ("blockquote", &[]),
    ("br", &[]),
    ("button", &["type", "disabled", "name", "value"]),
    ("caption", &[]),
    ("cite", &[]),
    ("code", &[]),
    ("col", &["span"]),
    ("colgroup", &["span"]),
    ("data", &["value"]),
    ("dd", &[]),
    ("del", &["datetime"]),
    ("details", &["open"]),
    ("dfn", &[]),
    ("div", &[]),
    ("dl", &[]),
    ("dt", &[]),
    ("em", &[]),
    ("fieldset", &["disabled", "name"]),
    ("figcaption", &[]),
    ("figure", &[]),
    ("footer", &[]),
    ("h1", &[]),
    ("h2", &[]),
    ("h3", &[]),
    ("h4", &[]),
    ("h5", &[]),
    ("h6", &[]),
    ("header", &[]),
    ("hgroup", &[]),
    ("hr", &[]),
    ("i", &[]),
    (
        "img",
        &["src", "alt", "width", "height", "loading", "decoding"],
    ),
    (
        "input",
        &[
            "type",
            "name",
            "value",
            "placeholder",
            "checked",
            "disabled",
            "readonly",
            "required",
            "min",
            "max",
            "step",
            "maxlength",
            "minlength",
            "size",
            "autocomplete",
            "pattern",
            "multiple",
        ],
    ),
    ("ins", &["datetime"]),
    ("kbd", &[]),
    ("label", &["for"]),
    ("legend", &[]),
    ("li", &["value"]),
    ("main", &[]),
    ("mark", &[]),
    ("menu", &[]),
    ("meter", &["value", "min", "max", "low", "high", "optimum"]),
    ("nav", &[]),
    ("ol", &["start", "reversed", "type"]),
    ("optgroup", &["label", "disabled"]),
    ("option", &["value", "selected", "disabled", "label"]),
    ("output", &["for", "name"]),
    ("p", &[]),
    ("pre", &[]),
    ("progress", &["value", "max"]),
    ("q", &[]),
    ("rp", &[]),
    ("rt", &[]),
    ("ruby", &[]),
    ("s", &[]),
    ("samp", &[]),
    ("section", &[]),
    (
        "select",
        &["name", "multiple", "disabled", "size", "required"],
    ),
    ("small", &[]),
    ("span", &[]),
    ("strong", &[]),
    ("sub", &[]),
    ("summary", &[]),
    ("sup", &[]),
    ("table", &[]),
    ("tbody", &[]),
    ("td", &["colspan", "rowspan", "headers"]),
    (
        "textarea",
        &[
            "name",
            "rows",
            "cols",
            "placeholder",
            "disabled",
            "readonly",
            "required",
            "maxlength",
            "wrap",
        ],
    ),
    ("tfoot", &[]),
    ("th", &["colspan", "rowspan", "headers", "scope", "abbr"]),
    ("thead", &[]),
    ("time", &["datetime"]),
    ("tr", &[]),
    ("u", &[]),
    ("ul", &[]),
    ("var", &[]),
    ("wbr", &[]),
    (
        "svg",
        &[
            "viewBox",
            "preserveAspectRatio",
            "width",
            "height",
            "x",
            "y",
            "fill",
            "stroke",
            "stroke-width",
            "focusable",
        ],
    ),
];

/// Void HTML elements (no end tag).
pub const HTML_VOID: [&str; 7] = ["br", "col", "hr", "img", "input", "meta", "wbr"];

const SVG_SHAPE: &[&str] = &[
    "fill",
    "fill-opacity",
    "fill-rule",
    "stroke",
    "stroke-width",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stroke-opacity",
    "stroke-miterlimit",
    "opacity",
    "transform",
    "clip-path",
    "clip-rule",
    "mask",
    "visibility",
    "display",
    "vector-effect",
    "color",
];

/// SVG elements kept (case as in the DOM): own attributes, then whether [`SVG_SHAPE`] applies.
pub const SVG_ELEMENTS: &[(&str, &[&str], bool)] = &[
    ("g", &[], true),
    ("defs", &[], false),
    ("title", &[], false),
    ("desc", &[], false),
    ("symbol", &["viewBox", "preserveAspectRatio"], true),
    ("path", &["d", "pathLength"], true),
    ("circle", &["cx", "cy", "r"], true),
    ("ellipse", &["cx", "cy", "rx", "ry"], true),
    ("line", &["x1", "y1", "x2", "y2"], true),
    ("polyline", &["points"], true),
    ("polygon", &["points"], true),
    ("rect", &["x", "y", "width", "height", "rx", "ry"], true),
    (
        "text",
        &[
            "x",
            "y",
            "dx",
            "dy",
            "text-anchor",
            "dominant-baseline",
            "font-size",
            "font-family",
            "font-weight",
            "letter-spacing",
        ],
        true,
    ),
    (
        "tspan",
        &[
            "x",
            "y",
            "dx",
            "dy",
            "text-anchor",
            "dominant-baseline",
            "font-size",
            "font-family",
            "font-weight",
        ],
        true,
    ),
    (
        "linearGradient",
        &[
            "x1",
            "y1",
            "x2",
            "y2",
            "gradientUnits",
            "gradientTransform",
            "spreadMethod",
        ],
        false,
    ),
    (
        "radialGradient",
        &[
            "cx",
            "cy",
            "r",
            "fx",
            "fy",
            "gradientUnits",
            "gradientTransform",
            "spreadMethod",
        ],
        false,
    ),
    ("stop", &["offset", "stop-color", "stop-opacity"], false),
    ("clipPath", &["clipPathUnits"], false),
    ("mask", &["x", "y", "width", "height", "maskUnits"], false),
    ("use", &["href", "x", "y", "width", "height"], true),
];

/// On every kept element. Plus `aria-*` and `data-*` (checked by name pattern).
pub const GLOBAL_ATTRS: [&str; 10] = [
    "id",
    "class",
    "title",
    "lang",
    "dir",
    "hidden",
    "role",
    "tabindex",
    "style",
    "translate",
];

const INPUT_TYPES: [&str; 20] = [
    "text",
    "email",
    "password",
    "search",
    "tel",
    "url",
    "number",
    "range",
    "date",
    "time",
    "datetime-local",
    "month",
    "week",
    "color",
    "checkbox",
    "radio",
    "submit",
    "reset",
    "button",
    "hidden",
];

const HEAD_PARTS: [&str; 3] = ["title", "style", "meta"];
const DOCTYPE: &str = "<!doctype html>";

/// JavaScript's `\s`.
pub fn js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{0b}' | '\u{0c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// JavaScript's `\w`.
pub fn js_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// JavaScript's `String.length`.
fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}

fn html_attrs(tag: &str) -> Option<&'static [&'static str]> {
    HTML_ELEMENTS
        .iter()
        .find(|(t, _)| *t == tag)
        .map(|(_, a)| *a)
}

fn svg_element(tag: &str) -> Option<(&'static [&'static str], bool)> {
    SVG_ELEMENTS
        .iter()
        .find(|(t, ..)| *t == tag)
        .map(|(_, a, shape)| (*a, *shape))
}

/// `^(aria|data)-[a-z0-9_.-]{1,60}$`
fn aria_or_data(name: &str) -> bool {
    let rest = name
        .strip_prefix("aria-")
        .or_else(|| name.strip_prefix("data-"));
    rest.is_some_and(|r| {
        (1..=60).contains(&r.len())
            && r.bytes().all(|b| {
                b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.' | b'-')
            })
    })
}

/// `^data:image\/(png|gif|jpeg|webp|avif|bmp|svg\+xml)[;,]` (ignoring case).
fn data_image(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("data:image/") else {
        return false;
    };
    ["png", "gif", "jpeg", "webp", "avif", "bmp", "svg+xml"]
        .iter()
        .any(|t| {
            rest.strip_prefix(t)
                .is_some_and(|r| r.starts_with([';', ',']))
        })
}

/// `#[A-Za-z_][\w.-]{0,100}` from the start of `s`; returns the rest.
fn id_ref(s: &str) -> Option<&str> {
    let rest = s.strip_prefix('#')?;
    let mut chars = rest.char_indices();
    let (_, first) = chars.next()?;
    if !(first.is_ascii_alphabetic() || first == '_') {
        return None;
    }
    let mut end = first.len_utf8();
    let mut n = 0;
    for (i, c) in chars {
        if js_word(c) || c == '.' || c == '-' {
            n += 1;
            if n > 100 {
                return None;
            }
            end = i + c.len_utf8();
        } else {
            break;
        }
    }
    Some(&rest[end..])
}

fn skip_space(s: &str) -> &str {
    s.trim_start_matches(js_space)
}

/// `/(^|[^a-z0-9_-])(-webkit-|-moz-)?(image-set|image|cross-fade|element|src|paint)\s*\(/i`
pub fn has_blocked_function(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let mut prev: Option<char> = None;
    for (i, c) in lower.char_indices() {
        let boundary = prev.is_none_or(|p| !(p.is_ascii_alphanumeric() || p == '_' || p == '-'));
        prev = Some(c);
        if !boundary {
            continue;
        }
        let at = &lower[i..];
        for start in [
            at,
            at.strip_prefix("-webkit-").unwrap_or(""),
            at.strip_prefix("-moz-").unwrap_or(""),
        ] {
            for name in [
                "image-set",
                "image",
                "cross-fade",
                "element",
                "src",
                "paint",
            ] {
                if let Some(rest) = start.strip_prefix(name)
                    && skip_space(rest).starts_with('(')
                {
                    return true;
                }
            }
        }
    }
    false
}

/// `/url\s*\(/i`: the byte offsets of every match.
fn url_calls(text: &str) -> Vec<usize> {
    let lower = text.to_ascii_lowercase();
    lower
        .match_indices("url")
        .filter(|(i, _)| skip_space(&lower[i + 3..]).starts_with('('))
        .map(|(i, _)| i)
        .collect()
}

/// The CSS that is not inside a string or a comment, read left to right the way the browser
/// reads it. Each string becomes `""` and each comment a space. `None` if a string or comment
/// is never closed (LOCAL's `cssOutsideStrings`).
pub fn css_outside_strings(css: &str) -> Option<String> {
    let chars: Vec<char> = css.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '/' && chars.get(i + 1) == Some(&'*') {
            let mut j = i + 2;
            loop {
                if j + 1 >= chars.len() {
                    return None;
                }
                if chars[j] == '*' && chars[j + 1] == '/' {
                    break;
                }
                j += 1;
            }
            out.push(' ');
            i = j + 2;
        } else if c == '"' || c == '\'' {
            let mut j = i + 1;
            while j < chars.len() && chars[j] != c {
                if matches!(chars[j], '\n' | '\r' | '\u{0c}') {
                    return None; // a broken string
                }
                if chars[j] == '\\' {
                    j += 1;
                }
                j += 1;
            }
            if j >= chars.len() {
                return None;
            }
            out.push_str("\"\"");
            i = j + 1;
        } else {
            out.push(c);
            i += 1;
        }
    }
    Some(out)
}

/// A conservative check of CSS text (a whole `<style>` or one `style=""` value), as the
/// sanitiser writes it (LOCAL's `cssTextLooksSafe`). Allowed addresses: `url("data:...")`
/// only. No `@import`/`@namespace`, no functions that take an address as a string, no
/// backslash escapes outside quoted strings, and never `</`.
pub fn css_text_looks_safe(css: &str) -> bool {
    if css.contains("</") {
        return false;
    }
    let lower = css.to_ascii_lowercase();
    for at in ["@import", "@namespace"] {
        // `\b` after the word: the next character is not a word character.
        if lower
            .match_indices(at)
            .any(|(i, _)| !lower[i + at.len()..].chars().next().is_some_and(js_word))
        {
            return false;
        }
    }
    let Some(outside) = css_outside_strings(css) else {
        return false;
    };
    if outside.contains('\\') || has_blocked_function(&outside) {
        return false;
    }
    // Every url( must be url("data:...") (checked over the whole text, strings included).
    url_calls(css).into_iter().all(|i| {
        let window: String = css[i..].chars().take(40).collect();
        let w = window.to_ascii_lowercase();
        let rest = skip_space(&w[3..]);
        rest.strip_prefix('(')
            .map(skip_space)
            .and_then(|r| r.strip_prefix(['"', '\'']))
            .is_some_and(|r| r.starts_with("data:"))
    })
}

/// `^\s*url\(\s*(["']?)#[A-Za-z_][\w.-]{0,100}\1\s*\)\s*[\w\s]*$`
fn url_id_only(value: &str) -> bool {
    let Some(rest) = skip_space(value).strip_prefix("url(") else {
        return false;
    };
    let rest = skip_space(rest);
    let (quote, rest) = match rest.chars().next() {
        Some(q @ ('"' | '\'')) => (Some(q), &rest[1..]),
        _ => (None, rest),
    };
    let Some(mut rest) = id_ref(rest) else {
        return false;
    };
    if let Some(q) = quote {
        let Some(r) = rest.strip_prefix(q) else {
            return false;
        };
        rest = r;
    }
    let Some(rest) = skip_space(rest).strip_prefix(')') else {
        return false;
    };
    rest.chars().all(|c| js_word(c) || js_space(c))
}

/// May this attribute stay? `tag` is the kept element name, `svg` says which list. Values are
/// checked too: the only addresses allowed anywhere are `data:` pictures (`img src`) and `#id`
/// references (SVG). LOCAL's `attrAllowed`.
pub fn attr_allowed(tag: &str, name: &str, value: &str, svg: bool) -> bool {
    let (own, shape): (&[&str], bool) = if svg {
        match svg_element(tag) {
            Some(x) => x,
            None => return false,
        }
    } else {
        match html_attrs(tag) {
            Some(a) => (a, false),
            None if STRUCTURE.contains(&tag) => (&[], false),
            None => return false,
        }
    };
    let listed = GLOBAL_ATTRS.contains(&name)
        || own.contains(&name)
        || (shape && SVG_SHAPE.contains(&name))
        || aria_or_data(name);
    if !listed || js_len(value) > 100_000 {
        return false;
    }
    if name == "style" {
        return css_text_looks_safe(value);
    }
    if !svg && tag == "img" && name == "src" {
        // Trim only what the browser's address reader trims: U+0000 to U+0020.
        return data_image(value.trim_matches(|c: char| c <= ' '));
    }
    if !svg && tag == "input" && name == "type" {
        return INPUT_TYPES.contains(&value.trim_matches(js_space).to_lowercase().as_str());
    }
    if !svg && tag == "meta" {
        match name {
            "charset" => return value.eq_ignore_ascii_case("utf-8"),
            "name" => return value == "viewport",
            "content" => {
                return js_len(value) <= 200
                    && value
                        .chars()
                        .all(|c| js_word(c) || js_space(c) || matches!(c, '=' | ',' | '.' | '-'));
            }
            _ => {}
        }
    }
    if svg && name == "href" {
        return id_ref(value).is_some_and(str::is_empty);
    }
    // Drawing attributes such as fill and stroke are read as CSS: no escapes or comments and
    // none of the functions that take an address.
    if (svg || tag == "svg")
        && (value.contains('\\') || value.contains("/*") || has_blocked_function(value))
    {
        return false;
    }
    // Anything else must not reference an address: url(...) only as url(#id) in a drawing.
    if !url_calls(value).is_empty() {
        return svg && url_id_only(value);
    }
    true
}

/// `&` not followed by `amp;`, `lt;`, `gt;`, `quot;` or `nbsp;`.
fn bad_amp(text: &str) -> bool {
    text.match_indices('&').any(|(i, _)| {
        let rest = &text[i + 1..];
        !["amp;", "lt;", "gt;", "quot;", "nbsp;"]
            .iter()
            .any(|e| rest.starts_with(e))
    })
}

fn decode(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&nbsp;", "\u{a0}")
        .replace("&amp;", "&")
}

/// `[A-Za-z][A-Za-z0-9-]*` at the start of `s`: its length in bytes.
fn tag_name_len(s: &str) -> usize {
    let b = s.as_bytes();
    if !b.first().is_some_and(u8::is_ascii_alphabetic) {
        return 0;
    }
    b.iter()
        .take_while(|c| c.is_ascii_alphanumeric() || **c == b'-')
        .count()
}

/// ` name="value"` at the start of `s` (LOCAL's `ATTR`): name, raw value and length.
fn attribute(s: &str) -> Option<(&str, &str, usize)> {
    let rest = s.strip_prefix(' ')?;
    let b = rest.as_bytes();
    let first = *b.first()?;
    if !(first.is_ascii_alphabetic() || first == b'_' || first == b':') {
        return None;
    }
    let name_len = b
        .iter()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b':' | b'.'))
        .count();
    let after = rest[name_len..].strip_prefix("=\"")?;
    let end = after.find(['"', '<', '>'])?;
    if !after[end..].starts_with('"') {
        return None;
    }
    let len = 1 + name_len + 2 + end + 1;
    Some((&rest[..name_len], &after[..end], len))
}

struct Open {
    tag: String,
    svg: bool,
}

/// LOCAL's `checkPreviewHtml`: `Ok` for a page in the sanitiser's format, else the reason.
pub fn check_preview_html(html: &str) -> Result<(), String> {
    if !html.starts_with(DOCTYPE) {
        return Err("not a prepared preview page".to_owned());
    }
    let mut i = DOCTYPE.len();
    let mut stack: Vec<Open> = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    while i < html.len() {
        let here = &html[i..];
        if !here.starts_with('<') {
            let j = here.find('<').unwrap_or(here.len());
            let text = &here[..j];
            let parent = stack.last().map(|o| o.tag.as_str());
            if matches!(parent, None | Some("html" | "head")) {
                return Err("text outside the page body".to_owned());
            }
            if text.contains(['>', '"']) || bad_amp(text) {
                return Err("unescaped text".to_owned());
            }
            i += j;
            continue;
        }
        if let Some(rest) = here.strip_prefix("</") {
            let n = tag_name_len(rest);
            if n > 0 && rest[n..].starts_with('>') {
                let name = &rest[..n];
                match stack.pop() {
                    Some(top) if top.tag == name => {}
                    _ => return Err(format!("unexpected </{name}>")),
                }
                i += 2 + n + 1;
                continue;
            }
        }
        let n = tag_name_len(&here[1..]);
        if n == 0 {
            return Err("stray <".to_owned());
        }
        let tag = here[1..1 + n].to_owned();
        i += 1 + n;
        let parent = stack.last();
        let in_svg = parent.is_some_and(|p| p.svg);
        let mut svg = false;
        if STRUCTURE.contains(&tag.as_str()) && !in_svg {
            let ptag = parent.map(|p| p.tag.as_str());
            let ok = match tag.as_str() {
                "html" => stack.is_empty() && seen.is_empty(),
                "head" => {
                    ptag == Some("html") && !seen.contains(&"head") && !seen.contains(&"body")
                }
                _ => ptag == Some("html") && seen.contains(&"head") && !seen.contains(&"body"),
            };
            if !ok {
                return Err(format!("<{tag}> in the wrong place"));
            }
            seen.push(STRUCTURE.iter().find(|s| **s == tag).copied().unwrap_or(""));
        } else if in_svg {
            if svg_element(&tag).is_none() {
                return Err(format!("<{tag}> inside a drawing"));
            }
            svg = true;
        } else {
            if html_attrs(&tag).is_none() {
                return Err(format!("<{tag}> is not allowed"));
            }
            match parent.map(|p| p.tag.as_str()) {
                None | Some("html") => return Err(format!("<{tag}> outside head and body")),
                Some("head") if !HEAD_PARTS.contains(&tag.as_str()) => {
                    return Err(format!("<{tag}> in head"));
                }
                _ => {}
            }
        }
        while let Some((name, value, len)) = attribute(&html[i..]) {
            if bad_amp(value) {
                return Err("unescaped attribute".to_owned());
            }
            if !attr_allowed(&tag, name, &decode(value), svg) {
                return Err(format!("{name}= on <{tag}>"));
            }
            i += len;
        }
        if !html[i..].starts_with('>') {
            return Err(format!("malformed <{tag}>"));
        }
        i += 1;
        if tag == "style" && !svg {
            let Some(end) = html[i..].find("</style>") else {
                return Err("CSS is not allowed".to_owned());
            };
            if !css_text_looks_safe(&html[i..i + end]) {
                return Err("CSS is not allowed".to_owned());
            }
            i += end + "</style>".len();
            continue;
        }
        if !svg && HTML_VOID.contains(&tag.as_str()) {
            continue;
        }
        let svg_child = svg || tag == "svg";
        stack.push(Open {
            tag,
            svg: svg_child,
        });
    }
    if let Some(top) = stack.last() {
        return Err(format!("<{}> is not closed", top.tag));
    }
    if !seen.contains(&"body") {
        return Err("no page body".to_owned());
    }
    Ok(())
}

#[cfg(test)]
#[path = "preview_check_tests.rs"]
mod tests;
