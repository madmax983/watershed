//! The console state of one station, poll by poll.
//!
//! These tests are plain: no process starts.

#![allow(clippy::expect_used, reason = "tests")]

use basin::ids::StationSlug;
use basin::lifecycle::{StationEvent, StationState};
use watershed_confluence::gauges::{BOOT_DEADLINE, DRY_AFTER, Gauge, Membership, StationStatus};

const T: u64 = 1_000_000;

fn ms(d: std::time::Duration) -> u64 {
    u64::try_from(d.as_millis()).expect("ms")
}

fn gauge() -> Gauge {
    Gauge {
        station: StationSlug::new("elm").expect("slug"),
        stage_cm: 10,
        discharge_lps: 5,
        at_ms: T,
    }
}

/// What a station that answers gives one poll.
fn answer() -> (Gauge, Option<Membership>) {
    (gauge(), None)
}

fn flowing_at(t: u64) -> StationStatus {
    let mut s = StationStatus::starting();
    s.observe(Some(answer()), t);
    assert_eq!(s.state, StationState::Flowing);
    s
}

#[test]
fn a_poll_that_spans_the_thaw_does_not_dry_the_station() {
    // Regression: elm is frozen for 10 s. The poll that started during the
    // freeze times out after the thaw. That one miss must not make elm dry.
    let mut s = flowing_at(T);
    assert!(s.apply(StationEvent::Freeze, T + 100));
    s.observe(None, T + 5_000);
    s.observe(None, T + 10_000);
    assert_eq!(s.state, StationState::Frozen);
    assert!(s.apply(StationEvent::Thaw, T + 10_100));
    s.observe(None, T + 10_200);
    assert_eq!(s.state, StationState::Flowing, "{s:?}");
    s.observe(Some(answer()), T + 10_700);
    assert_eq!(s.state, StationState::Flowing);
}

#[test]
fn a_thawed_station_that_stays_silent_goes_dry() {
    let mut s = flowing_at(T);
    assert!(s.apply(StationEvent::Freeze, T + 100));
    assert!(s.apply(StationEvent::Thaw, T + 10_000));
    s.observe(None, T + 10_100);
    s.observe(None, T + 10_000 + ms(DRY_AFTER) - 1);
    assert_eq!(s.state, StationState::Flowing, "boundary: not yet");
    s.observe(None, T + 10_000 + ms(DRY_AFTER));
    assert_eq!(s.state, StationState::Dry);
}

#[test]
fn one_late_miss_does_not_dry_a_flowing_station() {
    let mut s = flowing_at(T);
    s.observe(None, T + ms(DRY_AFTER) + 10);
    assert_eq!(s.state, StationState::Flowing, "one miss is one slow poll");
    s.observe(None, T + ms(DRY_AFTER) + 500);
    assert_eq!(s.state, StationState::Dry);
}

fn restoring_at(t: u64) -> StationStatus {
    let mut s = flowing_at(t);
    assert!(s.apply(StationEvent::Killed, t));
    assert!(s.apply(StationEvent::RestoreStarted, t));
    s
}

#[test]
fn a_level_answer_does_not_restore_a_station() {
    // Regression: /level answers before the reading store is open.
    let mut s = restoring_at(T);
    s.observe(Some(answer()), T + 1_000);
    assert_eq!(s.state, StationState::Restoring, "{s:?}");
    let generation = s.generation();
    s.observe_store(generation, false, T + 1_500);
    assert_eq!(s.state, StationState::Restoring, "the store is not open");
    s.observe_store(generation, true, T + 2_000);
    assert_eq!(s.state, StationState::Flowing);
}

#[test]
fn a_store_answer_from_before_the_last_change_is_ignored() {
    // The coverage poll read the standby just before a giveback.
    let mut s = restoring_at(T);
    let before = s.generation();
    assert!(s.apply(StationEvent::Killed, T + 10));
    assert!(s.apply(StationEvent::RestoreStarted, T + 10));
    s.observe_store(before, true, T + 20);
    assert_eq!(s.state, StationState::Restoring);
    s.observe_store(s.generation(), true, T + 30);
    assert_eq!(s.state, StationState::Flowing);
}

#[test]
fn a_store_answer_does_not_start_or_thaw_a_station() {
    let mut s = StationStatus::starting();
    s.observe_store(s.generation(), true, T);
    assert_eq!(s.state, StationState::Starting);
    let mut s = flowing_at(T);
    assert!(s.apply(StationEvent::Freeze, T));
    s.observe_store(s.generation(), true, T + 10);
    assert_eq!(s.state, StationState::Frozen);
}

#[test]
fn a_restoring_station_that_never_answers_goes_dry() {
    // A successor that dies at boot must not show "restoring" for good.
    let mut s = restoring_at(T);
    s.observe(None, T + 500);
    s.observe(None, T + ms(BOOT_DEADLINE) - 1);
    assert_eq!(s.state, StationState::Restoring, "boundary: not yet");
    s.observe(None, T + ms(BOOT_DEADLINE));
    assert_eq!(s.state, StationState::Dry);
}

#[test]
fn a_restoring_station_that_answers_stays_restoring_while_the_store_opens() {
    let mut s = restoring_at(T);
    for i in 1..=100 {
        s.observe(Some(answer()), T + i * 500);
    }
    assert_eq!(s.state, StationState::Restoring);
}
