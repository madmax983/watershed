//! Act 3 through the console: what a takeover and a giveback must not do.
//!
//! This test starts the real binaries. Nothing is mocked. Every wait polls
//! for a state with a deadline.

#![allow(clippy::expect_used, reason = "tests")]

mod common;

use std::time::Duration;

use common::{Basin, unix_request};
use serde_json::Value;

const DEADLINE: Duration = Duration::from_mins(2);
const STATIONS: [&str; 6] = ["alder", "birch", "cedar", "dunlin", "elm", "fen"];

fn state(b: &Basin, slug: &str) -> String {
    b.report()["stations"][slug]["state"]
        .as_str()
        .unwrap_or("")
        .to_owned()
}

fn ledger(b: &Basin, slug: &str) -> Value {
    let (status, body) = b.get("/api/coverage");
    assert_eq!(status, 200, "{body}");
    let all: Value = serde_json::from_str(&body).expect("json");
    all[slug].clone()
}

/// The process behind `socket` answers: it was not killed.
fn answers(socket: &std::path::Path) -> bool {
    unix_request(socket, "GET", "/basin", None).0 == 200
}

/// The discharge of the process behind `socket`, from `/level`.
fn discharge(socket: &std::path::Path) -> Option<u64> {
    let (status, body) = unix_request(socket, "GET", "/level", None);
    if status != 200 {
        return None;
    }
    serde_json::from_str::<Value>(&body).ok()?["discharge_lps"].as_u64()
}

/// Rain `mm` on the station behind `socket`. Returns its new discharge.
fn rain(socket: &std::path::Path, mm: u32) -> Option<u64> {
    let body = format!(r#"{{"mm":{mm}}}"#);
    let (status, body) = unix_request(socket, "POST", "/rain", Some(&body));
    if status != 200 {
        return None;
    }
    serde_json::from_str::<Value>(&body).ok()?["discharge_lps"].as_u64()
}

/// Rain on both headwaters above cedar, then check that `below` carries
/// their sum: it has heard both reports since the rain. Re-rain on each
/// poll, because a report that fails is sent again only with the next
/// reading.
fn flow_reaches(
    alder: &std::path::Path,
    birch: &std::path::Path,
    mm: u32,
    below: &std::path::Path,
) -> bool {
    let (Some(a), Some(b)) = (rain(alder, mm), rain(birch, 1)) else {
        return false;
    };
    discharge(below) == Some(a + b)
}

fn store_open(socket: &std::path::Path) -> bool {
    let (status, body) = unix_request(socket, "GET", "/coverage", None);
    status == 200 && body.contains("\"ready\":true")
}

#[test]
#[allow(clippy::too_many_lines, reason = "one act, told in order")]
fn a_takeover_is_safe_to_refuse_and_a_giveback_safe_to_abandon() {
    let basin = Basin::start();
    basin.wait_for("six flowing stations", DEADLINE, |b| {
        STATIONS.iter().all(|s| state(b, s) == "flowing")
    });
    let (alder, birch, cedar, standby) = (
        basin.socket("alder"),
        basin.socket("birch"),
        basin.socket("cedar"),
        basin.socket("standby"),
    );
    basin.wait_for("the headwater stores", DEADLINE, |_| {
        store_open(&alder) && store_open(&birch)
    });

    let (status, page) = basin.post("/console/stations/alder/takeover", None);
    assert_eq!(status, 200, "{page}");
    assert!(!answers(&alder), "alder is dead");

    // The standby is busy. The console refuses birch before it kills it.
    let (status, body) = basin.post("/console/stations/birch/takeover", None);
    assert_eq!(status, 409, "{body}");
    assert!(body.contains("serves alder"), "{body}");
    assert!(answers(&birch), "a refused takeover kills nothing");
    assert_eq!(ledger(&basin, "birch")["served_by"], "birch");

    // alder flows again only when the standby's reading store is open.
    basin.wait_for("alder to flow from the standby", DEADLINE, |b| {
        if state(b, "alder") != "flowing" {
            return false;
        }
        assert!(
            store_open(&standby),
            "alder flows, but the store is not open: {}",
            unix_request(&standby, "GET", "/coverage", None).1
        );
        true
    });
    assert_eq!(ledger(&basin, "alder")["served_by"], "standby");

    // The sketches come from the process that serves alder now.
    let (status, body) = basin.get("/api/sketches");
    assert_eq!(status, 200, "{body}");
    let report: Value = serde_json::from_str(&body).expect("json");
    assert_eq!(
        report["missing"].as_array().map(Vec::len),
        Some(0),
        "{report}"
    );
    let batch = r#"{"station":"alder","readings":[{"id":"alder-logger-0","stage_cm":10,"discharge_lps":5}]}"#;
    let (status, body) = basin.post("/api/sketches/readings", Some(batch));
    assert_eq!(status, 200, "{body}");
    let receipt: Value = serde_json::from_str(&body).expect("json");
    assert_eq!(receipt["accepted"], 1, "{body}");

    // The client goes away while the standby stops. The giveback still
    // ends: alder serves itself and the standby waits again.
    basin.hang_up_when("POST", "/console/stations/alder/giveback", || {
        !answers(&standby)
    });
    basin.wait_for("alder to serve itself again", DEADLINE, |b| {
        let l = ledger(b, "alder");
        l["served_by"] == "alder"
            && store_open(&alder)
            && answers(&standby)
            && state(b, "alder") == "flowing"
    });
    assert!(answers(&birch) && answers(&cedar));
}

/// R7: the console can take over any station. Here cedar, which has two
/// stations upstream. The supervisor points alder and birch at the
/// standby, so the successor gets their flow; after the giveback it points
/// them back at cedar's own process.
#[test]
fn a_mid_station_takeover_carries_the_upstream_flow() {
    let basin = Basin::start();
    basin.wait_for("six flowing stations", DEADLINE, |b| {
        STATIONS.iter().all(|s| state(b, s) == "flowing")
    });
    let (alder, birch, cedar, standby) = (
        basin.socket("alder"),
        basin.socket("birch"),
        basin.socket("cedar"),
        basin.socket("standby"),
    );
    basin.wait_for("the stores above and at cedar", DEADLINE, |_| {
        store_open(&alder) && store_open(&birch) && store_open(&cedar)
    });
    basin.wait_for("cedar to hear alder and birch", DEADLINE, |_| {
        flow_reaches(&alder, &birch, 2, &cedar)
    });

    let (status, page) = basin.post("/console/stations/cedar/takeover", None);
    assert_eq!(status, 200, "{page}");
    assert!(!answers(&cedar), "cedar is dead");
    assert_eq!(ledger(&basin, "cedar")["served_by"], "standby");
    basin.wait_for("the successor to hear alder and birch", DEADLINE, |_| {
        flow_reaches(&alder, &birch, 7, &standby)
    });
    basin.wait_for("cedar to flow from the standby", DEADLINE, |b| {
        state(b, "cedar") == "flowing"
    });

    // The standby stops gracefully, which can outlast the client's read
    // timeout; the giveback ends anyway.
    basin.hang_up_when("POST", "/console/stations/cedar/giveback", || {
        !answers(&standby)
    });
    basin.wait_for("cedar to serve itself again", DEADLINE, |b| {
        ledger(b, "cedar")["served_by"] == "cedar" && store_open(&cedar) && answers(&standby)
    });
    basin.wait_for(
        "the restored cedar to hear alder and birch",
        DEADLINE,
        |_| flow_reaches(&alder, &birch, 11, &cedar),
    );
}

/// A station that is frozen during a takeover misses the rewire call. The
/// thaw gives it its downstream again, so its flow reaches the successor.
#[test]
fn a_station_thawed_after_a_takeover_sends_to_the_successor() {
    let basin = Basin::start();
    basin.wait_for("six flowing stations", DEADLINE, |b| {
        STATIONS.iter().all(|s| state(b, s) == "flowing")
    });
    let (alder, birch, cedar, standby) = (
        basin.socket("alder"),
        basin.socket("birch"),
        basin.socket("cedar"),
        basin.socket("standby"),
    );
    basin.wait_for("cedar to hear alder and birch", DEADLINE, |_| {
        store_open(&cedar) && flow_reaches(&alder, &birch, 2, &cedar)
    });

    let (status, page) = basin.post("/console/stations/alder/freeze", None);
    assert!(status < 400, "{status} {page}");
    let (status, page) = basin.post("/console/stations/cedar/takeover", None);
    assert_eq!(status, 200, "{page}");
    // Thaw only after the rewire call to the frozen alder gives up.
    basin.wait_for("the rewire of the frozen alder to give up", DEADLINE, |b| {
        b.log().contains("did not take its new downstream")
    });
    let (status, page) = basin.post("/console/stations/alder/thaw", None);
    assert!(status < 400, "{status} {page}");

    basin.wait_for("the successor to hear the thawed alder", DEADLINE, |_| {
        flow_reaches(&alder, &birch, 5, &standby)
    });
}
