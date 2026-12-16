//! The coverage panel: each reading drawn by its coverage (Act 3).
#![allow(clippy::expect_used, reason = "test helpers")]

use basin::coverage::Coverage;
use basin::ids::StationSlug;
use watershed_ui::fixtures::sample_coverage;
use watershed_ui::{Safety, StationCoverage, coverage_panel};

#[test]
fn a_coverage_answer_gives_a_line_style() {
    assert_eq!(Safety::of(Some(Coverage::Covered)), Safety::Solid);
    assert_eq!(Safety::of(Some(Coverage::Pending)), Safety::Dashed);
    assert_eq!(
        Safety::of(Some(Coverage::Stale)),
        Safety::Solid,
        "a stale reading that is present came from the replica"
    );
    assert_eq!(Safety::of(None), Safety::Gone, "absent is gone");
}

#[test]
fn the_panel_draws_each_reading_by_its_safety() {
    let html = coverage_panel(&sample_coverage()).into_string();
    assert!(html.contains("id=\"coverage\""));
    for class in ["reading-solid", "reading-dashed", "reading-gone"] {
        assert!(html.contains(class), "{class} is drawn");
    }
    assert!(html.contains("1 reading lost"), "the console says so");
    assert!(html.contains("served by standby"));
    assert!(html.contains("/console/stations/cedar/giveback"));
}

/// The `<button ...>` tag whose label is `label`.
fn button<'h>(html: &'h str, label: &str) -> &'h str {
    let end = html.find(label).expect("the button is drawn");
    let start = html[..end].rfind("<button").expect("a button tag");
    &html[start..end]
}

fn idle(slug: &str) -> StationCoverage {
    StationCoverage {
        slug: StationSlug::new(slug).expect("slug"),
        served_by: None,
        ready: true,
        rows: Vec::new(),
        lost: 0,
        broken: 0,
    }
}

#[test]
fn every_station_can_be_taken_over_while_the_standby_waits() {
    // R7: a headwater, a mid station and the mouth alike.
    let stations: Vec<_> = ["alder", "cedar", "fen"].into_iter().map(idle).collect();
    let html = coverage_panel(&stations).into_string();
    for slug in ["alder", "cedar", "fen"] {
        let tag = button(&html, &format!("Kill {slug} and take over"));
        assert!(
            tag.contains(&format!(r#"hx-post="/console/stations/{slug}/takeover""#)),
            "{tag}"
        );
        assert!(!tag.contains("disabled"), "{tag}");
    }
}

#[test]
fn no_station_can_be_taken_over_while_the_standby_serves_another() {
    // cedar is served by the standby, so alder's takeover is off.
    let html = coverage_panel(&sample_coverage()).into_string();
    let tag = button(&html, "Kill alder and take over");
    assert!(tag.contains("disabled"), "{tag}");
    assert!(
        !tag.contains("hx-post"),
        "a disabled button posts nothing: {tag}"
    );
    assert!(
        !html.contains("/console/stations/alder/takeover"),
        "no takeover is offered"
    );
    assert!(
        html.contains("The standby serves cedar"),
        "the console says why"
    );
}

#[test]
fn a_missing_covered_reading_is_named_as_a_broken_invariant() {
    let mut stations = sample_coverage();
    stations[0].broken = 2;
    let html = coverage_panel(&stations).into_string();
    assert!(html.contains("2 covered readings are missing"));
}

#[test]
fn a_station_with_no_store_says_so() {
    let mut stations = sample_coverage();
    stations[0].ready = false;
    stations[0].rows.clear();
    let html = coverage_panel(&stations).into_string();
    assert!(html.contains("No reading store is open"));
    assert!(
        coverage_panel(&[])
            .into_string()
            .contains("No station reports")
    );
}
