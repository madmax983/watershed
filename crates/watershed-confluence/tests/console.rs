//! The console in process: who may press its controls, and what its page
//! shows.
//!
//! The supervisor here has a plan but runs no process, so each action that
//! reaches it fails with 409. A 403 shows that the guard refused the request
//! first. Nothing starts, so nothing must be stopped.

#![allow(clippy::expect_used, reason = "tests")]

use std::sync::Arc;

use autumn_web::test::{RequestBuilder, TestApp, TestClient};
use basin::river::River;
use watershed_confluence::console::{self, Console};
use watershed_confluence::drought::{self, Drought};
use watershed_confluence::plan::Plan;
use watershed_confluence::river_sketches;
use watershed_confluence::supervisor::Supervisor;

const HOST: &str = "127.0.0.1:3000";
const OWN: &str = "http://127.0.0.1:3000";
const EVIL: &str = "http://evil.example";
const STATIONS: [&str; 6] = ["alder", "birch", "cedar", "dunlin", "elm", "fen"];

struct Fixture {
    client: TestClient,
    _dir: tempfile::TempDir,
}

fn console_app() -> Fixture {
    let dir = tempfile::tempdir().expect("tempdir");
    let plan = Plan::create(dir.path(), &River::watershed()).expect("plan");
    let supervisor = Arc::new(Supervisor::new(
        plan,
        dir.path().join("no-such-station-binary"),
    ));
    let console = Console::new(supervisor, River::watershed());
    let client = TestApp::new()
        .routes(autumn_web::routes![
            console::console_index,
            console::console_map,
            console::console_action,
            console::console_stranger,
            console::console_rain,
            console::api_dial,
            drought::console_flood,
            drought::console_takeover,
            drought::console_giveback,
            river_sketches::api_sketch_readings,
        ])
        .state_initializer(move |state| {
            state.insert_extension(console);
            state.insert_extension(Drought::default());
        })
        .build();
    Fixture { client, _dir: dir }
}

/// What a browser sends for a form or an htmx request from `origin`.
fn from_browser(req: RequestBuilder, site: Option<&str>, origin: Option<&str>) -> RequestBuilder {
    let mut req = req.header("host", HOST);
    if let Some(site) = site {
        req = req.header("sec-fetch-site", site);
    }
    if let Some(origin) = origin {
        req = req.header("origin", origin);
    }
    req
}

async fn kill_alder(f: &Fixture, site: Option<&str>, origin: Option<&str>) -> u16 {
    let req = f.client.post("/console/stations/alder/kill");
    from_browser(req, site, origin).send().await.status.as_u16()
}

#[tokio::test]
async fn a_form_on_another_site_cannot_press_a_console_control() {
    let f = console_app();
    assert_eq!(
        kill_alder(&f, Some("cross-site"), Some(EVIL)).await,
        403,
        "a cross-site form must not reach the supervisor"
    );
    let rain = f.client.post("/console/rain");
    let rain = from_browser(rain, Some("cross-site"), Some(EVIL));
    assert_eq!(rain.send().await.status.as_u16(), 403);
    let stranger = f.client.post("/console/stranger");
    let stranger = from_browser(stranger, Some("cross-site"), Some(EVIL));
    assert_eq!(stranger.send().await.status.as_u16(), 403);
    for action in ["freeze", "thaw", "restart"] {
        let req = f.client.post(&format!("/console/stations/alder/{action}"));
        let status = from_browser(req, Some("cross-site"), Some(EVIL))
            .send()
            .await
            .status
            .as_u16();
        assert_eq!(status, 403, "{action}");
    }
}

#[tokio::test]
async fn a_page_on_another_port_of_the_same_host_is_refused() {
    // Ports do not change the site: a browser says `same-site` here.
    let f = console_app();
    let other_port = Some("http://127.0.0.1:8080");
    assert_eq!(kill_alder(&f, Some("same-site"), other_port).await, 403);
    assert_eq!(kill_alder(&f, Some("same-site"), None).await, 403);
}

#[tokio::test]
async fn an_older_browser_is_judged_by_its_origin() {
    let f = console_app();
    assert_eq!(kill_alder(&f, None, Some(EVIL)).await, 403);
    assert_eq!(kill_alder(&f, None, Some("null")).await, 403);
    assert_eq!(kill_alder(&f, None, Some(OWN)).await, 409);
}

#[tokio::test]
async fn the_console_page_and_a_client_without_a_browser_still_reach_the_supervisor() {
    let f = console_app();
    assert_eq!(
        kill_alder(&f, Some("same-origin"), Some(OWN)).await,
        409,
        "the console page reaches the supervisor (alder does not run here)"
    );
    assert_eq!(kill_alder(&f, Some("none"), None).await, 409);
    assert_eq!(
        kill_alder(&f, None, None).await,
        409,
        "the drill and curl send no browser header"
    );
    let rain = f.client.post("/console/rain");
    let rain = from_browser(rain, Some("same-origin"), Some(OWN));
    let response = rain.send().await;
    response.assert_status(200);
    assert_eq!(
        response.header("x-watershed-action-warning"),
        Some("No headwater confirmed the readings.")
    );
}

#[tokio::test]
async fn a_cross_site_dial_is_refused() {
    let f = console_app();
    let dial = f
        .client
        .post("/api/dial")
        .json(&serde_json::json!({ "from": "alder", "to": "stranger" }));
    let status = from_browser(dial, Some("cross-site"), Some(EVIL))
        .send()
        .await
        .status
        .as_u16();
    assert_eq!(status, 403);
}

#[tokio::test]
async fn the_console_shows_the_standby_and_a_restart_for_each_station() {
    // R1: six stations and one standby. A killed station can come back.
    let f = console_app();
    let page = f.client.get("/console").send().await;
    page.assert_status(200);
    let html = page.text();
    assert!(html.contains(r#"id="standby""#), "no standby: {html}");
    assert!(html.contains("Standby"), "{html}");
    assert!(html.contains("Standby: checking connection"));
    assert!(html.contains(r#"id="console-action-status" class="action-status" role="status""#));
    assert!(html.contains(r#"src="/static/js/watershed-console.js""#));
    for slug in STATIONS {
        let restart = format!(r#"hx-post="/console/stations/{slug}/restart""#);
        assert!(html.contains(&restart), "no restart for {slug}");
        assert!(html.contains(&format!("Restart {slug}")), "{slug}");
    }
    let map = f.client.get("/console/map").send().await.text();
    assert!(
        map.contains(r#"id="standby""#),
        "the polled map keeps the standby"
    );
}

const BATCH: &str =
    r#"{"station":"alder","readings":[{"id":"x-0","stage_cm":1,"discharge_lps":1}]}"#;

/// The Act 3 controls and the sketch batch route, each as a `POST`.
fn act_three_posts(f: &Fixture) -> Vec<(&'static str, RequestBuilder)> {
    let batch: serde_json::Value = serde_json::from_str(BATCH).expect("json");
    vec![
        ("flood", f.client.post("/console/flood")),
        (
            "takeover",
            f.client.post("/console/stations/alder/takeover"),
        ),
        (
            "giveback",
            f.client.post("/console/stations/alder/giveback"),
        ),
        (
            "sketches",
            f.client.post("/api/sketches/readings").json(&batch),
        ),
    ]
}

#[tokio::test]
async fn a_form_on_another_site_cannot_flood_take_over_or_give_back() {
    let f = console_app();
    for (name, req) in act_three_posts(&f) {
        let status = from_browser(req, Some("cross-site"), Some(EVIL))
            .send()
            .await
            .status
            .as_u16();
        assert_eq!(status, 403, "{name} from another site");
    }
}

#[tokio::test]
async fn the_act_three_controls_still_answer_a_client_without_a_browser() {
    // No process runs here: the flood reaches no station (200), the
    // supervisor refuses the takeover and the giveback (409), and the
    // batch finds no station to answer (502). None is the guard's 403.
    let f = console_app();
    let want = [
        ("flood", 200),
        ("takeover", 409),
        ("giveback", 409),
        ("sketches", 502),
    ];
    for ((name, req), (_, status)) in act_three_posts(&f).into_iter().zip(want) {
        let response = from_browser(req, None, None).send().await;
        assert_eq!(response.status.as_u16(), status, "{name}");
        if name == "flood" {
            assert_eq!(
                response.header("x-watershed-action-warning"),
                Some("No headwater confirmed the readings.")
            );
        }
    }
}
