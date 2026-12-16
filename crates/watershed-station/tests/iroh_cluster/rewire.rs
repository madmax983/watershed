//! `PUT /wiring/downstream`: only the confluence can move a station's
//! downstream. The callee is a real station process; the callers are real
//! iroh endpoints with their own keys.

use autumn_web::config::IrohConfig;
use autumn_web::http::Client;
use autumn_web::iroh::IrohNode;

use crate::support::{Member, Station, TempDir};

/// A station that serves its app over iroh to `confluence` and `peer`, and
/// takes wiring from `confluence` only.
fn station(dir: &TempDir, confluence: &Member, peer: &Member) -> (Member, Station) {
    let me = Member::new(dir.path(), "alder");
    let allowed = [confluence.id.as_str(), peer.id.as_str()].join(",");
    let vars: Vec<(String, String)> = [
        ("AUTUMN_IROH__ENABLED", "true".to_owned()),
        ("AUTUMN_IROH__SECRET_KEY_PATH", me.key.display().to_string()),
        ("AUTUMN_IROH__BIND_ADDR", format!("127.0.0.1:{}", me.udp)),
        ("AUTUMN_IROH__RELAY", "disabled".to_owned()),
        ("AUTUMN_IROH__SERVE_APP", "true".to_owned()),
        ("AUTUMN_IROH__ALLOWED_PEERS", allowed),
        ("WATERSHED_SLUG", "alder".to_owned()),
        ("WATERSHED_DOWNSTREAM", format!("iroh://{}", peer.dial())),
        ("WATERSHED_CONFLUENCE", confluence.id.clone()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    let station = Station::start(dir.path(), "alder", &vars);
    station.wait_up();
    (me, station)
}

/// An iroh client with the key of `caller`.
async fn client(caller: &Member) -> (Client, IrohNode) {
    let config = IrohConfig {
        enabled: true,
        secret_key_path: caller.key.clone(),
        bind_addr: "127.0.0.1:0".to_owned(),
        ..IrohConfig::default()
    };
    let node = IrohNode::bind(&config).await.expect("bind");
    let client = Client::new().with_iroh(node.clone()).allow_any_iroh_peer();
    (client, node)
}

async fn put(client: &Client, target: &Member, body: &serde_json::Value) -> (u16, String) {
    let url = format!("iroh://{}/wiring/downstream", target.dial());
    let resp = client
        .put(url)
        .json(body)
        .send()
        .await
        .expect("the station answers");
    (resp.status().as_u16(), resp.text())
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_confluence_moves_the_downstream() {
    let dir = TempDir::new("rewire");
    let confluence = Member::new(dir.path(), "confluence");
    let peer = Member::new(dir.path(), "birch");
    let standby = Member::new(dir.path(), "standby");
    let (alder, station) = station(&dir, &confluence, &peer);
    let to_standby = serde_json::json!({ "url": format!("iroh://{}", standby.dial()) });

    // A listed peer that is not the confluence is refused.
    let (as_peer, peer_node) = client(&peer).await;
    let (status, body) = put(&as_peer, &alder, &to_standby).await;
    assert_eq!(status, 403, "{body}\n{}", station.log_text());

    // The station's own socket is not the confluence either.
    let body = to_standby.to_string();
    let (status, _) = station.request("PUT", "/wiring/downstream", Some(&body));
    assert_eq!(status, 403);

    // The confluence moves it, but only to an iroh:// URL.
    let (as_confluence, confluence_node) = client(&confluence).await;
    let bad = serde_json::json!({ "url": "http://127.0.0.1:1" });
    let (status, body) = put(&as_confluence, &alder, &bad).await;
    assert_eq!(status, 400, "{body}");
    let (status, body) = put(&as_confluence, &alder, &to_standby).await;
    assert_eq!(status, 200, "{body}\n{}", station.log_text());
    let wiring: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert_eq!(wiring, to_standby, "the station reports its new downstream");

    peer_node.close().await;
    confluence_node.close().await;
}
