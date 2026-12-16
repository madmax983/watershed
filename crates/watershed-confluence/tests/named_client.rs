//! PITCH row 20: `[http.client.base_urls]` makes a named client call over
//! iroh. The confluence names each process that serves the app; a named
//! client calls it by name with a relative path.
//!
//! This test starts the real binaries. Nothing is mocked. Every wait polls
//! for a state with a deadline.

#![allow(clippy::expect_used, reason = "tests")]

mod common;

use std::time::Duration;

use common::Basin;
use serde_json::Value;

const DEADLINE: Duration = Duration::from_mins(2);

fn whoami(b: &Basin, name: &str) -> Value {
    let (status, body) = b.get(&format!("/api/whoami/{name}"));
    assert_eq!(status, 200, "{body}");
    serde_json::from_str(&body).expect("json")
}

fn id_of(b: &Basin, name: &str) -> String {
    let (status, body) = b.get("/api/plan");
    assert_eq!(status, 200, "{body}");
    let plan: Value = serde_json::from_str(&body).expect("json");
    plan.as_array()
        .and_then(|all| all.iter().find(|p| p["name"] == name))
        .and_then(|p| p["id"].as_str())
        .map(str::to_owned)
        .expect("a process with an id")
}

#[test]
fn a_named_client_reaches_a_listed_station_and_nothing_else() {
    let basin = Basin::start();
    let confluence = id_of(&basin, "confluence");

    // alder is in base_urls: the call goes by name, over iroh, and alder
    // sees the confluence's endpoint id.
    basin.wait_for("alder to answer the named client", DEADLINE, |b| {
        whoami(b, "alder")["ok"] == true
    });
    let alder = whoami(&basin, "alder");
    assert_eq!(alder["via"], "base_urls", "{alder}");
    assert_eq!(alder["url"], "/whoami", "a relative path: {alder}");
    assert_eq!(alder["detail"], confluence.as_str(), "{alder}");

    // The stranger is in neither base_urls nor allowed_peers. The iroh
    // client gate refuses the call before anything leaves.
    let stranger = whoami(&basin, "stranger");
    assert_eq!(stranger["via"], "absolute", "{stranger}");
    assert_eq!(stranger["ok"], false, "{stranger}");
    let detail = stranger["detail"].as_str().unwrap_or_default();
    assert!(
        detail.contains("is not a peer this app named"),
        "the client gate refused it: {detail}"
    );

    let (status, _) = basin.get("/api/whoami/nobody");
    assert_eq!(status, 404, "no such process");
}
