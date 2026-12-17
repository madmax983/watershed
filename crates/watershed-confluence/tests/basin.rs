//! Real-process tests for Act 2: R1, R2, R3, I-1, I-2 and I-3.
//!
//! These start the real binaries. Nothing is mocked. Every wait polls for a
//! state with a deadline; no step sleeps for a fixed time.

#![allow(clippy::expect_used, reason = "tests")]

mod common;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use common::Basin;
use serde_json::Value;
use watershed_confluence::gauges::{DRY_AFTER, now_ms};

const STATIONS: [&str; 6] = ["alder", "birch", "cedar", "dunlin", "elm", "fen"];
const DEADLINE: Duration = Duration::from_mins(1);

fn state(report: &Value, slug: &str) -> String {
    report["stations"][slug]["state"]
        .as_str()
        .unwrap_or("")
        .to_owned()
}

fn totals(report: &Value) -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    out.insert(
        "confluence".to_owned(),
        report["total"].as_u64().unwrap_or(0),
    );
    for s in STATIONS {
        if let Some(t) = report["stations"][s]["membership"]["total"].as_u64() {
            out.insert(s.to_owned(), t);
        }
    }
    if let Some(t) = report["standby"]["total"].as_u64() {
        out.insert("standby".to_owned(), t);
    }
    out
}

/// I-2: no member's total goes down. Compare each total with the last one
/// seen, then remember it.
fn never_down(seen: &RefCell<BTreeMap<String, u64>>, now: &BTreeMap<String, u64>) {
    let mut seen = seen.borrow_mut();
    for (member, total) in now {
        let before = seen.get(member).copied().unwrap_or(0);
        assert!(
            *total >= before,
            "{member} total went down: {before} -> {total}"
        );
        seen.insert(member.clone(), *total);
    }
}

fn one_total(t: &BTreeMap<String, u64>) -> bool {
    let distinct: BTreeSet<_> = t.values().collect();
    t.len() == 8 && distinct.len() == 1 && t.values().all(|v| *v > 0)
}

/// Milliseconds since the confluence last heard from `slug`.
fn silent_ms(report: &Value, slug: &str) -> u64 {
    report["stations"][slug]["last_ok_ms"]
        .as_u64()
        .map_or(0, |at| now_ms().saturating_sub(at))
}

fn all_flowing(b: &Basin) -> bool {
    let r = b.report();
    STATIONS.iter().all(|s| state(&r, s) == "flowing")
}

#[test]
#[allow(clippy::too_many_lines, reason = "one act, told in order")]
fn act_two_the_basin() {
    let basin = Basin::start();

    // R1: one command gives six stations, a standby and a confluence.
    basin.wait_for("six flowing stations", DEADLINE, all_flowing);
    basin.wait_for("eight members on every node", DEADLINE, |b| {
        let r = b.report();
        r["members"].as_array().map_or(0, Vec::len) == 8
            && STATIONS
                .iter()
                .all(|s| r["stations"][s]["membership"]["members"].as_u64() == Some(8))
            && r["standby"]["members"].as_u64() == Some(8)
    });
    let (status, page) = basin.get("/console");
    assert_eq!(status, 200);
    for s in STATIONS {
        assert!(page.contains(s), "the console shows {s}");
    }

    // R3 and I-2: increments on any station give the same total everywhere,
    // and no member's total ever goes down.
    let seen = RefCell::new(BTreeMap::new());
    for _ in 0..3 {
        assert_eq!(basin.post("/console/rain", None).0, 200);
    }
    basin.wait_for("one total on every member", DEADLINE, |b| {
        let t = totals(&b.report());
        never_down(&seen, &t);
        one_total(&t)
    });

    // R2 and I-1: a stranger with the cluster secret but no listing is
    // refused by every member, and the refusals are counted.
    assert_eq!(basin.post("/console/stranger", None).0, 200);
    basin.wait_for("every member to refuse the stranger", DEADLINE, |b| {
        let r = b.report();
        r["stranger_running"] == true
            && r["refusals"]
                .as_object()
                .is_some_and(|m| m.len() == 7 && m.values().all(|v| v.as_u64() > Some(0)))
    });
    let r = basin.report();
    let members = r["members"].as_array().expect("members");
    assert_eq!(members.len(), 8, "the stranger never joins: {members:?}");
    assert!(
        !members
            .iter()
            .any(|m| m.as_str().is_some_and(|m| m.starts_with("stranger")))
    );

    // I-3: a call to a peer the station does not name fails in the client.
    let (status, body) = basin.post("/api/dial", Some(r#"{"from":"alder","to":"stranger"}"#));
    assert_eq!(status, 200, "{body}");
    let dial: Value = serde_json::from_str(&body).expect("json");
    assert_eq!(dial["ok"], false);
    assert!(
        dial["detail"]
            .as_str()
            .is_some_and(|d| d.contains("is not a peer this app named")),
        "{dial}"
    );
    let (_, body) = basin.post("/api/dial", Some(r#"{"from":"alder","to":"fen"}"#));
    let dial: Value = serde_json::from_str(&body).expect("json");
    assert_eq!(dial["ok"], true, "{dial}");
    assert_eq!(
        dial["detail"].as_str().map(str::len),
        Some(64),
        "fen saw alder's id"
    );

    // Flow: the mouth carries the sum of every headwater.
    basin.wait_for("rain to reach the mouth", DEADLINE, |b| {
        let r = b.report();
        let head: u64 = ["alder", "birch", "dunlin"]
            .iter()
            .filter_map(|s| r["stations"][s]["gauge"]["discharge_lps"].as_u64())
            .sum();
        head > 0 && r["stations"]["fen"]["gauge"]["discharge_lps"].as_u64() == Some(head)
    });

    // I-2 across a partition. elm is frozen while it rains, for longer
    // than the dry limit. After the thaw, every total is one again, no
    // total went down, and elm never reads dry.
    let dry_ms = u64::try_from(DRY_AFTER.as_millis()).expect("ms");
    let before = totals(&basin.report())["confluence"];
    assert_eq!(basin.post("/console/stations/elm/freeze", None).0, 200);
    assert_eq!(state(&basin.report(), "elm"), "frozen");
    assert_eq!(basin.post("/console/rain", None).0, 200);
    basin.wait_for("the rain on every member but frozen elm", DEADLINE, |b| {
        let r = b.report();
        let t = totals(&r);
        never_down(&seen, &t);
        let others: BTreeSet<u64> = t
            .iter()
            .filter(|(m, _)| m.as_str() != "elm")
            .map(|(_, v)| *v)
            .collect();
        assert_eq!(state(&r, "elm"), "frozen");
        others.len() == 1 && others.iter().all(|v| *v > before) && silent_ms(&r, "elm") > dry_ms
    });
    let thawed_at = now_ms();
    assert_eq!(basin.post("/console/stations/elm/thaw", None).0, 200);
    // A poll that was in flight at the thaw ends within two call timeouts.
    basin.wait_for("elm to catch up after the thaw", DEADLINE, |b| {
        let r = b.report();
        assert_ne!(
            state(&r, "elm"),
            "dry",
            "a thawed elm that answers reads dry"
        );
        let t = totals(&r);
        never_down(&seen, &t);
        let heard = r["stations"]["elm"]["last_ok_ms"].as_u64().unwrap_or(0);
        one_total(&t) && heard > thawed_at + 2 * dry_ms && state(&r, "elm") == "flowing"
    });

    // Kill: the reach goes dry and says since when; peers drop it.
    assert_eq!(basin.post("/console/stations/dunlin/kill", None).0, 200);
    let r = basin.report();
    assert_eq!(state(&r, "dunlin"), "dry");
    assert!(r["stations"]["dunlin"]["since_ms"].as_u64().is_some());
    let (_, map) = basin.get("/console/map");
    assert!(map.contains("dry since"), "a dry reach says since when");
    basin.wait_for("peers to drop dunlin", DEADLINE, |b| {
        b.report()["members"].as_array().map_or(0, Vec::len) == 7
    });
    // The total does not go down when a member dies.
    never_down(&seen, &totals(&basin.report()));

    // Restart: the reach restores and flows; the cluster is whole again.
    assert_eq!(basin.post("/console/stations/dunlin/restart", None).0, 200);
    basin.wait_for("dunlin to flow again", Duration::from_secs(90), |b| {
        state(&b.report(), "dunlin") == "flowing"
    });
    basin.wait_for("eight members again", DEADLINE, |b| {
        b.report()["members"].as_array().map_or(0, Vec::len) == 8
    });

    // Wrong input gets a stated error.
    assert_eq!(basin.post("/console/stations/nowhere/kill", None).0, 404);
    assert_eq!(basin.post("/console/stations/alder/flood", None).0, 404);
}
