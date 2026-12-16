//! The station serves its sketches over HTTP. `TestApp` runs the real
//! handlers in process; nothing is mocked.

use autumn_web::prelude::*;
use autumn_web::test::{TestApp, TestClient};
use serde_json::json;
use watershed_station::api;
use watershed_station::core::{Role, StationCore};
use watershed_station::sketches::{self, BatchReceipt, Mergeable, SketchSnapshot};

use crate::common::{readings, slug};

fn station(role: Role) -> TestClient {
    TestApp::new()
        .routes(routes![
            api::rain,
            sketches::sketches,
            sketches::record_readings
        ])
        .state_initializer(move |state| state.insert_extension(StationCore::new(role)))
        .build()
}

fn alder() -> TestClient {
    station(Role::Station {
        slug: slug("alder"),
    })
}

fn batch_json(prefix: &str, n: u32) -> serde_json::Value {
    json!({ "readings": readings(prefix, n) })
}

#[tokio::test]
async fn the_station_serves_its_sketches() {
    let client = alder();
    let receipt: BatchReceipt = client
        .post("/sketches/readings")
        .json(&batch_json("logger-1", 40))
        .send()
        .await
        .assert_ok()
        .json();
    assert_eq!(receipt.accepted, 40);
    let snap: SketchSnapshot = client.get("/sketches").send().await.assert_ok().json();
    assert_eq!(snap.station, slug("alder"));
    assert_eq!(snap.readings.len(), 40);
    assert_eq!(
        Mergeable::from_snapshot(&snap).expect("decodes"),
        Mergeable::of_readings(&snap.readings)
    );
}

#[tokio::test]
async fn a_replayed_batch_is_flagged_over_http() {
    let client = alder();
    let body = batch_json("logger-2", 25);
    client
        .post("/sketches/readings")
        .json(&body)
        .send()
        .await
        .assert_ok();
    let replay: BatchReceipt = client
        .post("/sketches/readings")
        .json(&body)
        .send()
        .await
        .assert_ok()
        .json();
    assert_eq!(replay.accepted, 0);
    assert_eq!(replay.replayed.len(), 25);
    let snap: SketchSnapshot = client.get("/sketches").send().await.json();
    assert_eq!((snap.readings.len(), snap.replays), (25, 25));
}

#[tokio::test]
async fn a_bad_reading_is_a_400_and_changes_nothing() {
    let client = alder();
    let body = json!({ "readings": [
        { "id": "ok", "stage_cm": 0, "discharge_lps": 0 },
        { "id": "deep", "stage_cm": -5000, "discharge_lps": 0 },
    ]});
    client
        .post("/sketches/readings")
        .json(&body)
        .send()
        .await
        .assert_status(400);
    let empty_id = json!({ "readings": [{ "id": "", "stage_cm": 0, "discharge_lps": 0 }] });
    let status = client
        .post("/sketches/readings")
        .json(&empty_id)
        .send()
        .await
        .status;
    assert!(status.is_client_error(), "{status}");
    let snap: SketchSnapshot = client.get("/sketches").send().await.json();
    assert!(snap.readings.is_empty());
}

#[tokio::test]
async fn a_standby_has_no_sketches() {
    let client = station(Role::Standby);
    client.get("/sketches").send().await.assert_status(404);
    client
        .post("/sketches/readings")
        .json(&batch_json("x", 1))
        .send()
        .await
        .assert_status(404);
}

#[tokio::test]
async fn rain_feeds_the_sketches() {
    let client = alder();
    client
        .post("/rain")
        .json(&json!({ "mm": 5 }))
        .send()
        .await
        .assert_ok();
    client
        .post("/rain")
        .json(&json!({ "mm": 0 }))
        .send()
        .await
        .assert_ok();
    let snap: SketchSnapshot = client.get("/sketches").send().await.json();
    assert_eq!(snap.readings.len(), 2);
    assert!(
        snap.readings
            .iter()
            .all(|r| r.id.as_str().starts_with("alder/live/"))
    );
}
