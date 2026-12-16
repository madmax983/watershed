//! Station state: rain and inflow give a level by the basin flow rule.

#![allow(clippy::expect_used, reason = "test helpers")]

use std::sync::{Arc, Mutex};

use basin::flow::FlowRule;
use basin::ids::StationSlug;
use proptest::prelude::*;
use tokio::sync::oneshot;
use watershed_station::api::Level;
use watershed_station::core::{Change, Role, StationCore};

fn slug(s: &str) -> StationSlug {
    StationSlug::new(s).expect("valid slug")
}

fn station(s: &str) -> StationCore {
    StationCore::new(Role::Station { slug: slug(s) })
}

#[test]
fn a_dry_station_has_base_stage() {
    let core = station("alder");
    let level = core.level().expect("a station has a level");
    assert_eq!(level.station, slug("alder"));
    assert_eq!(level.discharge_lps, 0);
    assert_eq!(level.stage_cm, FlowRule::default().base_stage_cm);
    assert_eq!(core.readings(), 0);
}

#[test]
fn rain_follows_the_flow_rule_and_commits_a_reading() {
    let core = station("alder");
    let level = core.rain(5, 1_000).expect("station");
    let rule = FlowRule::default();
    assert_eq!(level.discharge_lps, rule.discharge(&[], 5));
    assert_eq!(level.stage_cm, rule.stage_cm(level.discharge_lps));
    assert_eq!(level.at_ms, 1_000);
    assert_eq!(core.readings(), 1);
}

#[test]
fn inflow_from_two_reaches_adds_up() {
    let core = station("cedar");
    core.inflow(slug("alder"), 100, 1).expect("station");
    let level = core.inflow(slug("birch"), 50, 2).expect("station");
    assert_eq!(level.discharge_lps, 150);
    assert_eq!(core.readings(), 2);
}

#[test]
fn a_new_report_replaces_the_old_one_from_the_same_reach() {
    let core = station("cedar");
    core.inflow(slug("alder"), 100, 1).expect("station");
    let level = core.inflow(slug("alder"), 30, 2).expect("station");
    assert_eq!(level.discharge_lps, 30);
}

#[test]
fn standby_and_stranger_have_no_level() {
    for role in [Role::Standby, Role::Stranger] {
        let core = StationCore::new(role);
        assert!(core.level().is_none());
        assert!(core.rain(3, 1).is_none());
        assert!(core.inflow(slug("alder"), 1, 1).is_none());
        assert_eq!(core.readings(), 0);
    }
}

#[test]
fn role_labels() {
    assert_eq!(Role::Station { slug: slug("fen") }.label(), "station");
    assert_eq!(Role::Standby.label(), "standby");
    assert_eq!(Role::Stranger.label(), "stranger");
}

proptest! {
    /// Discharge is never less than the sum of the inflows (boundary: saturation).
    #[test]
    fn discharge_covers_inflow(a in any::<u32>(), b in any::<u32>(), rain in 0u32..1000) {
        let core = station("elm");
        core.inflow(slug("cedar"), a, 1).expect("station");
        let level = core.inflow(slug("dunlin"), b, 2).expect("station");
        let level = if rain > 0 { core.rain(rain, 3).expect("station") } else { level };
        prop_assert!(u64::from(level.discharge_lps) >= (u64::from(a) + u64::from(b)).min(u64::from(u32::MAX)));
    }
}

#[test]
fn resume_takes_up_a_restored_count_and_never_lowers_it() {
    let core = station("alder");
    core.resume(7, 1_234);
    assert_eq!(core.readings(), 7);
    assert_eq!(core.level().expect("level").at_ms, 1_234);
    core.resume(3, 10);
    assert_eq!(core.readings(), 7, "a smaller count does not lower it");
    assert_eq!(core.level().expect("level").at_ms, 1_234);
}

/// A reading that the store refuses changes nothing: not the level, not
/// the count, not the time.
#[tokio::test]
async fn a_refused_commit_changes_nothing() {
    let core = station("alder");
    let before = core.rain(2, 1).expect("station");
    let refused = core
        .record(Change::Rain { mm: 9 }, 2, |_| async {
            Err("not the owner")
        })
        .await;
    assert_eq!(refused, Err("not the owner"));
    assert_eq!(core.level(), Some(before));
    assert_eq!(core.readings(), 1);
}

/// A kept reading changes the level to the level that the store kept.
#[tokio::test]
async fn a_kept_commit_shows_the_kept_level() {
    let core = station("cedar");
    let kept = Mutex::new(None);
    let change = Change::Inflow {
        from: slug("alder"),
        discharge_lps: 100,
    };
    let level = core
        .record(change, 5, |l| {
            *kept.lock().expect("lock") = Some(l);
            async { Ok::<(), ()>(()) }
        })
        .await
        .expect("kept")
        .expect("station");
    assert_eq!(level.discharge_lps, 100);
    assert_eq!(level.at_ms, 5);
    assert_eq!(kept.into_inner().expect("lock"), Some(level.clone()));
    assert_eq!(core.level(), Some(level));
    assert_eq!(core.readings(), 1);
}

/// Boundary: a process that is not a station keeps nothing.
#[tokio::test]
async fn a_standby_records_nothing() {
    let core = StationCore::new(Role::Standby);
    let called = Mutex::new(false);
    let out = core
        .record(Change::Rain { mm: 1 }, 1, |_| {
            *called.lock().expect("lock") = true;
            async { Ok::<(), ()>(()) }
        })
        .await;
    assert_eq!(out, Ok(None));
    assert!(!called.into_inner().expect("lock"), "no commit");
}

/// Two readings at once commit one after the other. The last level that
/// the store keeps is the level that the station shows.
#[tokio::test]
async fn readings_commit_in_the_order_that_the_station_shows() {
    let core = Arc::new(station("cedar"));
    let log: Arc<Mutex<Vec<Level>>> = Arc::default();
    let (inside_tx, inside_rx) = oneshot::channel();
    let (go_tx, go_rx) = oneshot::channel::<()>();
    let first = tokio::spawn({
        let (core, log) = (Arc::clone(&core), Arc::clone(&log));
        async move {
            core.record(Change::Rain { mm: 5 }, 1, |l| async move {
                let _ = inside_tx.send(());
                go_rx.await.map_err(|_| "the test stopped")?;
                log.lock().expect("lock").push(l);
                Ok::<(), &str>(())
            })
            .await
        }
    });
    inside_rx.await.expect("the first commit starts");
    let second = tokio::spawn({
        let (core, log) = (Arc::clone(&core), Arc::clone(&log));
        async move {
            let change = Change::Inflow {
                from: slug("alder"),
                discharge_lps: 100,
            };
            core.record(change, 2, |l| async move {
                log.lock().expect("lock").push(l);
                Ok::<(), &str>(())
            })
            .await
        }
    });
    // Give the second reading every chance to commit first. The test
    // runtime has one thread, so each yield runs it until it waits.
    for _ in 0..64 {
        tokio::task::yield_now().await;
    }
    go_tx.send(()).expect("the first commit waits");
    first.await.expect("join").expect("kept").expect("station");
    let last = second.await.expect("join").expect("kept").expect("station");
    let rule = FlowRule::default();
    assert_eq!(
        last.discharge_lps,
        rule.discharge(&[100], 5),
        "both readings"
    );
    let log = log.lock().expect("lock").clone();
    assert_eq!(log.len(), 2);
    assert_eq!(
        log.last(),
        Some(&last),
        "the store kept the last level last"
    );
    assert_eq!(core.level(), Some(last));
    assert_eq!(core.readings(), 2);
}
