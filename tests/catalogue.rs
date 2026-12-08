//! Stage 5 (audit F17): pages are identified by a typed [`PageId`], not by section index or
//! title text, and every page carries an honest [`Status`] that the screen agrees with.

mod common;

use observatory::{
    app::ObservatoryApp,
    navigation::{PageId, Route, SECTIONS, Status},
};
use std::collections::HashSet;

#[test]
fn every_page_id_appears_exactly_once() {
    let catalogue: Vec<PageId> = SECTIONS
        .iter()
        .flat_map(|s| s.pages.iter().map(|p| p.id))
        .collect();
    let unique: HashSet<PageId> = catalogue.iter().copied().collect();
    assert_eq!(catalogue.len(), 49);
    assert_eq!(unique.len(), 49, "a PageId is used twice");
    assert_eq!(
        catalogue,
        PageId::ALL,
        "PageId::ALL must list the catalogue in order"
    );
}

#[test]
fn route_lookup_by_id_round_trips() {
    for id in PageId::ALL {
        let route = Route::of(id);
        assert_eq!(route.resolve().map(|p| p.id), Some(id));
        assert_eq!(route.page_id(), Some(id));
    }
    // Two pages share the title "Models" and two share "Experiments"; ids keep them apart.
    assert_ne!(Route::of(PageId::Models), Route::of(PageId::ModelRegistry));
    assert_ne!(
        Route::of(PageId::Experiments),
        Route::of(PageId::ExperimentArchive)
    );
    assert_eq!(
        Route::of(PageId::MissionControl),
        Route {
            section: 0,
            page: 0
        }
    );
    assert_eq!(
        Route {
            section: 999,
            page: 0
        }
        .page_id(),
        None
    );
}

#[test]
fn status_badge_and_body_agree_with_the_catalogue() {
    let ctx = eframe::egui::Context::default();
    let mut app = ObservatoryApp::new(&ctx);
    let mut problems = Vec::new();
    for id in PageId::ALL {
        let page = Route::of(id).resolve().unwrap();
        assert!(app.navigate(Route::of(id)));
        let snapshot = common::sample_snapshot();
        let text = common::render_text(&ctx, |ctx| app.show(ctx, &snapshot));
        let badge = format!("|{}|", page.status.label());
        if !text.contains(&badge) {
            problems.push(format!("{id:?}: status badge {badge} missing"));
        }
        let says_not_implemented = text.contains("not implemented in this build");
        match page.status {
            Status::Planned if !says_not_implemented => {
                problems.push(format!("{id:?}: Planned page lacks the planned notice"))
            }
            Status::Implemented | Status::Experimental if says_not_implemented => {
                problems.push(format!("{id:?}: working page shows the planned notice"))
            }
            _ => {}
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    let implemented: Vec<_> = PageId::ALL
        .into_iter()
        .filter(|id| Route::of(*id).resolve().unwrap().status == Status::Implemented)
        .collect();
    assert_eq!(implemented, [PageId::MissionControl, PageId::Hardware]);
}
