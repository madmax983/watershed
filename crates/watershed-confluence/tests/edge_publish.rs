//! Wire compatibility of the plugin's publish with the JS host (changelog
//! entry 34, F-21).
//!
//! The fake Worker checks each request with the JS host's recipe
//! (`edge_common::verified`), written with `hmac` and `sha2`, not with the
//! plugin.
#![allow(clippy::expect_used, reason = "tests")]

mod edge_common;

use std::sync::{Arc, Mutex};

use autumn_web::reexports::axum;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use base64::Engine as _;
use edge_common::{SECRET, sample_view, verified};
use watershed_confluence::edge::Edge;
use watershed_confluence::edge::target::EdgeTarget;

/// What the fake Worker got: each request, and the decoded bodies of the
/// batches that passed the check.
#[derive(Clone, Default)]
struct Taken {
    requests: Arc<Mutex<usize>>,
    batches: Arc<Mutex<Vec<serde_json::Value>>>,
}

impl Taken {
    fn requests(&self) -> usize {
        *self.requests.lock().expect("lock")
    }

    fn batches(&self) -> Vec<serde_json::Value> {
        self.batches.lock().expect("lock").clone()
    }
}

async fn worker(
    State(taken): State<Taken>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> (StatusCode, String) {
    *taken.requests.lock().expect("lock") += 1;
    if !verified(&headers, &body) {
        return (StatusCode::UNAUTHORIZED, "bad signature\n".into());
    }
    let batch: serde_json::Value = serde_json::from_slice(&body).expect("json");
    let n = batch["entries"].as_array().map_or(0, Vec::len);
    taken.batches.lock().expect("lock").push(batch);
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
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert!(reports[0].result.is_err(), "{reports:?}");
    assert_eq!(taken.requests(), 1, "the publish reached the worker");
    assert!(taken.batches().is_empty());

    // The right secret passes, and the body decodes as the JS host reads it.
    edge.set_target(EdgeTarget::new(&url, SECRET).expect("target"));
    let reports = edge.sync().await;
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert!(reports[0].result.is_ok(), "{reports:?}");
    let batches = taken.batches();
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

#[tokio::test]
async fn the_fake_edge_refuses_a_wrong_secret() {
    let (url, fake) = edge_common::fake_edge_url().await;
    let edge = Edge::default();
    assert!(edge.put_view(&sample_view("alder")));
    edge.set_target(EdgeTarget::new(&url, "not-the-secret-0000").expect("target"));
    let reports = edge.sync().await;
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert!(reports[0].result.is_err(), "{reports:?}");
    assert_eq!(fake.raw("alder"), None);

    edge.set_target(EdgeTarget::new(&url, SECRET).expect("target"));
    let reports = edge.sync().await;
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert!(reports[0].result.is_ok(), "{reports:?}");
    assert!(fake.raw("alder").is_some());
}
