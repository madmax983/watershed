//! Act 3, the drought: R7 and invariant I-7.
//!
//! The ledger tests are plain. The other tests start the real binaries.
//! Nothing is mocked. Every wait polls for a state with a deadline.

#![allow(clippy::expect_used, reason = "tests")]

mod common;

use std::time::Duration;

use basin::coverage::Coverage;
use basin::river::River;
use common::{Basin, Station, eventually};
use serde_json::Value;
use watershed_confluence::drought::{CoverageView, Ledger, SeenReading, parse_coverage};
use watershed_confluence::plan::Plan;

const DEADLINE: Duration = Duration::from_mins(1);
const HEADWATER: &str = "alder";

fn seen(id: &str, coverage: Coverage) -> SeenReading {
    SeenReading {
        id: id.to_owned(),
        stage_cm: 10,
        at_ms: 1,
        epoch: 1,
        coverage: Some(coverage),
    }
}

const fn view(total: u64, readings: Vec<SeenReading>) -> CoverageView {
    CoverageView {
        ready: true,
        detail: String::new(),
        total,
        epoch: Some(1),
        readings,
    }
}

fn ids(rows: &[&watershed_confluence::drought::LedgerRow]) -> Vec<String> {
    rows.iter().map(|r| r.id.clone()).collect()
}

#[test]
fn a_reading_that_goes_away_is_lost_or_broken_by_its_past() {
    let mut ledger = Ledger::default();
    ledger.observe(&view(
        2,
        vec![
            seen("b1-0", Coverage::Covered),
            seen("b1-1", Coverage::Pending),
        ],
    ));
    assert!(ledger.lost().is_empty() && ledger.broken().is_empty());
    ledger.observe(&view(1, vec![seen("b1-1", Coverage::Stale)]));
    assert_eq!(
        ids(&ledger.broken()),
        ["b1-0"],
        "a covered reading went away"
    );
    assert!(ledger.lost().is_empty());

    let mut ledger = Ledger::default();
    ledger.observe(&view(
        2,
        vec![
            seen("b1-0", Coverage::Covered),
            seen("b1-1", Coverage::Pending),
        ],
    ));
    ledger.observe(&view(1, vec![seen("b1-0", Coverage::Stale)]));
    assert_eq!(ids(&ledger.lost()), ["b1-1"], "the design permits this");
    assert!(ledger.broken().is_empty());
    assert_eq!(ledger.count("stale"), 1);
}

#[test]
fn a_partial_or_closed_report_marks_nothing_absent() {
    let mut ledger = Ledger::default();
    ledger.observe(&view(1, vec![seen("b1-0", Coverage::Covered)]));
    // Boundary: the station has two readings and sent one.
    ledger.observe(&view(2, vec![seen("b1-1", Coverage::Pending)]));
    assert!(ledger.broken().is_empty() && ledger.lost().is_empty());
    let closed = CoverageView {
        ready: false,
        detail: "opening the databases".to_owned(),
        total: 0,
        epoch: None,
        readings: Vec::new(),
    };
    ledger.observe(&closed);
    assert!(ledger.broken().is_empty() && ledger.lost().is_empty());
    assert!(!ledger.ready);
    assert_eq!(ledger.readings.len(), 2);
}

#[test]
fn a_reading_once_covered_stays_judged_as_covered() {
    // Regression: after a takeover the station says "stale" for a covered
    // reading. If it then goes away, that is still a broken I-7.
    let mut ledger = Ledger::default();
    ledger.observe(&view(1, vec![seen("b1-0", Coverage::Covered)]));
    ledger.observe(&view(1, vec![seen("b1-0", Coverage::Stale)]));
    ledger.observe(&view(0, Vec::new()));
    assert_eq!(ids(&ledger.broken()), ["b1-0"]);
    assert_eq!(parse_coverage("covered"), Some(Coverage::Covered));
    assert_eq!(parse_coverage("Covered"), None, "the words are exact");
}

fn ledger(b: &Basin, slug: &str) -> Value {
    let (status, body) = b.get("/api/coverage");
    assert_eq!(status, 200, "{body}");
    let all: Value = serde_json::from_str(&body).expect("json");
    all[slug].clone()
}

fn present(l: &Value, word: &str) -> Vec<String> {
    l["readings"]
        .as_object()
        .map(|m| {
            m.values()
                .filter(|r| r["present"] == true && r["last"] == word)
                .filter_map(|r| r["id"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn ever_covered(l: &Value) -> Vec<String> {
    l["readings"]
        .as_object()
        .map(|m| {
            m.values()
                .filter(|r| r["ever_covered"] == true)
                .filter_map(|r| r["id"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn no_broken(l: &Value) {
    assert_eq!(
        l["broken"].as_array().map_or(0, Vec::len),
        0,
        "I-7: a covered reading went away: {l}"
    );
}

#[test]
#[allow(clippy::too_many_lines, reason = "one act, told in order")]
fn act_three_the_drought() {
    let basin = Basin::start();
    basin.wait_for("the headwater store", DEADLINE, |b| {
        ledger(b, HEADWATER)["ready"] == true
    });

    // Entry 28: a reading is pending, then covered once the replica has it.
    let (status, page) = basin.post("/console/flood", None);
    assert_eq!(status, 200, "{page}");
    assert!(page.contains("id=\"coverage\""));
    basin.wait_for("every flood reading covered", DEADLINE, |b| {
        let l = ledger(b, HEADWATER);
        present(&l, "covered").len() >= 6 && present(&l, "pending").is_empty()
    });
    let covered = ever_covered(&ledger(&basin, HEADWATER));

    // A second flood, then kill -9 at once: some readings are pending.
    assert_eq!(basin.post("/console/flood", None).0, 200);
    let before = ledger(&basin, HEADWATER);
    let (status, page) = basin.post(&format!("/console/stations/{HEADWATER}/takeover"), None);
    assert_eq!(status, 200, "{page}");
    assert!(page.contains("served by standby"), "the console says so");

    // R7: the standby restores both fleets and serves every covered reading.
    basin.wait_for("the standby to serve the station", DEADLINE, |b| {
        let l = ledger(b, HEADWATER);
        l["served_by"] == "standby"
            && l["ready"] == true
            && l["reports"].as_u64() > before["reports"].as_u64().map(|n| n + 2)
            && present(&l, "pending").is_empty()
    });
    let after = ledger(&basin, HEADWATER);
    no_broken(&after);
    let stale = present(&after, "stale");
    for id in &covered {
        assert!(
            stale.contains(id),
            "covered {id} is back, and stale: {after}"
        );
    }
    let lost: Vec<String> = after["lost"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    for id in &lost {
        assert!(!covered.contains(id), "{id} was covered and is lost");
    }
    let old_epoch = before["epoch"].as_u64().expect("an epoch before");
    eventually("a bound of the new epoch", DEADLINE, || {
        ledger(&basin, HEADWATER)["epoch"].as_u64() > Some(old_epoch)
    });

    // A reading of the new epoch is pending, then covered.
    assert_eq!(basin.post("/console/flood", None).0, 200);
    basin.wait_for("a covered reading of the new epoch", DEADLINE, |b| {
        let l = ledger(b, HEADWATER);
        l["readings"].as_object().is_some_and(|m| {
            m.values().any(|r| {
                r["present"] == true
                    && r["last"] == "covered"
                    && r["epoch"].as_u64() > Some(old_epoch)
            })
        })
    });
    let served = ever_covered(&ledger(&basin, HEADWATER));

    // The station comes back; the standby waits again. Nothing covered is
    // lost on the way back either.
    let (status, body) = basin.post(&format!("/console/stations/{HEADWATER}/giveback"), None);
    assert_eq!(status, 200, "{body}");
    basin.wait_for("the station to serve itself", DEADLINE, |b| {
        let l = ledger(b, HEADWATER);
        let stale = present(&l, "stale");
        l["served_by"] == HEADWATER
            && l["ready"] == true
            && served.iter().all(|id| stale.contains(id))
    });
    no_broken(&ledger(&basin, HEADWATER));
    let (_, page) = basin.get("/console");
    assert!(
        page.contains("reading-solid"),
        "the console colours readings"
    );
}

fn station_vars(plan: &Plan, slug: &str) -> Vec<(String, String)> {
    plan.env_for(plan.member(slug).expect("a station"))
}

fn borrowed(vars: &[(String, String)]) -> Vec<(&str, String)> {
    vars.iter().map(|(k, v)| (k.as_str(), v.clone())).collect()
}

#[test]
fn a_station_reports_its_hydro_fleet_in_health() {
    let dir = tempfile::tempdir().expect("tempdir");
    let plan = Plan::create(&dir.path().join("run"), &River::watershed()).expect("plan");
    let station = Station::start(
        &dir.path().join("alder.sock"),
        &dir.path().join("alder.log"),
        &borrowed(&station_vars(&plan, HEADWATER)),
    );
    eventually("health with both fleets", DEADLINE, || {
        let (status, body) = station.request("GET", "/actuator/health", None);
        status == 200
            && body.contains("replication:fleet:hydro")
            && body.contains("\"replication:fleet\"")
    });
    eventually("the reading store", DEADLINE, || {
        let (status, body) = station.request("GET", "/coverage", None);
        status == 200 && body.contains("\"ready\":true")
    });
}

#[test]
fn a_second_fleet_on_the_fleet_root_is_refused_at_boot() {
    // Entry 60: two fleets may not ship from one root.
    let dir = tempfile::tempdir().expect("tempdir");
    let plan = Plan::create(&dir.path().join("run"), &River::watershed()).expect("plan");
    let mut vars = station_vars(&plan, HEADWATER);
    let root = vars
        .iter()
        .find(|(k, _)| k == "AUTUMN_DATABASE__FLEET__ROOT")
        .map(|(_, v)| v.clone())
        .expect("a fleet root");
    vars.retain(|(k, _)| k != watershed_station::settings::HYDRO_ROOT_VAR);
    vars.push((watershed_station::settings::HYDRO_ROOT_VAR.to_owned(), root));
    let log = dir.path().join("alder.log");
    let mut station = Station::start(&dir.path().join("alder.sock"), &log, &borrowed(&vars));
    let status = station.wait_exit(DEADLINE).expect("the station exits");
    assert_eq!(status.code(), Some(1), "a refused boot exits with 1");
    let text = std::fs::read_to_string(&log).expect("log");
    assert!(text.contains("FleetRootShared"), "{text}");
    assert!(text.contains("give each fleet its own root"), "{text}");
}
