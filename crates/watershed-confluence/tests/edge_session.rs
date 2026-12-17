//! The session record the origin publishes for the edge (changelog entry 33).
//!
//! The JS host reads `session:<hex SHA-256 of the id>` and trusts a record
//! only while `expires_at` is after now. The origin reads the same records
//! with the same rules, so both lanes agree on who is signed in.
#![allow(clippy::expect_used, reason = "tests")]

use autumn_web::reexports::axum::http::{HeaderMap, HeaderValue, header};
use watershed_confluence::edge::session::{
    MAX_SESSION_RECORDS, SESSION_COOKIE, SessionRecord, SessionRecords, cookie_session_id,
    session_key,
};

fn cookies(value: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(header::COOKIE, HeaderValue::from_str(value).expect("value"));
    headers
}

#[test]
fn the_key_is_the_prefix_and_the_hex_sha256_of_the_id() {
    assert_eq!(
        session_key("abc").as_str(),
        "session:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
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

#[test]
fn a_record_serializes_as_the_js_host_reads_it() {
    let record = SessionRecord::new("hydrologist-7", vec!["reader".into()], 1_800_000_000);
    let json: serde_json::Value = serde_json::from_slice(&record.to_bytes()).expect("json");
    assert_eq!(
        json,
        serde_json::json!({"user_id": "hydrologist-7", "roles": ["reader"], "expires_at": 1_800_000_000})
    );
}

#[test]
fn a_record_is_live_only_before_it_expires() {
    let records = SessionRecords::default();
    records.insert(
        &session_key("abc"),
        &SessionRecord::new("u", Vec::new(), 1000),
    );
    let live = records.identity("abc", 999).expect("live");
    assert_eq!(live.user_id().as_str(), "u");
    assert!(
        records.identity("abc", 1000).is_none(),
        "expires_at == now is dead"
    );
    assert!(records.identity("abc", 1001).is_none());
    assert!(records.identity("other", 1).is_none());
}

#[test]
fn a_record_without_a_user_is_not_an_identity() {
    let records = SessionRecords::default();
    records.insert(
        &session_key("abc"),
        &SessionRecord::new("", Vec::new(), 2000),
    );
    assert!(records.identity("abc", 1).is_none());
}

#[test]
fn an_insert_drops_dead_records() {
    let records = SessionRecords::default();
    records.insert_at(
        &session_key("old"),
        &SessionRecord::new("u", Vec::new(), 100),
        50,
    );
    records.insert_at(
        &session_key("new"),
        &SessionRecord::new("u", Vec::new(), 900),
        100,
    );
    assert_eq!(records.len(), 1, "the record that died at 100 is gone");
    assert!(records.identity("new", 100).is_some());
}

#[test]
fn a_full_store_drops_the_record_that_dies_first() {
    let records = SessionRecords::default();
    let extra = 10;
    for n in 0..MAX_SESSION_RECORDS + extra {
        let expires = 10_000 + u64::try_from(n).expect("n");
        records.insert_at(
            &session_key(&format!("s{n}")),
            &SessionRecord::new("u", Vec::new(), expires),
            1,
        );
    }
    assert_eq!(records.len(), MAX_SESSION_RECORDS);
    assert!(
        records.identity("s0", 1).is_none(),
        "the first to die went first"
    );
    let newest = format!("s{}", MAX_SESSION_RECORDS + extra - 1);
    assert!(records.identity(&newest, 1).is_some());
}

#[test]
fn a_record_can_be_removed() {
    let records = SessionRecords::default();
    records.insert(
        &session_key("abc"),
        &SessionRecord::new("u", Vec::new(), u64::MAX),
    );
    assert!(records.remove(&session_key("abc")));
    assert!(!records.remove(&session_key("abc")));
    assert!(records.is_empty());
}

/// Review round 2: an insert names each record it drops, so the origin
/// can delete it at the edge.
#[test]
fn an_insert_names_the_records_it_drops() {
    let records = SessionRecords::default();
    let dead = session_key("dead");
    assert!(
        records
            .insert_at(&dead, &SessionRecord::new("u", Vec::new(), 100), 50)
            .is_empty()
    );
    let first = session_key("first");
    let dropped = records.insert_at(&first, &SessionRecord::new("u", Vec::new(), 10_000), 100);
    assert_eq!(dropped, vec![dead], "the dead record");
    for n in 1..MAX_SESSION_RECORDS {
        let expires = 20_000 + u64::try_from(n).expect("n");
        let dropped = records.insert_at(
            &session_key(&format!("s{n}")),
            &SessionRecord::new("u", Vec::new(), expires),
            100,
        );
        assert!(dropped.is_empty(), "{n}: the store is not full yet");
    }
    let dropped = records.insert_at(
        &session_key("one-more"),
        &SessionRecord::new("u", Vec::new(), 90_000),
        100,
    );
    assert_eq!(dropped, vec![first], "the record that dies first");
    let again = records.insert_at(
        &session_key("one-more"),
        &SessionRecord::new("u", Vec::new(), 90_001),
        100,
    );
    assert!(
        again.is_empty(),
        "a new record under the same key drops none"
    );
}

#[test]
fn an_insert_gives_the_expiry_of_each_dropped_record_and_take_returns_it() {
    let records = SessionRecords::default();
    let dead = session_key("dead");
    let _ = records.insert_at(&dead, &SessionRecord::new("u", Vec::new(), 100), 50);
    let live = session_key("live");
    let dropped = records.insert_expiring(&live, &SessionRecord::new("u", Vec::new(), 900), 200);
    assert_eq!(dropped, vec![(dead, 100)]);
    let taken = records.take(&live).expect("the record");
    assert_eq!(taken.expires_at, 900);
    assert!(records.take(&live).is_none());
}
