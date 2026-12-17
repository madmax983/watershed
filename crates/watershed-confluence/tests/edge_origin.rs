//! The origin lane of the edge routes: the confluence mounts the same
//! handlers as the capsule, over its own edge store.
#![allow(clippy::expect_used, reason = "tests")]

mod edge_common;

use edge_common::{PASSWORD, READER, cookie_of, origin, sample_view, seeded};
use watershed_confluence::edge::Edge;
use watershed_ui::StationView;

#[tokio::test]
async fn the_origin_serves_the_station_page_from_its_store() {
    let edge = Edge::default();
    assert!(edge.put_view(&sample_view("alder")));
    let client = origin(&edge);
    let page = client.get("/s/alder").send().await;
    page.assert_status(200);
    page.assert_body_contains("Alder gauging station");
}

#[tokio::test]
async fn the_origin_renders_the_empty_state_on_a_miss() {
    let client = origin(&Edge::default());
    let page = client.get("/s/birch").send().await;
    page.assert_status(200);
    page.assert_body_contains("No reading is published for this station yet.");
}

#[tokio::test]
async fn put_view_reports_a_change_only_once() {
    let edge = Edge::default();
    assert!(edge.put_view(&sample_view("alder")));
    assert!(
        !edge.put_view(&sample_view("alder")),
        "same bytes: no change"
    );
    let mut other = sample_view("alder");
    other.name = "Alder Mill".into();
    assert!(edge.put_view(&other));
}

#[tokio::test]
async fn the_key_file_api_lists_every_view_as_text() {
    let edge = Edge::default();
    assert!(edge.put_view(&sample_view("alder")));
    let client = origin(&edge);
    let kv: std::collections::BTreeMap<String, String> =
        client.get("/api/edge/kv").send().await.json();
    let view = StationView::parse(&kv["alder"]).expect("a view");
    assert_eq!(view, sample_view("alder"));
    assert_eq!(kv.len(), 1);
}

#[tokio::test]
async fn sign_in_sets_a_session_and_the_reader_page_names_the_reader() {
    let client = origin(&seeded());
    let signed_in = client
        .post("/me/session")
        .form(&format!("user={READER}&password={PASSWORD}"))
        .send()
        .await;
    signed_in.assert_status(303);
    let cookie = cookie_of(&signed_in);
    let page = client
        .get("/me/stations")
        .header("cookie", &cookie)
        .send()
        .await;
    page.assert_status(200);
    page.assert_body_contains(&format!("<strong>{READER}</strong>"));
}

#[tokio::test]
async fn the_reader_page_without_a_live_record_is_unauthorized() {
    let client = origin(&Edge::default());
    client.get("/me/stations").send().await.assert_status(401);
    client
        .get("/me/stations")
        .header("cookie", "autumn.sid=00000000-0000-0000-0000-000000000000")
        .send()
        .await
        .assert_status(401);
}

#[tokio::test]
async fn a_bad_user_name_is_refused() {
    let client = origin(&Edge::default());
    client
        .post("/me/session")
        .form("user=")
        .send()
        .await
        .assert_status(422);
    let long = format!("user={}", "a".repeat(65));
    client
        .post("/me/session")
        .form(&long)
        .send()
        .await
        .assert_status(422);
}

#[tokio::test]
async fn a_field_note_is_a_write_the_origin_takes() {
    let client = origin(&Edge::default());
    let answer = client
        .post("/s/alder/notes")
        .form("note=gauge+board+loose")
        .send()
        .await;
    answer.assert_status(303);
    assert_eq!(answer.header("location"), Some("/s/alder"));
    client
        .post("/s/not_a_slug/notes")
        .form("note=x")
        .send()
        .await
        .assert_status(404);
}

#[tokio::test]
async fn with_csrf_on_the_origin_answers_the_route_the_csrf_script_reads() {
    // Entry 32: an edge page has no token; `autumn-csrf.js` fetches one
    // from the origin.
    let mut config = autumn_web::config::AutumnConfig::default();
    config.security.csrf.enabled = true;
    let client = autumn_web::test::TestApp::new()
        .config(config)
        .routes(watershed_confluence::edge::routes())
        .build();
    client.get("/_autumn/csrf").send().await.assert_status(200);
}

#[tokio::test]
async fn with_csrf_off_there_is_no_token_route() {
    let client = origin(&Edge::default());
    client.get("/_autumn/csrf").send().await.assert_status(404);
}
