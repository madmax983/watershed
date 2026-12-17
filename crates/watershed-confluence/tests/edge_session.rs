//! Sessions for both lanes (changelog entry 33, ADR-0006).
//!
//! A sign-in saves the reader in Autumn's session store. The plugin's
//! `EdgeSessionStore` publishes the record to the `me` shard on save and a
//! tombstone on rotation. The origin reads claims from the same store.
#![allow(clippy::expect_used, reason = "tests")]

mod edge_common;

use std::collections::HashMap;
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use autumn_web::reexports::axum::http::{HeaderMap, HeaderValue, header};
use autumn_web::session::SessionStore as _;
use edge_common::{
    Answer, READER, SECRET, Seen, cookie_of, fake_edge, id_of, origin, seeded, sign_in, silent_host,
};
use sha2::{Digest as _, Sha256};
use watershed_confluence::edge::now_secs;
use watershed_confluence::edge::sessions::{
    EXPIRES_KEY, ROLES_KEY, SESSION_COOKIE, SESSION_PUBLISH_TIMEOUT, SESSION_SHARD, SESSION_TTL,
    SHARD_KEY, USER_KEY, cookie_session_id,
};
use watershed_confluence::edge::target::EdgeTarget;

/// The store key of session `id`, as the JS host computes it.
fn key_of(id: &str) -> String {
    format!("session:{}", hex::encode(Sha256::digest(id.as_bytes())))
}

fn session_batches(seen: &[Seen]) -> Vec<Seen> {
    seen.iter()
        .filter(|s| s.shard == SESSION_SHARD)
        .cloned()
        .collect()
}

#[tokio::test]
async fn a_sign_in_publishes_one_record_to_the_me_shard() {
    let (target, fake) = fake_edge().await;
    let edge = seeded();
    edge.set_target(target);
    let client = origin(&edge);
    let answer = sign_in(&client, None).await;
    answer.assert_status(303);
    let id = id_of(&cookie_of(&answer));

    let seen = fake.seen();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!(seen[0].shard, SESSION_SHARD);
    assert_eq!(seen[0].key, key_of(&id));
    let record: serde_json::Value =
        serde_json::from_slice(seen[0].value.as_deref().expect("a put")).expect("json");
    assert_eq!(record["user_id"], READER);
    assert_eq!(record["roles"], serde_json::json!(["reader"]));
    let expires = record["expires_at"].as_u64().expect("expires_at");
    let want = now_secs() + SESSION_TTL.as_secs();
    assert!(expires.abs_diff(want) <= 5, "{expires} is not about {want}");
    assert_eq!(record.as_object().map(serde_json::Map::len), Some(3));
}

#[tokio::test]
async fn a_second_sign_in_rotates_the_id_and_deletes_the_old_record() {
    let (target, fake) = fake_edge().await;
    let edge = seeded();
    edge.set_target(target);
    let client = origin(&edge);
    let first = cookie_of(&sign_in(&client, None).await);
    let second = sign_in(&client, Some(&first)).await;
    second.assert_status(303);
    let rotated = cookie_of(&second);
    assert_ne!(id_of(&first), id_of(&rotated));

    let seen = session_batches(&fake.seen());
    assert_eq!(seen.len(), 3, "{seen:?}");
    assert_eq!(seen[1].key, key_of(&id_of(&first)));
    assert_eq!(seen[1].value, None, "a tombstone for the old key");
    assert_eq!(seen[2].key, key_of(&id_of(&rotated)));
    assert!(seen[2].value.is_some());
    assert_eq!(fake.raw(&key_of(&id_of(&first))), None);
    assert!(fake.raw(&key_of(&id_of(&rotated))).is_some());
}

#[tokio::test]
async fn a_refused_tombstone_is_a_503_and_the_old_session_stays() {
    let (target, fake) = fake_edge().await;
    let edge = seeded();
    edge.set_target(target);
    let client = origin(&edge);
    let first = cookie_of(&sign_in(&client, None).await);

    fake.answer(Answer::Refuse);
    let second = sign_in(&client, Some(&first)).await;
    second.assert_status(503);
    assert!(second.header("set-cookie").is_none());

    fake.answer(Answer::Take);
    assert!(
        fake.raw(&key_of(&id_of(&first))).is_some(),
        "the edge keeps it"
    );
    let page = client
        .get("/me/stations")
        .header("cookie", &first)
        .send()
        .await;
    page.assert_status(200);
    page.assert_body_contains(&format!("<strong>{READER}</strong>"));
}

#[tokio::test]
async fn with_no_target_a_sign_in_works_and_publishes_nothing() {
    let (target, fake) = fake_edge().await;
    let edge = seeded();
    let client = origin(&edge);
    let before = sign_in(&client, None).await;
    before.assert_status(303);
    client
        .get("/me/stations")
        .header("cookie", &cookie_of(&before))
        .send()
        .await
        .assert_status(200);

    edge.set_target(target);
    let reports = edge.sync().await;
    assert!(reports.iter().all(|r| r.shard != SESSION_SHARD));
    assert!(
        fake.seen().iter().all(|s| s.shard != SESSION_SHARD),
        "a target does not send old sessions, also after a sync"
    );
    assert_eq!(fake.raw(&key_of(&id_of(&cookie_of(&before)))), None);
    // The client sends its cookie again, so this sign-in also rotates the
    // first session. The target never got its record, so no tombstone.
    let after = cookie_of(&sign_in(&client, None).await);
    let seen = fake.seen();
    assert_eq!(seen.len(), 1, "the new record only: {seen:?}");
    assert_eq!(seen[0].key, key_of(&id_of(&after)));
    assert!(seen[0].value.is_some());
}

/// A closed loopback port: each publish to it fails at once.
async fn closed_host() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    drop(listener);
    format!("http://{addr}")
}

#[tokio::test]
async fn a_session_saved_with_no_target_rotates_while_the_edge_host_is_down() {
    let edge = seeded();
    let client = origin(&edge);
    let first = cookie_of(&sign_in(&client, None).await);
    edge.set_target(EdgeTarget::new(&closed_host().await, SECRET).expect("target"));

    let second = sign_in(&client, Some(&first)).await;
    second.assert_status(303);
    let rotated = cookie_of(&second);
    assert_ne!(id_of(&first), id_of(&rotated));
    client
        .get("/me/stations")
        .header("cookie", &rotated)
        .send()
        .await
        .assert_status(200);
}

#[tokio::test]
async fn a_session_from_an_earlier_target_rotates_while_the_new_host_is_down() {
    let (first_target, a) = fake_edge().await;
    let edge = seeded();
    edge.set_target(first_target);
    let client = origin(&edge);
    let first = cookie_of(&sign_in(&client, None).await);
    edge.set_target(EdgeTarget::new(&closed_host().await, SECRET).expect("target"));

    let second = sign_in(&client, Some(&first)).await;
    second.assert_status(303);
    assert_ne!(id_of(&first), id_of(&cookie_of(&second)));
    assert_eq!(a.seen().len(), 1, "the old target gets nothing more");
}

/// The `me` shard got no put: the edge has no record.
fn no_record(fake: &edge_common::FakeEdge) -> bool {
    fake.seen()
        .iter()
        .all(|s| s.shard != SESSION_SHARD || s.value.is_none())
}

#[tokio::test]
async fn a_refused_record_is_logged_and_the_sign_in_still_works() {
    for answer in [Answer::Refuse, Answer::Unavailable] {
        let (target, fake) = fake_edge().await;
        let edge = seeded();
        edge.set_target(target);
        let client = origin(&edge);
        fake.answer(answer);
        let signed = sign_in(&client, None).await;
        signed.assert_status(303);
        let cookie = cookie_of(&signed);
        assert!(
            !fake.requests().is_empty(),
            "{answer:?}: a publish was sent"
        );
        assert!(no_record(&fake), "{answer:?}");
        assert_eq!(fake.raw(&key_of(&id_of(&cookie))), None, "{answer:?}");
        let page = client
            .get("/me/stations")
            .header("cookie", &cookie)
            .send()
            .await;
        page.assert_status(200);
        page.assert_body_contains(&format!("<strong>{READER}</strong>"));
    }
}

#[tokio::test]
async fn a_new_target_takes_the_next_session_save_and_the_old_one_gets_nothing() {
    let (first, a) = fake_edge().await;
    let (second, b) = fake_edge().await;
    let edge = seeded();
    edge.set_target(first);
    let client = origin(&edge);
    let old = cookie_of(&sign_in(&client, None).await);
    let seen_by_a = a.seen().len();
    assert_eq!(seen_by_a, 1);

    edge.set_target(second);
    let rotated = sign_in(&client, Some(&old)).await;
    rotated.assert_status(303);
    let new = cookie_of(&rotated);

    assert_eq!(
        a.seen().len(),
        seen_by_a,
        "the old target gets nothing more"
    );
    // B never got the old record, so it gets no tombstone for it.
    let seen = session_batches(&b.seen());
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!(seen[0].key, key_of(&id_of(&new)));
    assert!(seen[0].value.is_some());
}

#[tokio::test]
async fn an_edge_host_that_never_answers_delays_a_sign_in_by_the_bound_only() {
    let edge = seeded();
    edge.set_target(EdgeTarget::new(&silent_host().await, SECRET).expect("target"));
    let client = origin(&edge);
    let most = SESSION_PUBLISH_TIMEOUT + Duration::from_secs(3);

    let started = Instant::now();
    let first = tokio::time::timeout(most, sign_in(&client, None))
        .await
        .expect("the record publish is bounded");
    first.assert_status(303);
    let cookie = cookie_of(&first);
    client
        .get("/me/stations")
        .header("cookie", &cookie)
        .send()
        .await
        .assert_status(200);

    let second = tokio::time::timeout(most, sign_in(&client, Some(&cookie)))
        .await
        .expect("the tombstone publish is bounded");
    second.assert_status(503);
    assert!(second.header("set-cookie").is_none());
    client
        .get("/me/stations")
        .header("cookie", &cookie)
        .send()
        .await
        .assert_status(200);
    assert!(started.elapsed() < most * 2);
}

/// Two target changes at the same time: the session records go to the
/// target that `Edge::target` reports.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sessions_and_views_use_the_same_target_after_racing_changes() {
    const RACERS: usize = 4;
    const ROUNDS: usize = 300;
    let mut fakes = Vec::new();
    for _ in 0..RACERS {
        fakes.push(edge_common::fake_edge_url().await);
    }
    let edge = seeded();
    for round in 0..ROUNDS {
        let barrier = Arc::new(Barrier::new(RACERS));
        let racers: Vec<_> = fakes
            .iter()
            .map(|(url, _)| {
                let edge = edge.clone();
                let barrier = Arc::clone(&barrier);
                let target = EdgeTarget::new(url, SECRET).expect("target");
                std::thread::spawn(move || {
                    barrier.wait();
                    edge.set_target(target);
                })
            })
            .collect();
        for racer in racers {
            racer.join().expect("racer");
        }
        let id = format!("race-{round}");
        let data = HashMap::from([
            (USER_KEY.to_owned(), READER.to_owned()),
            (SHARD_KEY.to_owned(), SESSION_SHARD.to_owned()),
        ]);
        edge.sessions().save(&id, data).await.expect("save");
        let shown = edge.target().expect("a target").url().to_owned();
        let holder: Vec<_> = fakes
            .iter()
            .filter(|(_, fake)| fake.raw(&key_of(&id)).is_some())
            .map(|(url, _)| url.clone())
            .collect();
        assert_eq!(holder, vec![shown], "round {round}");
    }
}

#[tokio::test]
async fn the_origin_gives_claims_for_a_live_session_only() {
    let edge = seeded();
    let client = origin(&edge);
    let live = cookie_of(&sign_in(&client, None).await);
    let page = client
        .get("/me/stations")
        .header("cookie", &live)
        .send()
        .await;
    page.assert_status(200);
    page.assert_body_contains(&format!("<strong>{READER}</strong>"));

    client
        .get("/me/stations")
        .header("cookie", "autumn.sid=00000000-0000-4000-8000-000000000000")
        .send()
        .await
        .assert_status(401);

    let id = "00000000-0000-4000-8000-0000000000aa";
    let data = HashMap::from([
        (USER_KEY.to_owned(), READER.to_owned()),
        (ROLES_KEY.to_owned(), "reader".to_owned()),
        (EXPIRES_KEY.to_owned(), (now_secs() - 1).to_string()),
    ]);
    edge.sessions().save(id, data).await.expect("save");
    client
        .get("/me/stations")
        .header("cookie", &format!("{SESSION_COOKIE}={id}"))
        .send()
        .await
        .assert_status(401);
}

fn cookies(value: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(header::COOKIE, HeaderValue::from_str(value).expect("value"));
    headers
}

#[test]
fn the_cookie_gives_the_id_before_the_signature() {
    assert_eq!(
        cookie_session_id(&cookies("autumn.sid=4f1c-77aa")).as_deref(),
        Some("4f1c-77aa")
    );
    assert_eq!(
        cookie_session_id(&cookies("theme=dark; autumn.sid=abc.c2lnbmVk")).as_deref(),
        Some("abc")
    );
}

#[test]
fn a_missing_twice_set_or_odd_cookie_gives_no_id() {
    assert_eq!(cookie_session_id(&HeaderMap::new()), None);
    assert_eq!(cookie_session_id(&cookies("other=abc")), None);
    assert_eq!(
        cookie_session_id(&cookies("autumn.sid=a; autumn.sid=b")),
        None
    );
    assert_eq!(cookie_session_id(&cookies("autumn.sid=a_b")), None);
    assert_eq!(cookie_session_id(&cookies("autumn.sid=")), None);
    let long = format!("{SESSION_COOKIE}={}", "a".repeat(129));
    assert_eq!(cookie_session_id(&cookies(&long)), None);
    let longest = format!("{SESSION_COOKIE}={}", "a".repeat(128));
    assert!(cookie_session_id(&cookies(&longest)).is_some());
}
