use tag_summary::{parse::normalize, render::render, summarize};

#[test]
fn trims_and_normalizes_tokens() {
    assert_eq!(normalize(" Art "), Some("art".into()));
    assert_eq!(normalize("  "), None);
    assert_eq!(normalize("ÄRGER"), Some("Ärger".into()));
}

#[test]
fn renders_normalized_tags() {
    assert_eq!(render(&["art".into(), "science".into()]), "[art, science]");
    assert_eq!(render(&[]), "[]");
}

#[test]
fn keeps_first_seen_order_after_normalizing() {
    assert_eq!(summarize(" B, a, b, ,C , A "), "[b, a, c]");
    assert_eq!(summarize(" , "), "[]");
}
