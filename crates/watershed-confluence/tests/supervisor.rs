//! The supervisor's takeover rules, with real station processes.
//!
//! The supervisor starts the real station binary. Nothing is mocked. The
//! tests check which processes run after each call; they do not wait for
//! a restore. Dropping the supervisor kills every process it started.

#![allow(clippy::expect_used, reason = "tests")]

mod common;

use basin::ids::StationSlug;
use basin::river::River;
use watershed_confluence::plan::Plan;
use watershed_confluence::supervisor::{STANDBY, Supervisor, SupervisorError};

fn slug(s: &str) -> StationSlug {
    StationSlug::new(s).expect("slug")
}

/// A supervisor that runs `names`. It lives in `dir`.
async fn running(dir: &std::path::Path, names: &[&str]) -> Supervisor {
    let plan = Plan::create(&dir.join("run"), &River::watershed()).expect("plan");
    let sup = Supervisor::new(plan, common::station_bin_path());
    for name in names {
        sup.start(name).await.expect("start");
        assert!(sup.is_running(name).await, "{name} runs");
    }
    sup
}

#[tokio::test]
async fn a_takeover_kills_the_station_and_starts_its_successor() {
    let dir = tempfile::tempdir().expect("tempdir");
    let sup = running(dir.path(), &["alder", STANDBY]).await;
    sup.takeover(&slug("alder")).await.expect("takeover");
    assert!(!sup.is_running("alder").await, "alder is dead");
    assert!(sup.is_running(STANDBY).await, "the successor runs");
    assert_eq!(sup.served_by(&slug("alder")), STANDBY);
    sup.stop_all().await;
}

#[tokio::test]
async fn a_refused_takeover_kills_nothing() {
    // Regression: the console killed birch, and then the busy standby
    // refused it. birch stayed dead with no successor.
    let dir = tempfile::tempdir().expect("tempdir");
    let sup = running(dir.path(), &["alder", "birch", STANDBY]).await;
    sup.takeover(&slug("alder")).await.expect("takeover");
    let err = sup
        .takeover(&slug("birch"))
        .await
        .expect_err("the standby is busy");
    assert!(
        matches!(&err, SupervisorError::StandbyBusy(by) if by == "alder"),
        "{err}"
    );
    assert!(sup.is_running("birch").await, "birch still runs");
    assert_eq!(sup.served_by(&slug("birch")), "birch");
    sup.stop_all().await;
}

#[tokio::test]
async fn a_mid_station_can_be_taken_over_and_its_upstream_follows() {
    // cedar has upstream stations. After the takeover they send to the
    // standby; after the giveback, to cedar's own process again.
    let dir = tempfile::tempdir().expect("tempdir");
    let sup = running(dir.path(), &["cedar", STANDBY]).await;
    let plan = sup.plan().clone();
    let url = |name: &str| plan.iroh_url(plan.member(name).expect("member"));
    assert_eq!(sup.downstream_url(&slug("alder")), Some(url("cedar")));
    sup.takeover(&slug("cedar"))
        .await
        .expect("cedar can be taken over");
    assert!(!sup.is_running("cedar").await, "cedar is dead");
    assert_eq!(sup.served_by(&slug("cedar")), STANDBY);
    for up in ["alder", "birch"] {
        assert_eq!(sup.downstream_url(&slug(up)), Some(url(STANDBY)), "{up}");
    }
    assert_eq!(
        sup.downstream_url(&slug("cedar")),
        Some(url("elm")),
        "the successor sends on to cedar's downstream"
    );
    assert_eq!(sup.downstream_url(&slug("fen")), None, "the mouth");
    sup.giveback(&slug("cedar")).await.expect("giveback");
    assert_eq!(sup.served_by(&slug("cedar")), "cedar");
    assert_eq!(sup.downstream_url(&slug("alder")), Some(url("cedar")));
    sup.stop_all().await;
}

#[tokio::test]
async fn only_a_station_can_be_taken_over() {
    let dir = tempfile::tempdir().expect("tempdir");
    let sup = running(dir.path(), &[STANDBY]).await;
    let err = sup
        .takeover(&slug("standby"))
        .await
        .expect_err("not a station");
    assert!(matches!(err, SupervisorError::NotAStation(_)), "{err}");
    assert!(
        sup.is_running(STANDBY).await,
        "a refused takeover kills nothing"
    );
    sup.stop_all().await;
}

#[tokio::test]
async fn two_takeovers_at_once_give_the_standby_one_station() {
    // Regression: both calls saw an idle standby. The second respawned it
    // as its own station, and both stations named it as their server.
    let dir = tempfile::tempdir().expect("tempdir");
    let sup = running(dir.path(), &["alder", "birch", STANDBY]).await;
    let (alder, birch) = (slug("alder"), slug("birch"));
    let (a, b) = tokio::join!(sup.takeover(&alder), sup.takeover(&birch));
    assert!(a.is_ok() != b.is_ok(), "one wins: {a:?} {b:?}");
    let (won, lost) = if a.is_ok() {
        ("alder", "birch")
    } else {
        ("birch", "alder")
    };
    assert_eq!(sup.served_by(&slug(won)), STANDBY);
    assert_eq!(
        sup.served_by(&slug(lost)),
        lost,
        "the standby serves one station"
    );
    assert!(sup.is_running(lost).await, "{lost} still runs");
    assert!(!sup.is_running(won).await, "{won} is dead");
    sup.stop_all().await;
}

#[tokio::test]
async fn a_start_waits_for_a_takeover_and_then_refuses() {
    // Regression: a start during a takeover spawned the station next to
    // the successor that was starting as the same station.
    let dir = tempfile::tempdir().expect("tempdir");
    let sup = running(dir.path(), &["alder", STANDBY]).await;
    let alder = slug("alder");
    let (taken, started) = tokio::join!(sup.takeover(&alder), sup.start("alder"));
    taken.expect("takeover");
    assert!(
        matches!(&started, Err(SupervisorError::StandbyBusy(_))),
        "{started:?}"
    );
    assert!(!sup.is_running("alder").await, "one owner: the successor");
    sup.stop_all().await;
}
