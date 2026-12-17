//! Wire compatibility of the plugin's publish with the JS host (changelog
//! entry 34, F-21).
//!
//! The fake Worker checks each request with the JS host's recipe, written
//! here with `hmac` and `sha2`, not with the plugin: the timestamp header
//! is within five minutes of now, and the signature header is `v1=` and
//! the hex HMAC-SHA256 of `<timestamp>.<body>` under the secret.
#![allow(clippy::expect_used, reason = "tests")]

mod edge_common;

use std::sync::{Arc, Mutex};

use autumn_web::reexports::axum;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use base64::Engine as _;
use edge_common::{SECRET, sample_view};
use hmac::{Hmac, KeyInit as _, Mac as _};
use sha2::Sha256;
use watershed_confluence::edge::target::EdgeTarget;
use watershed_confluence::edge::{Edge, now_secs};

/// The longest clock skew the JS host takes, in seconds.
const MAX_SKEW: u64 = 300;

/// The decoded bodies of the batches that passed the check.
#[derive(Clone, Default)]
struct Taken(Arc<Mutex<Vec<serde_json::Value>>>);

fn verified(headers: &HeaderMap, body: &[u8]) -> bool {
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    let (Some(ts), Some(sig)) = (
        header("x-autumn-edge-timestamp"),
        header("x-autumn-edge-signature"),
    ) else {
        return false;
    };
    let Ok(time) = ts.parse::<u64>() else {
        return false;
    };
    if time.abs_diff(now_secs()) > MAX_SKEW {
        return false;
    }
    let Some(hex_mac) = sig.strip_prefix("v1=") else {
        return false;
    };
    let Ok(mac_bytes) = hex::decode(hex_mac) else {
        return false;
    };
    let mut mac = Hmac::<Sha256>::new_from_slice(SECRET.as_bytes()).expect("key");
    mac.update(ts.as_bytes());
    mac.update(b".");
    mac.update(body);
    mac.verify_slice(&mac_bytes).is_ok()
}

async fn worker(
    State(taken): State<Taken>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> (StatusCode, String) {
    if !verified(&headers, &body) {
        return (StatusCode::UNAUTHORIZED, "bad signature\n".into());
    }
    let batch: serde_json::Value = serde_json::from_slice(&body).expect("json");
    let n = batch["entries"].as_array().map_or(0, Vec::len);
    taken.0.lock().expect("lock").push(batch);
    (StatusCode::OK, format!(r#"{{"written":{n},"stale":0}}"#))
}

#[tokio::test]
async fn the_plugin_publish_matches_the_js_host_recipe() {
    let taken = Taken::default();
    let router = axum::Router::new()
        .route(
            autumn_plugin_cloudflare::PUBLISH_PATH,
            axum::routing::post(worker),
        )
        .with_state(taken.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("addr"));
    tokio::spawn(async move {
        axum::serve(listener, router).await.expect("serve");
    });

    // A wrong secret fails the check.
    let edge = Edge::default();
    assert!(edge.put_view(&sample_view("alder")));
    edge.set_target(EdgeTarget::new(&url, "not-the-secret-0000").expect("target"));
    let reports = edge.sync().await;
    assert!(reports.iter().all(|r| r.result.is_err()), "{reports:?}");
    assert!(taken.0.lock().expect("lock").is_empty());

    // The right secret passes, and the body decodes as the JS host reads it.
    edge.set_target(EdgeTarget::new(&url, SECRET).expect("target"));
    let reports = edge.sync().await;
    assert!(reports.iter().all(|r| r.result.is_ok()), "{reports:?}");
    let batches = taken.0.lock().expect("lock").clone();
    assert_eq!(batches.len(), 1, "{batches:?}");
    let batch = &batches[0];
    assert_eq!(batch["shard"], "alder");
    assert!(batch["version"].as_u64().is_some_and(|v| v > 0));
    let entries = batch["entries"].as_array().expect("entries");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["key"], "alder");
    let value = base64::engine::general_purpose::STANDARD
        .decode(entries[0]["value_b64"].as_str().expect("base64 text"))
        .expect("base64");
    assert_eq!(value, sample_view("alder").to_json().into_bytes());
}
