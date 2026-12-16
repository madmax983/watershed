//! Act 6 release gate routes on a `TestApp`.
//!
//! The stable build and the canary build serve the same routes. The tests
//! with `cfg(feature = "canary")` run under
//! `cargo test -p watershed-station --features canary`.

#![allow(clippy::expect_used, reason = "test helpers")]

use std::collections::BTreeMap;

use autumn_web::test::{TestApp, TestClient};
use watershed_station::canary::{self, RELEASE, VARIANT_HEADER};

fn client() -> TestClient {
    TestApp::new()
        .routes(canary::routes())
        .state_initializer(canary::install)
        .build()
}

async fn split(client: &TestClient, observers: u32) -> BTreeMap<String, u32> {
    let mut counts = BTreeMap::new();
    for i in 0..observers {
        let page = client.get(&format!("/gauge?observer=obs-{i}")).send().await;
        page.assert_status(200);
        let variant = page.header(VARIANT_HEADER).expect("a variant").to_owned();
        *counts.entry(variant).or_insert(0) += 1;
    }
    counts
}

async fn submit(client: &TestClient, submissions: u32) -> BTreeMap<u16, u32> {
    let mut counts = BTreeMap::new();
    for i in 0..submissions {
        let answer = client
            .post("/gauge/readings")
            .form(&format!("observer=obs-{i}&stage_cm={}", 100 + i))
            .send()
            .await;
        *counts.entry(answer.status.as_u16()).or_insert(0) += 1;
    }
    counts
}

#[tokio::test]
async fn the_release_route_names_the_build() {
    let client = client();
    let answer = client.get("/release").send().await;
    answer.assert_status(200);
    assert_eq!(answer.text(), RELEASE);
}

#[tokio::test]
async fn the_gauge_form_renders_a_form_for_the_observer() {
    let client = client();
    let page = client.get("/gauge?observer=obs-7").send().await;
    page.assert_status(200);
    page.assert_body_contains("action=\"/gauge/readings\"");
    page.assert_body_contains("obs-7");
}

#[tokio::test]
async fn an_observer_keeps_its_variant() {
    let client = client();
    let first = client.get("/gauge?observer=obs-1").send().await;
    let again = client.get("/gauge?observer=obs-1").send().await;
    assert_eq!(first.header(VARIANT_HEADER), again.header(VARIANT_HEADER));
    // A returning observer takes no slot: the next new observer gets the
    // second slot of the rotation.
    let second = client.get("/gauge?observer=obs-2").send().await;
    assert_ne!(first.header(VARIANT_HEADER), second.header(VARIANT_HEADER));
}

#[tokio::test]
async fn a_bad_observer_is_refused() {
    let client = client();
    client
        .get("/gauge?observer=Not%20An%20Id")
        .send()
        .await
        .assert_status(422);
    let long = "o".repeat(65);
    client
        .get(&format!("/gauge?observer={long}"))
        .send()
        .await
        .assert_status(422);
    client
        .get(&format!("/gauge?observer={}", "o".repeat(64)))
        .send()
        .await
        .assert_status(200);
}

#[tokio::test]
async fn a_reading_out_of_range_is_refused() {
    // The canary loses some stored readings with a 500, so an accepted
    // reading is any answer but 422.
    let client = client();
    for (stage, refused) in [(0, false), (2_000, false), (2_001, true)] {
        let answer = client
            .post("/gauge/readings")
            .form(&format!("observer=obs-1&stage_cm={stage}"))
            .send()
            .await;
        assert_eq!(answer.status.as_u16() == 422, refused, "stage {stage}");
    }
}

#[tokio::test]
async fn a_trend_window_out_of_range_is_refused() {
    let client = client();
    client.get("/trend/0").send().await.assert_status(422);
    client.get("/trend/1001").send().await.assert_status(422);
    let answer = client.get("/trend/1").send().await;
    answer.assert_status(200);
    answer.assert_body_contains("\"window\":1");
}

#[cfg(not(feature = "canary"))]
#[tokio::test]
async fn the_stable_split_is_even() {
    let counts = split(&client(), 1_000).await;
    assert_eq!(counts.get("control"), Some(&500), "{counts:?}");
    assert_eq!(counts.get("compact"), Some(&500), "{counts:?}");
}

#[cfg(not(feature = "canary"))]
#[tokio::test]
async fn the_stable_release_stores_every_reading() {
    let counts = submit(&client(), 40).await;
    assert_eq!(counts, BTreeMap::from([(201, 40)]));
}

#[cfg(feature = "canary")]
#[tokio::test]
async fn the_canary_split_is_skewed_to_control() {
    let counts = split(&client(), 1_000).await;
    assert_eq!(counts.get("control"), Some(&600), "{counts:?}");
    assert_eq!(counts.get("compact"), Some(&400), "{counts:?}");
}

#[cfg(feature = "canary")]
#[tokio::test]
async fn the_canary_loses_fifteen_of_forty_readings() {
    let counts = submit(&client(), 40).await;
    assert_eq!(counts, BTreeMap::from([(201, 25), (500, 15)]));
}

#[cfg(feature = "canary")]
#[tokio::test]
async fn a_refused_reading_does_not_take_a_store_slot() {
    // A 422 is refused before the store, so it does not move the fault's
    // three-in-eight schedule.
    let client = client();
    client
        .post("/gauge/readings")
        .form("observer=obs-1&stage_cm=9999")
        .send()
        .await
        .assert_status(422);
    let counts = submit(&client, 8).await;
    assert_eq!(counts, BTreeMap::from([(201, 5), (500, 3)]));
}
