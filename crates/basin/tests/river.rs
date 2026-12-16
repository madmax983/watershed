//! Tests for the river graph and the flow rule.
#![allow(clippy::expect_used, reason = "test helpers")]
use std::collections::BTreeMap;

use basin::flow::FlowRule;
use basin::ids::StationSlug;
use basin::river::{Kind, River, RiverError, StationSpec};
use proptest::prelude::*;

fn slug(s: &str) -> StationSlug {
    StationSlug::new(s).expect("valid slug")
}

#[test]
fn watershed_has_six_stations_and_one_mouth() {
    let river = River::watershed();
    assert_eq!(river.len(), 6);
    assert_eq!(river.mouth().as_str(), "fen");
    let heads: Vec<_> = river.headwaters().map(StationSlug::as_str).collect();
    assert_eq!(heads, ["alder", "birch", "dunlin"]);
    assert_eq!(river.downstream(&slug("alder")), Some(&slug("cedar")));
    assert_eq!(river.downstream(&slug("fen")), None);
    let up: Vec<_> = river
        .upstream(&slug("elm"))
        .map(StationSlug::as_str)
        .collect();
    assert_eq!(up, ["cedar", "dunlin"]);
    assert_eq!(river.kind(&slug("cedar")), Some(Kind::Mid));
    assert_eq!(river.kind(&slug("fen")), Some(Kind::Mouth));
    assert_eq!(river.kind(&slug("stranger")), None);
}

#[test]
fn topological_order_puts_upstream_first() {
    let river = River::watershed();
    let order: Vec<_> = river.topo_order().iter().map(StationSlug::as_str).collect();
    for spec in river.stations() {
        if let Some(down) = &spec.downstream {
            let a = order.iter().position(|s| *s == spec.slug.as_str());
            let b = order.iter().position(|s| *s == down.as_str());
            assert!(a < b, "{} before {}", spec.slug, down);
        }
    }
}

#[test]
fn refuses_bad_graphs() {
    let s = |name: &str, down: Option<&str>| StationSpec {
        slug: slug(name),
        downstream: down.map(slug),
        position: (0, 0),
    };
    assert_eq!(River::new(vec![]), Err(RiverError::Empty));
    assert_eq!(
        River::new(vec![s("a", None), s("a", None)]),
        Err(RiverError::Duplicate(slug("a")))
    );
    assert_eq!(
        River::new(vec![s("a", Some("b"))]),
        Err(RiverError::UnknownDownstream(slug("b")))
    );
    assert_eq!(
        River::new(vec![s("a", None), s("b", None)]),
        Err(RiverError::Mouths(2))
    );
    assert_eq!(
        River::new(vec![s("a", Some("b")), s("b", Some("a")), s("c", None)]),
        Err(RiverError::Cycle)
    );
    let many: Vec<_> = (0..7)
        .map(|i| {
            let name = format!("s{i}");
            StationSpec {
                slug: slug(&name),
                downstream: if i == 6 {
                    None
                } else {
                    Some(slug(&format!("s{}", i + 1)))
                },
                position: (0, 0),
            }
        })
        .collect();
    assert_eq!(River::new(many), Err(RiverError::TooMany(7)));
}

#[test]
fn flow_rule_happy_path() {
    let rule = FlowRule::default();
    assert_eq!(rule.discharge(&[], 0), 0);
    assert_eq!(
        rule.discharge(&[100, 50], 2),
        150 + 2 * rule.rain_gain_lps_per_mm
    );
    assert_eq!(rule.stage_cm(0), rule.base_stage_cm);
    assert!(rule.stage_cm(1000) > rule.stage_cm(100));
}

#[test]
fn flow_rule_saturates() {
    let rule = FlowRule::default();
    assert_eq!(rule.discharge(&[u32::MAX, 1], 0), u32::MAX);
    assert_eq!(rule.discharge(&[], u32::MAX), u32::MAX);
    let steep = FlowRule {
        cm_per_100_lps: 1000,
        ..rule
    };
    assert_eq!(steep.stage_cm(u32::MAX), u32::MAX);
    assert_eq!(rule.stage_cm(u32::MAX), 214_748_384);
}

#[test]
fn route_carries_rain_to_the_mouth() {
    let river = River::watershed();
    let rule = FlowRule::default();
    let mut rain = BTreeMap::new();
    rain.insert(slug("alder"), 3);
    rain.insert(slug("dunlin"), 1);
    let flow = river.route(&rule, &rain);
    assert_eq!(flow[&slug("alder")], 3 * rule.rain_gain_lps_per_mm);
    assert_eq!(flow[&slug("birch")], 0);
    assert_eq!(flow[&slug("cedar")], 3 * rule.rain_gain_lps_per_mm);
    assert_eq!(flow[&slug("fen")], 4 * rule.rain_gain_lps_per_mm);
}

proptest! {
    /// Water is not lost or made between the headwaters and the mouth.
    #[test]
    fn mouth_discharge_is_the_sum_of_all_rain(rain in proptest::collection::vec(0u32..1000, 6)) {
        let river = River::watershed();
        let rule = FlowRule::default();
        let map: BTreeMap<_, _> = river.topo_order().iter().cloned().zip(rain.iter().copied()).collect();
        let flow = river.route(&rule, &map);
        let expected: u64 = rain.iter().map(|r| u64::from(*r) * u64::from(rule.rain_gain_lps_per_mm)).sum();
        prop_assert_eq!(u64::from(flow[river.mouth()]), expected);
    }

    /// More inflow or more rain never lowers discharge or stage.
    #[test]
    fn flow_rule_is_monotone(a in 0u32..1_000_000, b in 0u32..1_000_000, r in 0u32..1000, extra in 0u32..1000) {
        let rule = FlowRule::default();
        prop_assert!(rule.discharge(&[a, b], r) <= rule.discharge(&[a, b.saturating_add(extra)], r));
        prop_assert!(rule.discharge(&[a, b], r) <= rule.discharge(&[a, b], r.saturating_add(extra)));
        prop_assert!(rule.stage_cm(a) <= rule.stage_cm(a.saturating_add(extra)));
    }
}

/// The fixed river is built with no runtime check. `River::new` on its
/// stations gives the same river: the same order and the same mouth.
#[test]
fn the_fixed_river_is_what_new_makes_of_it() {
    let river = River::watershed();
    assert_eq!(River::new(river.stations().to_vec()), Ok(river));
}
