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
use edge_common::{PASSWORD, READER, cookie_of, origin, sample_view, seeded};
use tokio::sync::Notify;
use watershed_confluence::edge::publish::{PUBLISH_PATH, PublishTarget};
use watershed_confluence::edge::session::{SessionRecord, session_key};
use watershed_confluence::edge::{Edge, MAX_PENDING_SESSIONS, SESSION_SHARD};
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

    fn raw(&self, key: &str) -> Option<Vec<u8>> {
        Some(self.store.lock().expect("lock").values.get(key)?.1.clone())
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
        if store.values.get(&key).is_some_and(|(v, _)| *v > version) {
            stale += 1;
            continue;
        }
        // A null value deletes the key.
        match entry["value_b64"].as_str() {
            Some(b64) => {
                let value = base64::engine::general_purpose::STANDARD
                    .decode(b64)
                    .expect("base64");
                store.values.insert(key, (version, value));
            }
            None => {
                store.values.remove(&key);
            }
        }
        written += 1;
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

/// Sign the seeded reader in through the origin route. Returns the store
/// key of the new session.
async fn sign_in_route(edge: &Edge) -> String {
    let client = origin(edge);
    let answer = client
        .post("/me/session")
        .form(&format!("user={READER}&password={PASSWORD}"))
        .send()
        .await;
    answer.assert_status(303);
    let cookie = cookie_of(&answer);
    let id = cookie
        .split_once('=')
        .and_then(|(_, v)| v.split('.').next())
        .expect("a session id");
    session_key(id).as_str().to_owned()
}

/// Review round 2: a session record whose publish failed is sent again
/// on the next sync.
#[tokio::test]
async fn a_session_record_that_the_target_refused_is_sent_on_the_next_sync() {
    let (target, fake) = fake_edge().await;
    let edge = seeded();
    edge.set_target(target);
    fake.set_failing(true);
    let key = sign_in_route(&edge).await;
    assert_eq!(fake.raw(&key), None);

    fake.set_failing(false);
    let _ = edge.sync().await;
    let held = fake.raw(&key).expect("the edge store holds the record");
    let record: SessionRecord = serde_json::from_slice(&held).expect("record");
    assert_eq!(record.user_id, READER);

    let before = fake.requests().len();
    assert!(edge.sync().await.is_empty(), "nothing is left to send");
    assert_eq!(fake.requests().len(), before);
}

/// Review round 2: a target set after a sign-in gets each live record.
#[tokio::test]
async fn a_target_set_after_a_sign_in_gets_the_live_records() {
    let (target, fake) = fake_edge().await;
    let edge = seeded();
    let key = sign_in_route(&edge).await;
    edge.set_target(target);
    let _ = edge.sync().await;
    assert!(fake.raw(&key).is_some(), "the edge store holds the record");
}

/// Review round 2: a record that the origin drops is deleted at the edge.
#[tokio::test]
async fn a_dropped_record_is_deleted_at_the_edge() {
    let (target, fake) = fake_edge().await;
    let edge = Edge::default();
    edge.set_target(target);
    // A record that died already: the next insert drops it.
    let dead = edge.sign_in("dead-session", &SessionRecord::new("u", Vec::new(), 1));
    let _ = edge.sync().await;
    assert!(fake.raw(dead.as_str()).is_some(), "the edge got the record");

    let live = edge.sign_in(
        "live-session",
        &SessionRecord::new("u", Vec::new(), u64::MAX / 2),
    );
    let _ = edge.sync().await;
    assert!(fake.raw(live.as_str()).is_some());
    assert_eq!(fake.raw(dead.as_str()), None, "the dropped record is gone");

    let out = edge.sign_out("live-session").expect("a record");
    assert_eq!(out, live);
    let _ = edge.sync().await;
    assert_eq!(
        fake.raw(live.as_str()),
        None,
        "a sign-out deletes the record"
    );
}

/// The session batches that the fake edge got.
fn session_requests(fake: &FakeEdge) -> usize {
    fake.requests()
        .iter()
        .filter(|s| *s == SESSION_SHARD)
        .count()
}

/// Review round 3: while the target refuses, the queue of session changes
/// stays bounded. The newest change is kept.
#[tokio::test]
async fn the_session_queue_stays_bounded_while_the_target_refuses() {
    let (target, fake) = fake_edge().await;
    let edge = Edge::default();
    edge.set_target(target);
    let long = u64::MAX / 2;
    let keep = edge.sign_in("keep", &SessionRecord::new("u", Vec::new(), long));
    let _ = edge.sync_sessions().await;
    assert!(fake.raw(keep.as_str()).is_some());

    fake.set_failing(true);
    let n = MAX_PENDING_SESSIONS + 50;
    for i in 0..n {
        let id = format!("s-{i}");
        let _ = edge.sign_in(&id, &SessionRecord::new("u", Vec::new(), long));
        let _ = edge.sign_out(&id);
    }
    let _ = edge.sign_out("keep").expect("a record");
    fake.set_failing(false);
    let before = session_requests(&fake);
    let _ = edge.sync_sessions().await;
    let sent = session_requests(&fake) - before;
    assert!(
        sent <= MAX_PENDING_SESSIONS,
        "{sent} batches for a bound of {MAX_PENDING_SESSIONS}"
    );
    assert_eq!(fake.raw(keep.as_str()), None, "the newest delete was sent");
}

/// Review round 3: the sign-in route sends its own record only. Other
/// changes wait for the next sync.
#[tokio::test]
async fn the_sign_in_route_sends_only_its_own_record() {
    let (target, fake) = fake_edge().await;
    let edge = seeded();
    edge.set_target(target);
    fake.set_failing(true);
    for i in 0..10 {
        let _ = edge.sign_in(
            &format!("other-{i}"),
            &SessionRecord::new("u", Vec::new(), u64::MAX / 2),
        );
    }
    fake.set_failing(false);
    let before = fake.requests().len();
    let key = sign_in_route(&edge).await;
    assert!(fake.raw(&key).is_some(), "the route sent its record");
    assert_eq!(fake.requests().len() - before, 1, "{:?}", fake.requests());
    let _ = edge.sync_sessions().await;
    assert_eq!(fake.requests().len() - before, 11, "the others follow");
}

/// Review round 3: a delete that waits is kept when the target changes.
#[tokio::test]
async fn a_new_target_keeps_the_deletes_that_wait() {
    let (target, fake) = fake_edge().await;
    let edge = Edge::default();
    edge.set_target(target.clone());
    let key = edge.sign_in("gone", &SessionRecord::new("u", Vec::new(), u64::MAX / 2));
    let _ = edge.sync_sessions().await;
    assert!(fake.raw(key.as_str()).is_some());

    fake.set_failing(true);
    let _ = edge.sign_out("gone").expect("a record");
    let _ = edge.sync_sessions().await;
    edge.set_target(target);
    fake.set_failing(false);
    let _ = edge.sync().await;
    assert_eq!(fake.raw(key.as_str()), None, "the delete reached the edge");
}
