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

    // A mid station gets its inflow at its own endpoint, so the console
    // refuses it, and kills nothing.
    let (status, body) = basin.post("/console/stations/cedar/takeover", None);
    assert_eq!(status, 409, "{body}");
    assert!(body.contains("headwater"), "{body}");
    assert!(answers(&cedar), "a refused takeover kills nothing");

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
