//! The origin keeps the edge store in step with its own store: a failed
//! publish is sent again, and an older view never wins over a newer one.
#![allow(clippy::expect_used, reason = "tests")]

mod edge_common;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use autumn_web::reexports::axum;
use axum::extract::State;
use axum::http::StatusCode;
use base64::Engine as _;
use edge_common::sample_view;
use tokio::sync::Notify;
use watershed_confluence::edge::Edge;
use watershed_confluence::edge::publish::{PUBLISH_PATH, PublishTarget};
use watershed_ui::StationView;

/// The longest wait for one step of a test.
const DEADLINE: Duration = Duration::from_secs(10);

/// An edge store as the JS host keeps it: one value and version per key.
/// An equal or newer version writes; an older one is stale.
#[derive(Default)]
struct Store {
    values: BTreeMap<String, (u64, Vec<u8>)>,
    requests: Vec<String>,
    failing: bool,
    hold: Option<String>,
}

#[derive(Clone, Default)]
struct FakeEdge {
    store: Arc<Mutex<Store>>,
    held: Arc<Notify>,
    release: Arc<Notify>,
}

impl FakeEdge {
    fn value(&self, key: &str) -> Option<StationView> {
        let bytes = self.store.lock().expect("lock").values.get(key)?.1.clone();
        StationView::parse(std::str::from_utf8(&bytes).ok()?)
    }

    fn requests(&self) -> Vec<String> {
        self.store.lock().expect("lock").requests.clone()
    }

    fn set_failing(&self, failing: bool) {
        self.store.lock().expect("lock").failing = failing;
    }

    /// Hold the next publish to `shard` until the test notifies `release`.
    fn hold(&self, shard: &str) {
        self.store.lock().expect("lock").hold = Some(shard.to_owned());
    }
}

async fn publish(State(edge): State<FakeEdge>, body: axum::body::Bytes) -> (StatusCode, String) {
    let batch: serde_json::Value = serde_json::from_slice(&body).expect("json");
    let shard = batch["shard"].as_str().expect("shard").to_owned();
    let held = {
        let mut store = edge.store.lock().expect("lock");
        store.requests.push(shard.clone());
        if store.failing {
            return (StatusCode::SERVICE_UNAVAILABLE, "down".into());
        }
        store.hold.take_if(|s| *s == shard).is_some()
    };
    if held {
        edge.held.notify_one();
        edge.release.notified().await;
    }
    let version = batch["version"].as_u64().expect("version");
    let mut store = edge.store.lock().expect("lock");
    let (mut written, mut stale) = (0, 0);
    for entry in batch["entries"].as_array().expect("entries") {
        let key = entry["key"].as_str().expect("key").to_owned();
        let value = base64::engine::general_purpose::STANDARD
            .decode(entry["value_b64"].as_str().expect("value"))
            .expect("base64");
        if store.values.get(&key).is_some_and(|(v, _)| *v > version) {
            stale += 1;
        } else {
            store.values.insert(key, (version, value));
            written += 1;
        }
    }
    drop(store);
    (
        StatusCode::OK,
        format!(r#"{{"written":{written},"stale":{stale}}}"#),
    )
}

async fn fake_edge() -> (PublishTarget, FakeEdge) {
    let edge = FakeEdge::default();
    let router = axum::Router::new()
        .route(PUBLISH_PATH, axum::routing::post(publish))
        .with_state(edge.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        axum::serve(listener, router).await.expect("serve");
    });
    let target = PublishTarget::new(&format!("http://{addr}"), "edge-secret").expect("target");
    (target, edge)
}

fn renamed(slug: &str, name: &str) -> StationView {
    let mut view = sample_view(slug);
    view.name = name.into();
    view
}

#[tokio::test]
async fn a_failed_publish_is_sent_again_on_the_next_sync() {
    let (target, fake) = fake_edge().await;
    let edge = Edge::default();
    assert!(edge.put_view(&sample_view("fen")));
    edge.set_target(target);
    fake.set_failing(true);
    let reports = edge.sync().await;
    assert!(reports.iter().all(|r| r.result.is_err()), "{reports:?}");
    assert_eq!(fake.value("fen"), None);

    fake.set_failing(false);
    let reports = edge.sync().await;
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert_eq!(fake.value("fen"), Some(sample_view("fen")));

    let before = fake.requests().len();
    assert!(edge.sync().await.is_empty(), "nothing is left to send");
    assert_eq!(fake.requests().len(), before);
}

#[tokio::test]
async fn a_new_target_gets_every_view() {
    let (first, _) = fake_edge().await;
    let (second, fake) = fake_edge().await;
    let edge = Edge::default();
    assert!(edge.put_view(&sample_view("alder")));
    assert!(edge.put_view(&sample_view("birch")));
    edge.set_target(first);
    assert_eq!(edge.sync().await.len(), 2);
    edge.set_target(second);
    assert_eq!(edge.sync().await.len(), 2);
    assert_eq!(fake.value("alder"), Some(sample_view("alder")));
    assert_eq!(fake.value("birch"), Some(sample_view("birch")));
}

#[tokio::test]
async fn a_view_that_changes_during_a_sync_is_not_undone_by_the_older_one() {
    let (target, fake) = fake_edge().await;
    let edge = Edge::default();
    assert!(edge.put_view(&sample_view("alder")));
    assert!(edge.put_view(&renamed("birch", "Birch old")));
    edge.set_target(target);

    // The first sync stops on alder. Birch changes, and a second sync sends
    // the new birch. Then the first sync goes on to birch.
    fake.hold("alder");
    let slow = {
        let edge = edge.clone();
        tokio::spawn(async move { edge.sync().await })
    };
    tokio::time::timeout(DEADLINE, fake.held.notified())
        .await
        .expect("the first sync reaches alder");
    assert!(edge.put_view(&renamed("birch", "Birch new")));
    tokio::time::timeout(DEADLINE, edge.sync())
        .await
        .expect("the second sync ends");
    assert_eq!(fake.value("birch"), Some(renamed("birch", "Birch new")));

    fake.release.notify_one();
    tokio::time::timeout(DEADLINE, slow)
        .await
        .expect("the first sync ends")
        .expect("join");
    assert_eq!(
        fake.value("birch"),
        Some(renamed("birch", "Birch new")),
        "the older view must not win"
    );
}
