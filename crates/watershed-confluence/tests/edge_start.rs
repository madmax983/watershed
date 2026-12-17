//! The start target and the production session wiring (ADR-0006).
//!
//! `AUTUMN_EDGE_PUBLISH_URL` and `AUTUMN_EDGE_PUBLISH_SECRET` set a publish
//! target at start. The confluence is a real process; the edge host is a
//! fake on loopback in this test. Each station is `/bin/false`. Dropping
//! the basin stops the confluence.

#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

mod common;
mod edge_common;

use std::path::Path;
use std::time::Duration;

use common::Basin;
use edge_common::{FakeEdge, SECRET};

const STATIONS: [&str; 6] = ["alder", "birch", "cedar", "dunlin", "elm", "fen"];

/// A runtime for the fake edge host. It serves on its own threads while
/// the test thread polls.
fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime")
}

fn start(url: &str, secret: &str) -> Basin {
    Basin::start_with_env(
        Path::new("/bin/false"),
        &[
            ("AUTUMN_EDGE_PUBLISH_URL", url),
            ("AUTUMN_EDGE_PUBLISH_SECRET", secret),
        ],
    )
}

fn seed(basin: &Basin) -> serde_json::Value {
    let text = std::fs::read_to_string(basin.dir.path().join("run/edge-seed.json")).expect("seed");
    serde_json::from_str(&text).expect("json")
}

fn holds_session_record(fake: &FakeEdge) -> bool {
    fake.seen()
        .iter()
        .any(|s| s.shard == "me" && s.key.starts_with("session:") && s.value.is_some())
}

#[test]
fn the_start_target_gets_every_view_and_each_sign_in_record() {
    let rt = runtime();
    let (url, fake) = rt.block_on(edge_common::fake_edge_url());
    let basin = start(&url, SECRET);
    common::eventually(
        "the fake edge to hold every station view",
        Duration::from_secs(30),
        || STATIONS.iter().all(|s| fake.value(s).is_some()),
    );
    assert!(!holds_session_record(&fake));

    // The confluence's own app: the session layer must read the edge's
    // session store, or the reader page refuses the new cookie.
    let seed = seed(&basin);
    let form = format!(
        "user={}&password={}",
        seed["reader"].as_str().expect("reader"),
        seed["password"].as_str().expect("password")
    );
    let (status, head, body) = basin.send(
        "POST",
        "/me/session",
        &[("content-type", "application/x-www-form-urlencoded")],
        &form,
    );
    assert_eq!(status, 303, "{head}\n{body}");
    let cookie = head
        .lines()
        .find_map(|l| l.strip_prefix("set-cookie: "))
        .and_then(|c| c.split(';').next())
        .expect("a session cookie")
        .to_owned();
    assert!(holds_session_record(&fake), "{:?}", fake.seen());
    let (status, _, page) = basin.send("GET", "/me/stations", &[("cookie", &cookie)], "");
    assert_eq!(status, 200, "{page}");
    let (status, _, _) = basin.send("GET", "/me/stations", &[], "");
    assert_eq!(status, 401);
}

#[test]
fn a_bad_start_target_stops_the_confluence() {
    // (URL, secret, WATERSHED_EDGE_HOSTS, log text of that refusal only, why)
    for (url, secret, hosts, text, why) in [
        (
            "https://evil.example",
            SECRET,
            "",
            "is not loopback and not in WATERSHED_EDGE_HOSTS",
            "a host that is not loopback and not listed",
        ),
        (
            "http://127.0.0.1:9",
            "short",
            "",
            "16 bytes or more",
            "a secret of less than 16 bytes",
        ),
        (
            "http://edge.example",
            SECRET,
            "edge.example",
            "must use https",
            "http to a listed host that is not loopback",
        ),
    ] {
        let mut basin = Basin::spawn(
            Path::new("/bin/false"),
            &[
                ("AUTUMN_EDGE_PUBLISH_URL", url),
                ("AUTUMN_EDGE_PUBLISH_SECRET", secret),
                ("WATERSHED_EDGE_HOSTS", hosts),
            ],
        );
        let status = basin
            .wait_exit(Duration::from_secs(30))
            .unwrap_or_else(|| panic!("{why}: the confluence still runs"));
        assert!(!status.success(), "{why}: {status}");
        let log = basin.log();
        assert!(
            log.contains("watershed-confluence:") && log.contains(text),
            "{why}: {log}"
        );
    }
}
