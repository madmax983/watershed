//! Station views from the console's gauges.
#![allow(clippy::expect_used, reason = "tests")]

use basin::ids::StationSlug;
use basin::lifecycle::StationState;
use watershed_confluence::edge::views::{History, RECENT, station_name, station_view};
use watershed_confluence::gauges::{Gauge, StationStatus};

fn slug(s: &str) -> StationSlug {
    StationSlug::new(s).expect("slug")
}

fn gauge(at_ms: u64, discharge_lps: u32) -> Gauge {
    Gauge {
        station: slug("alder"),
        stage_cm: 40,
        discharge_lps,
        at_ms,
    }
}

fn flowing(g: Gauge) -> StationStatus {
    let mut status = StationStatus::starting();
    status.observe(Some((g, None)), 0);
    status
}

#[test]
fn the_name_is_the_slug_in_words() {
    assert_eq!(station_name(&slug("alder")), "Alder");
    assert_eq!(station_name(&slug("long-reach-2")), "Long reach 2");
}

#[test]
fn a_view_carries_the_latest_gauge() {
    let view = station_view(
        &slug("alder"),
        (100, 200),
        &flowing(gauge(3_600_000, 77)),
        &[],
    );
    let latest = view.latest.expect("latest");
    assert_eq!(latest.discharge_lps, 77);
    assert_eq!(latest.state, StationState::Flowing);
    assert_eq!(latest.at, "01:00:00");
    assert_eq!(view.name, "Alder");
}

#[test]
fn a_station_with_no_gauge_has_no_latest_reading() {
    let view = station_view(&slug("alder"), (0, 0), &StationStatus::starting(), &[]);
    assert!(view.latest.is_none());
    assert!(view.recent.is_empty());
}

#[test]
fn the_same_status_gives_the_same_json() {
    let status = flowing(gauge(1000, 5));
    let a = station_view(&slug("alder"), (1, 2), &status, &[]).to_json();
    let b = station_view(&slug("alder"), (1, 2), &status, &[]).to_json();
    assert_eq!(a, b);
}

#[test]
fn history_keeps_new_readings_newest_first_up_to_the_limit() {
    let mut history = History::default();
    let alder = slug("alder");
    history.observe(&alder, &gauge(1000, 1));
    history.observe(&alder, &gauge(1000, 1));
    assert_eq!(history.recent(&alder).len(), 1, "the same reading twice");
    for i in 2..20 {
        history.observe(&alder, &gauge(i * 1000, u32::try_from(i).expect("small")));
    }
    let recent = history.recent(&alder);
    assert_eq!(recent.len(), RECENT);
    assert_eq!(recent[0].discharge_lps, 19);
    assert!(history.recent(&slug("birch")).is_empty());
}
