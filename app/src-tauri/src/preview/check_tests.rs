//! Ported from LOCAL's `tests/preview.test.js` (the allowlist and server-side check tests),
//! plus a check that this copy of the lists matches the page's (`preview-allowlist.json`).

use super::*;
use serde_json::Value;

const PAGE: &str = "<!doctype html><html><head><style>h1{color:teal}</style></head><body><h1>Synthetic test page</h1></body></html>";

/// A page in the format the sanitiser writes.
fn doc(body: &str) -> String {
    format!("<!doctype html><html><head><meta charset=\"utf-8\"></head><body>{body}</body></html>")
}

fn sorted(list: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = list.iter().map(|s| (*s).to_owned()).collect();
    v.sort();
    v
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn the_lists_match_the_pages_allowlist() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../ui/tests/fixtures/preview-allowlist.json"
    ))
    .unwrap();
    assert_eq!(strings(&fixture["structure"]), sorted(&STRUCTURE));
    assert_eq!(strings(&fixture["htmlVoid"]), sorted(&HTML_VOID));
    assert_eq!(strings(&fixture["globalAttrs"]), sorted(&GLOBAL_ATTRS));
    let html = fixture["htmlElements"].as_object().unwrap();
    assert_eq!(html.len(), HTML_ELEMENTS.len());
    for (tag, attrs) in HTML_ELEMENTS {
        assert_eq!(strings(&html[*tag]), sorted(attrs), "<{tag}>");
    }
    let svg = fixture["svgElements"].as_object().unwrap();
    assert_eq!(svg.len(), SVG_ELEMENTS.len());
    for (tag, attrs, shape) in SVG_ELEMENTS {
        let mut all: Vec<&str> = attrs.to_vec();
        if *shape {
            all.extend_from_slice(SVG_SHAPE);
        }
        assert_eq!(strings(&svg[*tag]), sorted(&all), "svg <{tag}>");
    }
}

#[test]
fn accepts_the_sanitisers_format_and_refuses_everything_outside_it() {
    let ok = [
        PAGE.to_owned(),
        doc(
            "<h1 class=\"hero\" style=\"color:red;\">Hi &amp; welcome</h1><img src=\"data:image/png;base64,AAAA\" alt=\"x\">",
        ),
        doc(
            "<svg viewBox=\"0 0 10 10\"><defs><linearGradient id=\"g\"><stop offset=\"0\" stop-color=\"red\"></stop></linearGradient></defs><rect fill=\"url(#g)\" width=\"10\" height=\"10\"></rect><use href=\"#g\"></use></svg>",
        ),
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>T</title><style>@media (width < 600px){.a{color:red;}}.b{background-image:url(\"data:image/png;base64,AA\");}</style></head><body class=\"x\"><br><input type=\"text\" value=\"a\"></body></html>".to_owned(),
        doc("<pre>\n\ncode</pre><textarea>a &lt;b&gt;</textarea>"),
    ];
    for html in &ok {
        assert_eq!(check_preview_html(html), Ok(()), "{html}");
    }
    let bad: Vec<(String, &str)> = vec![
        (doc("<p>a < b</p>"), "raw <"),
        (doc("<p>a > b</p>"), "raw >"),
        (doc("<p>&copy;</p>"), "other entity"),
        (doc("<p title=\"a&#104;\">x</p>"), "numeric entity"),
        (doc("<p STYLE=\"color:red\">x</p>"), "attribute case"),
        (doc("<p title='x'>x</p>"), "single quotes"),
        (doc("<p  title=\"x\">x</p>"), "two spaces"),
        (doc("<p/>"), "self-closing html"),
        (
            doc("<svg><image href=\"data:image/png;base64,AA\"></image></svg>"),
            "svg image",
        ),
        (
            doc("<svg><use href=\"http://x/#a\"></use></svg>"),
            "svg external use",
        ),
        (
            doc("<svg><rect fill=\"url(http://x)\"></rect></svg>"),
            "svg external paint",
        ),
        (doc("<svg><style>a{}</style></svg>"), "svg style"),
        (doc("<svg><p>x</p></svg>"), "html in svg"),
        (
            doc("<div style=\"background:url(http://x)\">x</div>"),
            "style attr url",
        ),
        (
            doc("<div style=\"background:\\75 rl(http://x)\">x</div>"),
            "escaped url",
        ),
        (
            "<!doctype html><html><head><style>@import \"x.css\";</style></head><body></body></html>".to_owned(),
            "@import",
        ),
        (
            "<!doctype html><html><head><style>a{background:image-set(\"x.png\" 1x)}</style></head><body></body></html>".to_owned(),
            "image-set",
        ),
        (
            "<!doctype html><html><head><style>a{content:\"</style><p>\"}</style></head><body></body></html>".to_owned(),
            "early </style>",
        ),
        (
            "<!doctype html><html><head><p>x</p></head><body></body></html>".to_owned(),
            "body content in head",
        ),
        (
            "<!doctype html><html><body></body><head></head></html>".to_owned(),
            "order",
        ),
        (
            "<!doctype html><html><head></head><body></body></html><p>x</p>".to_owned(),
            "after html",
        ),
        (doc("<html></html>"), "nested html"),
        (
            doc("<form><input type=\"image\" src=\"data:image/png;base64,AA\"></form>"),
            "form",
        ),
        (doc("<input type=\"image\">"), "input image"),
        (
            doc("<meta http-equiv=\"refresh\" content=\"0\">"),
            "refresh",
        ),
        (doc("<a ping=\"http://x\">x</a>"), "ping"),
    ];
    for (html, why) in &bad {
        assert!(check_preview_html(html).is_err(), "{why}: {html}");
    }
}

#[test]
fn raw_model_code_is_refused() {
    // LOCAL's route test: only pages in the sanitiser's format are stored.
    let raws = [
        "<p>hello</p>".to_owned(),
        "<!doctype html><html><head></head><body><script>alert(1)</script></body></html>".to_owned(),
        "<!doctype html><html><head><link rel=\"preconnect\" href=\"http://127.0.0.2\"></head><body></body></html>".to_owned(),
        doc("<a href=\"http://127.0.0.2/\">x</a>"),
        doc("<iframe src=\"http://127.0.0.2/\"></iframe>"),
        doc("<img src=\"http://127.0.0.2/x.png\">"),
        doc("<img src=data:image/png;base64,AA>"),
        doc("<p onclick=\"x()\">x</p>"),
        doc("<!-- comment --><p>x</p>"),
        doc("<p>x"),
    ];
    for html in &raws {
        assert!(check_preview_html(html).is_err(), "{html}");
    }
    assert_eq!(check_preview_html(&doc("<p class=\"a\">ok</p>")), Ok(()));
}

#[test]
fn allowlist_only_data_pictures_and_id_drawing_references() {
    assert!(attr_allowed(
        "img",
        "src",
        "data:image/png;base64,AA",
        false
    ));
    for v in [
        "http://x/a.png",
        "//x/a.png",
        "data:text/html,<p>",
        "javascript:x",
        " x.png",
    ] {
        assert!(!attr_allowed("img", "src", v, false), "{v}");
    }
    for (tag, name) in [
        ("a", "href"),
        ("a", "ping"),
        ("img", "srcset"),
        ("button", "formaction"),
        ("p", "onclick"),
        ("div", "background"),
        ("q", "cite"),
        ("img", "usemap"),
    ] {
        assert!(!attr_allowed(tag, name, "x", false), "{tag} {name}");
    }
    assert!(attr_allowed("p", "data-x", "http://x", false)); // inert text
    assert!(!attr_allowed("p", "title", "url(http://x)", false));
    assert!(attr_allowed("use", "href", "#icon", true));
    assert!(!attr_allowed("use", "href", "sprite.svg#icon", true));
    assert!(attr_allowed("rect", "fill", "url(#g)", true));
    assert!(!attr_allowed("rect", "fill", "url(http://x/#g)", true));
    assert!(!attr_allowed("input", "type", "image", false));
    assert!(attr_allowed("input", "type", "email", false));
    assert!(!attr_allowed("meta", "name", "referrer", false));
    assert!(css_text_looks_safe(
        "a{color:red;background:url(\"data:image/png;base64,AA\")}"
    ));
    assert!(css_text_looks_safe("a{content:\"\\201C\"}")); // escapes inside strings are fine
    for css in [
        "a{background:url(x.png)}",
        "a{background:url( \"http://x\")}",
        "a{background:\\75 rl(x)}",
        "@import url(\"data:text/css,a{}\");",
        "a{background:-webkit-image-set(\"x\" 1x)}",
        "a{mask:image(\"x\")}",
        "a{background:cross-fade(url(\"data:x\"),\"y\")}",
        "a{background:element(#x)}",
        "@namespace x url(y);",
        "a{x:\"</style>\"}",
        "a{content:\"x}",
    ] {
        assert!(!css_text_looks_safe(css), "{css}");
    }
}

#[test]
fn review_fixes_comments_drawing_attributes_trimming_and_odd_names() {
    // A quote inside a comment must not make the checker misread where strings are.
    for css in [
        "a{--a:/* \" */ image-set(\"http://x/a.png\" 1x) /* \" */}",
        "a{--a:/* ' */ \\75rl(http://x) /* ' */}",
        "a{background:/* \" */ url(http://x) /* \" */}",
        "a{color:red /* never closed",
    ] {
        assert!(!css_text_looks_safe(css), "{css}");
    }
    assert!(css_text_looks_safe(
        "a{color:red /* a note with a \" quote */}"
    ));
    assert!(css_text_looks_safe("a{content:\"/* not a comment */\"}"));
    // Drawing attributes are read as CSS, so escapes and comments are refused there.
    for v in [
        "\\75rl(http://x/#a)",
        "u/**/rl(http://x)",
        "image-set(\"http://x\" 1x)",
    ] {
        assert!(!attr_allowed("rect", "fill", v, true), "{v}");
        assert!(!attr_allowed("svg", "fill", v, false), "svg {v}");
    }
    assert!(attr_allowed("rect", "fill", "#c0ffee", true));
    // Only spaces and control characters are trimmed from a picture address.
    assert!(attr_allowed(
        "img",
        "src",
        " data:image/png;base64,AA ",
        false
    ));
    for lead in ['\u{a0}', '\u{feff}', '\u{2028}'] {
        assert!(
            !attr_allowed(
                "img",
                "src",
                &format!("{lead}data:image/png;base64,AA"),
                false
            ),
            "{lead:?}"
        );
    }
    // Names that exist on every JavaScript object are not allowed tags (and never were here).
    for tag in ["constructor", "toString", "__proto__", "hasOwnProperty"] {
        assert!(!attr_allowed(tag, "id", "x", false), "{tag}");
        assert!(!attr_allowed(tag, "id", "x", true), "svg {tag}");
        let t = tag.to_lowercase();
        assert!(
            check_preview_html(&doc(&format!("<{t}>x</{t}>"))).is_err(),
            "{tag}"
        );
    }
    assert!(check_preview_html(&doc("<svg><constructor></constructor></svg>")).is_err());
}

#[test]
fn reasons_name_what_was_wrong() {
    assert_eq!(
        check_preview_html("<p>x</p>"),
        Err("not a prepared preview page".to_owned())
    );
    assert_eq!(
        check_preview_html(&doc("<script>x</script>")),
        Err("<script> is not allowed".to_owned())
    );
    assert_eq!(
        check_preview_html(&doc("<p onclick=\"x\">y</p>")),
        Err("onclick= on <p>".to_owned())
    );
    // As in LOCAL: a tag left open is caught at the next closing tag, or at the end.
    assert_eq!(
        check_preview_html(&doc("<p>x")),
        Err("unexpected </body>".to_owned())
    );
    assert_eq!(
        check_preview_html("<!doctype html><html><head></head><body><p>x</p></body>"),
        Err("<html> is not closed".to_owned())
    );
    // Non-ASCII text and attribute values are fine.
    assert_eq!(
        check_preview_html(&doc("<p title=\"café ☕\">naïve 日本 😀</p>")),
        Ok(())
    );
}
