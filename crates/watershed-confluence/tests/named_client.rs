//! PITCH row 20: `[http.client.base_urls]` makes a named client call over
//! iroh. The confluence names each process that serves the app; a named
//! client calls it by name with a relative path.
//!
//! This test starts the real binaries. Nothing is mocked. Every wait polls
//! for a state with a deadline.

#![allow(clippy::expect_used, reason = "tests")]

mod common;

use std::time::Duration;

use autumn_web::config::{HttpClientConfig, IrohConfig};
use autumn_web::http::Client;
use autumn_web::iroh::{IrohNode, load_or_create_secret_key};
use common::{Basin, Station, udp_port};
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

/// What a GET of `url` through `client` gave: the body of a success, or
/// the error text.
async fn get(client: &Client, url: &str) -> Result<String, String> {
    match tokio::time::timeout(Duration::from_secs(5), client.get(url).send()).await {
        Ok(Ok(resp)) if resp.is_success() => Ok(resp.text()),
        Ok(Ok(resp)) => Err(format!("status {}", resp.status())),
        Ok(Err(err)) => Err(err.to_string()),
        Err(_) => Err("no answer in 5 s".to_owned()),
    }
}

/// F-6, with the callee outside `[iroh] allowed_peers`: the
/// `[http.client.base_urls]` alias alone names the peer for the iroh
/// client gate. A client with no alias for that peer is refused before
/// anything leaves.
#[tokio::test]
async fn a_base_urls_alias_names_a_peer_that_allowed_peers_does_not_list() {
    let dir = tempfile::tempdir().expect("tempdir");
    let d = dir.path();

    // The caller: an iroh endpoint with an empty allow-list.
    let iroh = IrohConfig {
        enabled: true,
        secret_key_path: d.join("caller.key"),
        bind_addr: format!("127.0.0.1:{}", udp_port()),
        ..IrohConfig::default()
    };
    let caller = IrohNode::bind(&iroh).await.expect("bind the caller");
    assert!(caller.allowed_peers().is_empty(), "no allowed peers");
    let caller_id = caller.id().to_string();

    // The callee: a real station that lets the caller in.
    let station_key = d.join("alder.key");
    let station_id = load_or_create_secret_key(&station_key)
        .expect("key")
        .public()
        .to_string();
    let port = udp_port();
    let _alder = Station::start(
        &d.join("alder.sock"),
        &d.join("alder.log"),
        &[
            ("WATERSHED_SLUG", "alder".to_owned()),
            ("AUTUMN_IROH__ENABLED", "true".to_owned()),
            (
                "AUTUMN_IROH__SECRET_KEY_PATH",
                station_key.display().to_string(),
            ),
            ("AUTUMN_IROH__BIND_ADDR", format!("127.0.0.1:{port}")),
            ("AUTUMN_IROH__RELAY", "disabled".to_owned()),
            ("AUTUMN_IROH__ADDRESS_LOOKUP", "static".to_owned()),
            ("AUTUMN_IROH__ALLOWED_PEERS", caller_id.clone()),
            ("AUTUMN_IROH__SERVE_APP", "true".to_owned()),
        ],
    );
    let url = format!("iroh://{station_id}@127.0.0.1:{port}");

    let mut http = HttpClientConfig::default();
    http.base_urls.insert("alder".to_owned(), url.clone());
    let aliased = Client::from_config(&http).with_iroh(caller.clone());

    // The alias passes the gate: alder answers and sees the caller.
    let end = tokio::time::Instant::now() + DEADLINE;
    let seen = loop {
        match get(&aliased.named("alder"), "/whoami").await {
            Ok(body) => break body,
            Err(err) => assert!(
                tokio::time::Instant::now() < end,
                "alder did not answer the named client: {err}"
            ),
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    };
    assert_eq!(seen, caller_id, "alder sees the caller's endpoint id");

    // Autumn names the peer by its id, not by the alias: an absolute URL
    // to the same id passes the gate too (client.rs `names_iroh_peer`).
    let absolute = format!("{url}/whoami");
    assert_eq!(get(&aliased, &absolute).await, Ok(caller_id));

    // With no alias, the same absolute URL fails at the gate.
    let plain = Client::from_config(&HttpClientConfig::default()).with_iroh(caller);
    let refused = get(&plain, &absolute).await.expect_err("refused");
    assert!(
        refused.contains("is not a peer this app named"),
        "the client gate refused it: {refused}"
    );
}
