//! Who may use the origin-only routes: the publish target, sign-in, field
//! notes and the control routes behind an edge node.
#![allow(clippy::expect_used, reason = "tests")]

mod edge_common;

use autumn_plugin_cloudflare::{EdgePublisher, PublishSecret};
use autumn_web::reexports::axum::http::{HeaderMap, HeaderValue};
use edge_common::{ADMIN_TOKEN, PASSWORD, READER, SECRET, cookie_of, origin, seeded};
use watershed_confluence::edge::local::allows;
use watershed_confluence::edge::routes::ADMIN_HEADER;
use watershed_confluence::edge::target::EdgeTarget;
use watershed_confluence::edge::{Edge, HostRefused};

fn target_body(url: &str) -> serde_json::Value {
    serde_json::json!({"url": url, "secret": SECRET})
}

#[tokio::test]
async fn the_publish_target_needs_the_admin_token() {
    let client = origin(&seeded());
    let body = target_body("http://127.0.0.1:9");
    client
        .post("/api/edge/target")
        .json(&body)
        .send()
        .await
        .assert_status(401);
    client
        .post("/api/edge/target")
        .header(ADMIN_HEADER, "not-the-token")
        .json(&body)
        .send()
        .await
        .assert_status(401);
    client
        .post("/api/edge/target")
        .header(ADMIN_HEADER, ADMIN_TOKEN)
        .json(&body)
        .send()
        .await
        .assert_status(200);
}

#[test]
fn public_origin_requires_the_worker_header_for_reader_routes_only() {
    use autumn_web::reexports::axum::http::{HeaderMap, HeaderValue};
    use watershed_confluence::edge::local::{ORIGIN_HEADER, OriginAccess};

    let remote = Some(std::net::Ipv4Addr::new(192, 0, 2, 2).into());
    let local = Some(std::net::Ipv4Addr::LOCALHOST.into());
    let policy = OriginAccess::locked("unit-test-worker-secret");
    let mut headers = HeaderMap::new();
    assert!(policy.permits("/console", &headers, local));
    assert!(!policy.permits("/s/alder", &headers, remote));
    headers.insert(
        ORIGIN_HEADER,
        HeaderValue::from_static("unit-test-worker-secret"),
    );
    assert!(policy.permits("/s/alder", &headers, remote));
    assert!(policy.permits("/me/session", &headers, remote));
    assert!(!policy.permits("/console", &headers, remote));
    headers.insert(
        "x-forwarded-host",
        HeaderValue::from_static("worker.example"),
    );
    assert!(!policy.permits("/api/basin", &headers, local));
    headers.append(ORIGIN_HEADER, HeaderValue::from_static("other"));
    assert!(!policy.permits("/s/alder", &headers, remote));
}

#[tokio::test]
async fn an_edge_with_no_admin_token_refuses_every_target() {
    let client = origin(&Edge::default());
    client
        .post("/api/edge/target")
        .header(ADMIN_HEADER, "")
        .json(&target_body("http://127.0.0.1:9"))
        .send()
        .await
        .assert_status(401);
}

#[tokio::test]
async fn the_publish_target_is_a_loopback_or_listed_host() {
    let edge = seeded().with_target_hosts(["edge.example"]);
    let client = origin(&edge);
    for (url, status) in [
        ("http://127.0.0.1:9", 200),
        ("http://localhost:9", 200),
        ("http://[::1]:9", 200),
        ("https://edge.example", 200),
        ("https://evil.example", 422),
        ("http://edge.example", 422),
        ("http://10.0.0.1:80", 422),
        ("http://127.0.0.1.evil.example", 422),
        ("http://evil.example/x?", 422),
        ("https://edge.example/x?y", 422),
        ("http://user@127.0.0.1:9", 422),
        ("ftp://127.0.0.1:9", 422),
    ] {
        let answer = client
            .post("/api/edge/target")
            .header(ADMIN_HEADER, ADMIN_TOKEN)
            .json(&target_body(url))
            .send()
            .await;
        assert_eq!(answer.status.as_u16(), status, "{url}: {}", answer.text());
    }
}

#[tokio::test]
async fn a_short_publish_secret_is_refused() {
    let client = origin(&seeded());
    client
        .post("/api/edge/target")
        .header(ADMIN_HEADER, ADMIN_TOKEN)
        .json(&serde_json::json!({"url": "http://127.0.0.1:9", "secret": "short"}))
        .send()
        .await
        .assert_status(422);
}

fn env_target(url: &str) -> EdgeTarget {
    let secret = PublishSecret::new(SECRET).expect("secret");
    let publisher = EdgePublisher::new(url, secret).expect("publisher");
    EdgeTarget::from_publisher(url, publisher).expect("target")
}

/// ADR-0006: the target from `AUTUMN_EDGE_PUBLISH_URL` at start passes the
/// same host check as the route.
#[test]
fn the_start_target_is_a_loopback_or_listed_host() {
    let edge = Edge::default().with_target_hosts(["edge.example"]);
    assert!(
        edge.set_checked_target(env_target("http://127.0.0.1:9"))
            .is_ok()
    );
    assert!(
        edge.set_checked_target(env_target("https://edge.example"))
            .is_ok()
    );
    assert_eq!(
        edge.set_checked_target(env_target("https://evil.example")),
        Err(HostRefused("evil.example".into()))
    );
    let unlisted = Edge::default();
    assert!(
        unlisted
            .set_checked_target(env_target("https://edge.example"))
            .is_err()
    );
    assert!(
        EdgeTarget::from_publisher(
            "https://user@edge.example",
            EdgePublisher::new(
                "https://edge.example",
                PublishSecret::new(SECRET).expect("secret")
            )
            .expect("publisher")
        )
        .is_err()
    );
}

#[tokio::test]
async fn sign_in_needs_the_seeded_reader_and_password() {
    let client = origin(&seeded());
    for form in [
        "user=hydrologist-7".to_owned(),
        format!("user={READER}&password=wrong"),
        format!("user=someone-else&password={PASSWORD}"),
    ] {
        let answer = client.post("/me/session").form(&form).send().await;
        assert_ne!(answer.status.as_u16(), 303, "{form}");
        assert!(answer.header("set-cookie").is_none(), "{form}");
    }
    client
        .post("/me/session")
        .form(&format!("user={READER}&password=wrong"))
        .send()
        .await
        .assert_status(401);
}

#[tokio::test]
async fn an_edge_with_no_account_refuses_every_sign_in() {
    let client = origin(&Edge::default());
    client
        .post("/me/session")
        .form(&format!("user={READER}&password={PASSWORD}"))
        .send()
        .await
        .assert_status(401);
}

#[tokio::test]
async fn sign_in_gives_a_new_session_id_and_ends_the_old_record() {
    let client = origin(&seeded());
    let form = format!("user={READER}&password={PASSWORD}");
    let first = client.post("/me/session").form(&form).send().await;
    first.assert_status(303);
    let planted = cookie_of(&first);
    let second = client
        .post("/me/session")
        .header("cookie", &planted)
        .form(&form)
        .send()
        .await;
    second.assert_status(303);
    let rotated = cookie_of(&second);
    let id = |c: &str| {
        c.split_once('=')
            .and_then(|(_, v)| v.split('.').next())
            .map(str::to_owned)
    };
    assert_ne!(id(&planted), id(&rotated), "the session id must change");
    client
        .get("/me/stations")
        .header("cookie", &rotated)
        .send()
        .await
        .assert_status(200);
    client
        .get("/me/stations")
        .header("cookie", &planted)
        .send()
        .await
        .assert_status(401);
}

#[tokio::test]
async fn a_cross_site_sign_in_is_refused() {
    let client = origin(&seeded());
    client
        .post("/me/session")
        .header("content-type", "application/x-www-form-urlencoded")
        .header("sec-fetch-site", "cross-site")
        .body(format!("user={READER}&password={PASSWORD}"))
        .send()
        .await
        .assert_status(403);
}

#[tokio::test]
async fn a_long_field_note_is_refused() {
    let client = origin(&Edge::default());
    let long = format!(
        "note={}",
        "a".repeat(watershed_station::sketches::MAX_NOTE_LEN + 1)
    );
    client
        .post("/s/alder/notes")
        .form(&long)
        .send()
        .await
        .assert_status(422);
}

#[tokio::test]
async fn the_note_store_keeps_only_the_newest_notes() {
    let edge = Edge::default();
    let client = origin(&edge);
    let max = watershed_station::sketches::MAX_NOTES;
    for n in 0..max + 5 {
        client
            .post("/s/alder/notes")
            .form(&format!("note=n{n}"))
            .send()
            .await
            .assert_status(303);
    }
    let notes = edge.notes();
    assert_eq!(notes.len(), max);
    assert_eq!(
        notes.last().map(|(_, n)| n.as_str()),
        Some(format!("n{}", max + 4).as_str())
    );
}

#[tokio::test]
async fn a_control_route_refuses_a_request_through_an_edge_node() {
    let client = origin(&seeded());
    for header in [
        "x-forwarded-for",
        "x-forwarded-host",
        "forwarded",
        "x-real-ip",
    ] {
        let answer = client
            .post("/api/edge/target")
            .header(header, "203.0.113.9")
            .header(ADMIN_HEADER, ADMIN_TOKEN)
            .json(&target_body("http://127.0.0.1:9"))
            .send()
            .await;
        assert_eq!(answer.status.as_u16(), 403, "{header}");
        let kv = client
            .get("/api/edge/kv")
            .header(header, "203.0.113.9")
            .send()
            .await;
        assert_eq!(kv.status.as_u16(), 403, "{header}");
    }
}

#[tokio::test]
async fn the_edge_routes_still_answer_a_request_through_an_edge_node() {
    let client = origin(&seeded());
    let fwd = ("x-forwarded-host", "alder.watershed.test");
    client
        .get("/s/alder")
        .header(fwd.0, fwd.1)
        .send()
        .await
        .assert_status(200);
    client
        .post("/s/alder/notes")
        .header(fwd.0, fwd.1)
        .form("note=x")
        .send()
        .await
        .assert_status(303);
    client
        .get("/me/stations")
        .header(fwd.0, fwd.1)
        .send()
        .await
        .assert_status(401);
}

#[test]
fn a_control_route_answers_only_a_loopback_peer() {
    let none = HeaderMap::new();
    let lan = Some("192.168.1.20".parse().expect("ip"));
    let v4 = Some("127.0.0.1".parse().expect("ip"));
    let v6 = Some("::1".parse().expect("ip"));
    let mapped = Some("::ffff:127.0.0.1".parse().expect("ip"));
    for path in [
        "/",
        "/console",
        "/console/stations/alder/kill",
        "/api/edge/target",
    ] {
        assert!(!allows(path, &none, lan), "{path}");
        assert!(allows(path, &none, v4), "{path}");
        assert!(allows(path, &none, v6), "{path}");
        assert!(allows(path, &none, mapped), "{path}");
    }
    let mut forwarded = HeaderMap::new();
    forwarded.insert("x-forwarded-proto", HeaderValue::from_static("http"));
    assert!(!allows("/console", &forwarded, v4));
    for path in [
        "/s/alder",
        "/s/alder/notes",
        "/me/stations",
        "/me/session",
        "/static/x.css",
    ] {
        assert!(allows(path, &forwarded, lan), "{path}");
    }
    for path in [
        "/s/",
        "/s/alder/other",
        "/s/a/b/notes",
        "/_autumn/inspect",
        "/static",
    ] {
        assert!(!allows(path, &forwarded, lan), "{path}");
    }
}
