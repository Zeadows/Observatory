//! Stage 4 (audit F6, F13, F18): every screen must be honest about what it can do.
//!
//! - No enabled button may exist without a handler. The only enabled buttons are the
//!   sidebar's navigation entries. Buttons are read from egui's AccessKit tree, which lists
//!   every interactive widget with its role, label and enabled state.
//! - Each page prints its heading and description once.
//! - Pages that are not implemented say so in words.
//! - Integrations shows one "Not connected" card per planned integration.

mod common;

use eframe::egui::{self, accesskit::Role};
use observatory::{
    app::ObservatoryApp,
    navigation::{Route, SECTIONS},
};

/// Every route in the catalogue, in sidebar order.
fn all_routes() -> Vec<Route> {
    SECTIONS
        .iter()
        .enumerate()
        .flat_map(|(s, section)| {
            (0..section.pages.len()).map(move |p| Route {
                section: s,
                page: p,
            })
        })
        .collect()
}

/// Renders `route` (two frames) and returns the AccessKit nodes and drawn text shapes.
fn render(route: Route) -> (Vec<egui::accesskit::Node>, Vec<String>) {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut app = ObservatoryApp::new(&ctx);
    assert!(app.navigate(route));
    let snapshot = common::sample_snapshot();
    let _ = ctx.run(common::screen_input(), |ctx| app.show(ctx, &snapshot));
    let out = ctx.run(common::screen_input(), |ctx| app.show(ctx, &snapshot));
    let texts = common::drawn_text(&out)
        .split('|')
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .collect();
    let nodes = out
        .platform_output
        .accesskit_update
        .expect("AccessKit output requested")
        .nodes
        .into_iter()
        .map(|(_, node)| node)
        .collect();
    (nodes, texts)
}

fn title(route: Route) -> &'static str {
    route.resolve().unwrap().title
}

#[test]
fn no_enabled_button_without_a_handler() {
    let mut problems = Vec::new();
    for route in all_routes() {
        let section = &SECTIONS[route.section];
        let navigation: Vec<&str> = SECTIONS
            .iter()
            .map(|s| s.title)
            .chain(section.pages.iter().map(|p| p.title))
            .collect();
        let (nodes, _) = render(route);
        // Positive control: the sidebar buttons must be visible to this check, or a page
        // with no AccessKit output would pass vacuously.
        let nav_buttons = nodes
            .iter()
            .filter(|n| n.role() == Role::Button && !n.is_disabled())
            .count();
        assert!(
            nav_buttons >= navigation.len(),
            "{}: only {nav_buttons} enabled buttons seen, expected the {} sidebar entries",
            title(route),
            navigation.len()
        );
        for node in &nodes {
            if node.role() == Role::Button && !node.is_disabled() {
                let label = node.label().unwrap_or("<unlabelled>");
                if !navigation.contains(&label) {
                    problems.push(format!("{} / {}: '{label}'", section.title, title(route)));
                }
            }
        }
    }
    assert!(
        problems.is_empty(),
        "{} enabled buttons do nothing:\n{}",
        problems.len(),
        problems.join("\n")
    );
}

#[test]
fn every_heading_and_description_is_drawn_once() {
    let mut problems = Vec::new();
    for route in all_routes() {
        let page = route.resolve().unwrap();
        let (_, texts) = render(route);
        // The title also appears once as a sidebar entry; the breadcrumb is "Section / Title".
        let title_count = texts.iter().filter(|t| *t == page.title).count();
        let description_count = texts.iter().filter(|t| *t == page.description).count();
        if title_count != 2 || description_count != 1 {
            problems.push(format!(
                "{}: title drawn {title_count}x (want 2 incl. sidebar), description {description_count}x",
                page.title
            ));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn no_text_or_control_is_repeated_on_a_page() {
    let mut problems = Vec::new();
    for route in all_routes() {
        let page = route.resolve().unwrap();
        let (nodes, texts) = render(route);
        if texts.iter().any(|t| t.trim() == "---") {
            problems.push(format!("{}: bare '---' placeholder", page.title));
        }
        for tool in page.tools {
            let shown = nodes
                .iter()
                .filter(|n| n.label() == Some(tool))
                .count()
                .max(texts.iter().filter(|t| t.as_str() == *tool).count());
            if shown > 1 {
                problems.push(format!("{}: '{tool}' shown {shown}x", page.title));
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn unimplemented_pages_say_so() {
    let mut problems = Vec::new();
    for route in all_routes() {
        let page = route.resolve().unwrap();
        if matches!(page.title, "Mission Control" | "Hardware") {
            continue;
        }
        let (_, texts) = render(route);
        if !texts.iter().any(|t| t.contains("Planned")) {
            problems.push(page.title);
        }
    }
    assert!(
        problems.is_empty(),
        "pages without a 'Planned' notice: {problems:?}"
    );
}

#[test]
fn integrations_lists_each_integration_as_not_connected() {
    let route = all_routes()
        .into_iter()
        .find(|r| title(*r) == "Integrations")
        .unwrap();
    let (_, texts) = render(route);
    for name in ["Ollama", "ComfyUI", "OpenCode / T3", "Prometheus"] {
        assert_eq!(
            texts.iter().filter(|t| *t == name).count(),
            1,
            "Integrations card '{name}' missing or repeated in {texts:?}"
        );
    }
    let not_connected = texts.iter().filter(|t| *t == "Not connected").count();
    assert_eq!(not_connected, 4, "want 4 'Not connected' badges: {texts:?}");
}
