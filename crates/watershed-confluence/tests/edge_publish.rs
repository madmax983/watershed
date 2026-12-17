//! The signed publish to the edge store (changelog entry 34).
//!
//! The vectors come from Python's `hmac` and `hashlib`, not from this crate.
#![allow(clippy::expect_used, reason = "tests")]

use std::sync::{Arc, Mutex};

use autumn_web::reexports::axum;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use watershed_confluence::edge::publish::{
    PUBLISH_PATH, PublishBatch, PublishEntry, PublishError, PublishTarget, Shard, ShardError,
    sign_batch, signature,
};

const SECRET: &[u8] = b"edge-secret";
const NOW: u64 = 1_765_290_000;

#[test]
fn the_signature_is_v1_and_the_hex_hmac_of_ts_dot_body() {
    assert_eq!(
        signature(SECRET, NOW, br#"{"a":1}"#),
        "v1=cadd6aa8b5e2ddbc54c0411bfaef3651d9b718a243166c4a16d1f10847c38b57"
    );
}

#[test]
fn another_secret_or_time_gives_another_signature() {
    let good = signature(SECRET, NOW, b"{}");
    assert_ne!(signature(b"other", NOW, b"{}"), good);
    assert_ne!(signature(SECRET, NOW + 1, b"{}"), good);
    assert_ne!(signature(SECRET, NOW, b"{ }"), good);
}

#[test]
fn a_shard_is_a_lower_case_name_of_at_most_128_bytes() {
    assert!(Shard::new("alder").is_ok());
    assert!(Shard::new("me").is_ok());
    assert!(Shard::new("a".repeat(128)).is_ok());
    assert_eq!(Shard::new(""), Err(ShardError::Length(0)));
    assert_eq!(Shard::new("a".repeat(129)), Err(ShardError::Length(129)));
    assert!(matches!(
        Shard::new("Alder"),
        Err(ShardError::Character('A'))
    ));
    assert!(matches!(Shard::new("-x"), Err(ShardError::Start)));
    assert!(matches!(Shard::new("a.b"), Err(ShardError::Character('.'))));
}

#[test]
fn the_batch_body_has_the_shape_the_js_host_reads() {
    let batch = PublishBatch {
        shard: Shard::new("alder").expect("shard"),
        version: 7,
        entries: vec![
            PublishEntry::put("alder", br#"{"slug":"alder"}"#.to_vec()),
            PublishEntry::delete("gone"),
        ],
    };
    let json: serde_json::Value =
        serde_json::from_slice(&batch.to_body().expect("body")).expect("json");
    assert_eq!(
        json,
        serde_json::json!({
            "shard": "alder",
            "version": 7,
            "entries": [
                {"key": "alder", "value_b64": "eyJzbHVnIjoiYWxkZXIifQ=="},
                {"key": "gone", "value_b64": null},
            ],
        })
    );
}

#[test]
fn a_signed_batch_signs_its_own_body() {
    let batch = PublishBatch {
        shard: Shard::new("alder").expect("shard"),
        version: 1,
        entries: vec![PublishEntry::put("k", b"v".to_vec())],
    };
    let signed = sign_batch(SECRET, &batch, NOW).expect("signed");
    assert_eq!(signed.timestamp, NOW);
    assert_eq!(signed.signature, signature(SECRET, NOW, &signed.body));
}

#[test]
fn a_target_is_a_scheme_a_host_and_a_port_only() {
    for bad in [
        "http://evil.example/x?",
        "http://evil.example/path",
        "http://evil.example#frag",
        "http://user@127.0.0.1:9",
        "http://127.0.0.1:99999",
        "http://127.0.0.1:",
        "http://[::1]junk",
        "http://",
        "http:// spaced",
    ] {
        assert!(PublishTarget::new(bad, "s").is_err(), "{bad}");
    }
    let v6 = PublishTarget::new("http://[::1]:8787", "s").expect("v6");
    assert_eq!(v6.host(), "::1");
    assert!(v6.is_loopback());
    let named = PublishTarget::new("https://Edge.Example", "s").expect("named");
    assert_eq!(named.host(), "edge.example");
    assert!(!named.is_loopback());
    assert!(
        PublishTarget::new("http://localhost:9", "s")
            .expect("local")
            .is_loopback()
    );
    assert!(
        !PublishTarget::new("http://127.0.0.1.evil.example", "s")
            .expect("evil")
            .is_loopback()
    );
}

#[test]
fn a_target_needs_an_http_url_and_a_secret() {
    assert!(PublishTarget::new("http://127.0.0.1:8787", "s").is_ok());
    assert!(PublishTarget::new("ftp://x", "s").is_err());
    assert!(PublishTarget::new("http://127.0.0.1:8787", "").is_err());
    let target = PublishTarget::new("http://127.0.0.1:8787/", "s").expect("target");
    assert_eq!(target.url(), "http://127.0.0.1:8787/__autumn/edge/publish");
}

/// One request the test edge saw: headers and body.
type Request = (HeaderMap, Vec<u8>);

/// What the test edge saw.
#[derive(Clone, Default)]
struct Seen(Arc<Mutex<Vec<Request>>>);

async fn record(
    State(seen): State<(Seen, StatusCode)>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> (StatusCode, &'static str) {
    seen.0
        .0
        .lock()
        .expect("lock")
        .push((headers, body.to_vec()));
    (seen.1, r#"{"written":1,"stale":0}"#)
}

async fn edge_answering(status: StatusCode) -> (String, Seen) {
    let seen = Seen::default();
    let router = axum::Router::new()
        .route(PUBLISH_PATH, axum::routing::post(record))
        .with_state((seen.clone(), status));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        axum::serve(listener, router).await.expect("serve");
    });
    (format!("http://{addr}"), seen)
}

fn one_entry() -> PublishBatch {
    PublishBatch {
        shard: Shard::new("alder").expect("shard"),
        version: 3,
        entries: vec![PublishEntry::put("alder", b"{}".to_vec())],
    }
}

#[tokio::test]
async fn send_posts_the_signed_headers_and_reads_the_receipt() {
    let (base, seen) = edge_answering(StatusCode::OK).await;
    let target = PublishTarget::new(&base, "edge-secret").expect("target");
    let receipt = target.send(&one_entry(), NOW).await.expect("sent");
    assert_eq!((receipt.written, receipt.stale), (1, 0));
    let (headers, body) = seen
        .0
        .lock()
        .expect("lock")
        .first()
        .cloned()
        .expect("one request");
    assert_eq!(headers["x-autumn-edge-timestamp"], NOW.to_string().as_str());
    assert_eq!(
        headers["x-autumn-edge-signature"],
        signature(SECRET, NOW, &body).as_str()
    );
}

#[tokio::test]
async fn a_refused_publish_is_an_error_with_the_status() {
    let (base, _) = edge_answering(StatusCode::UNAUTHORIZED).await;
    let target = PublishTarget::new(&base, "edge-secret").expect("target");
    let err = target.send(&one_entry(), NOW).await.expect_err("refused");
    assert!(
        matches!(err, PublishError::Refused { status: 401, .. }),
        "{err}"
    );
}

#[tokio::test]
async fn an_edge_that_does_not_answer_is_an_error() {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .expect("port")
        .port();
    let target = PublishTarget::new(&format!("http://127.0.0.1:{port}"), "s").expect("target");
    let err = target.send(&one_entry(), NOW).await.expect_err("down");
    assert!(matches!(err, PublishError::Http(_)), "{err}");
}
