//! The origin keeps the edge store in step with its own views: a failed
//! publish is sent again, a new target gets every view, and an older view
//! never wins over a newer one.
#![allow(clippy::expect_used, reason = "tests")]

mod edge_common;

use std::time::{Duration, Instant};

use edge_common::{
    ADMIN_TOKEN, Answer, SECRET, fake_edge, origin, sample_view, seeded, silent_host,
};
use watershed_confluence::edge::routes::ADMIN_HEADER;
use watershed_confluence::edge::{Edge, VIEW_PUBLISH_TIMEOUT};
use watershed_ui::StationView;

/// The longest wait for one step of a test.
const DEADLINE: Duration = Duration::from_secs(10);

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
    fake.answer(Answer::Unavailable);
    let reports = edge.sync().await;
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert!(reports.iter().all(|r| r.result.is_err()), "{reports:?}");
    assert_eq!(fake.requests().len(), 1, "one attempt per sync");
    assert_eq!(fake.value("fen"), None);

    fake.answer(Answer::Take);
    let reports = edge.sync().await;
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert_eq!(reports[0].shard, "fen");
    assert!(reports[0].result.is_ok(), "{reports:?}");
    assert_eq!(fake.value("fen"), Some(sample_view("fen")));

    let before = fake.requests().len();
    assert!(edge.sync().await.is_empty(), "nothing is left to send");
    assert_eq!(fake.requests().len(), before);
}

#[tokio::test]
async fn a_view_goes_to_the_shard_of_its_station() {
    let (target, fake) = fake_edge().await;
    let edge = Edge::default();
    assert!(edge.put_view(&sample_view("alder")));
    edge.set_target(target);
    let _ = edge.sync().await;
    let seen = fake.seen();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!(
        (seen[0].shard.as_str(), seen[0].key.as_str()),
        ("alder", "alder")
    );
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

/// A target that never answers holds `POST /api/edge/target` for one view
/// publish bound only. The other views wait for the next sync.
#[tokio::test]
async fn a_silent_target_holds_a_sync_for_one_view_bound_only() {
    let edge = seeded();
    for slug in ["alder", "birch", "cedar"] {
        assert!(edge.put_view(&sample_view(slug)));
    }
    let client = origin(&edge);
    let body = serde_json::json!({"url": silent_host().await, "secret": SECRET});
    let most = VIEW_PUBLISH_TIMEOUT + Duration::from_secs(3);

    let started = Instant::now();
    let answer = tokio::time::timeout(
        most,
        client
            .post("/api/edge/target")
            .header(ADMIN_HEADER, ADMIN_TOKEN)
            .json(&body)
            .send(),
    )
    .await
    .expect("the sync is bounded");
    answer.assert_status(200);
    let reports: Vec<serde_json::Value> = answer.json();
    assert_eq!(
        reports.len(),
        1,
        "it stops at the first failure: {reports:?}"
    );
    assert!(reports[0]["result"].get("Err").is_some(), "{reports:?}");
    assert!(started.elapsed() >= VIEW_PUBLISH_TIMEOUT);
}
