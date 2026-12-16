//! Station state: rain and inflow give a level by the basin flow rule.

#![allow(clippy::expect_used, reason = "test helpers")]

use basin::flow::FlowRule;
use basin::ids::StationSlug;
use proptest::prelude::*;
use watershed_station::core::{Role, StationCore};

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
