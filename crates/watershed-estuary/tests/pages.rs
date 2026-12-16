//! The edge routes on the native edge router: the same router the capsule
//! builds, with no wasm in the loop.
#![allow(clippy::expect_used, reason = "test helpers")]

use std::sync::Arc;

use autumn_edge::reexports::axum;
use autumn_edge::reexports::axum::body::Body;
use autumn_edge::reexports::http::{Request, StatusCode};
use autumn_edge::ui::{EdgeAssets, Unhashed, scripts};
use autumn_edge::{
    EdgeCache, EdgeIdentity, EdgeKv, EdgeRole, EdgeUserId, FALLTHROUGH_SENTINEL, InMemoryEdgeKv,
    build_edge_router,
};
use proptest::prelude::*;
use tower::ServiceExt as _;
use watershed_estuary::{ME_PATH, edge_routes, station_key, station_path};
use watershed_ui::fixtures::sample_station;

struct Answer {
    status: StatusCode,
    sentinel: Option<String>,
    body: String,
}

fn kv_with_sample() -> InMemoryEdgeKv {
    let view = sample_station();
    InMemoryEdgeKv::new().with(station_key(&view.slug), view.to_json())
}

async fn get(uri: &str, kv: impl EdgeKv + 'static, identity: Option<EdgeIdentity>) -> Answer {
    let router = build_edge_router(edge_routes())
        .layer(EdgeCache::layer(Arc::new(kv)))
        .layer(EdgeAssets::layer(Arc::new(Unhashed)));
    let mut request = Request::builder()
        .uri(uri)
        .body(Body::empty())
        .expect("request");
    if let Some(identity) = identity {
        request.extensions_mut().insert(identity);
    }
    let response = router.oneshot(request).await.expect("infallible");
    let status = response.status();
    let sentinel = response
        .headers()
        .get(FALLTHROUGH_SENTINEL)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    Answer {
        status,
        sentinel,
        body: String::from_utf8(bytes.to_vec()).expect("utf-8"),
    }
}

fn reader() -> EdgeIdentity {
    EdgeIdentity::new(
        EdgeUserId::new("hydrologist-7"),
        vec![EdgeRole::new("reader")],
    )
}

#[tokio::test]
async fn the_station_page_renders_the_view_in_the_store() {
    let page = get("/s/cedar", kv_with_sample(), None).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("Cedar gauging station"), "{}", page.body);
    assert!(page.body.contains("1280"), "the discharge is on the page");
}

#[tokio::test]
async fn the_station_page_carries_the_place_json_ld() {
    let page = get("/s/cedar", kv_with_sample(), None).await;
    assert!(page.body.contains(r#""@type":"Place""#), "{}", page.body);
    assert!(page.body.contains(r#""@type":"GeoCoordinates""#));
}

#[tokio::test]
async fn the_framework_scripts_fill_the_theme_and_csrf_slots() {
    let page = get("/s/cedar", kv_with_sample(), None).await;
    assert!(page.body.contains(scripts::THEME_JS_PATH), "{}", page.body);
    assert!(page.body.contains(scripts::CSRF_JS_PATH), "{}", page.body);
}

#[tokio::test]
async fn a_miss_renders_the_stated_empty_state() {
    let page = get("/s/alder", InMemoryEdgeKv::new(), None).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(
        page.body
            .contains("No reading is published for this station yet."),
        "{}",
        page.body
    );
}

#[tokio::test]
async fn a_value_that_is_not_a_view_renders_the_empty_state() {
    let kv = InMemoryEdgeKv::new().with("alder", "{not json");
    let page = get("/s/alder", kv, None).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("No reading is published"));
}

#[tokio::test]
async fn a_path_that_is_not_a_slug_is_not_found_and_reads_no_key() {
    // A key with this name exists: the handler must not read it.
    let kv = InMemoryEdgeKv::new().with("session:abc", "secret");
    let page = get("/s/session:abc", kv, None).await;
    assert_eq!(page.status, StatusCode::NOT_FOUND);
    assert!(!page.body.contains("secret"));
}

#[tokio::test]
async fn the_reader_page_names_the_reader_from_the_claims() {
    let page = get(ME_PATH, InMemoryEdgeKv::new(), Some(reader())).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("hydrologist-7"), "{}", page.body);
    assert!(page.body.contains(&station_path(
        &basin::ids::StationSlug::new("alder").expect("slug")
    )));
}

#[tokio::test]
async fn the_reader_page_without_claims_declines_to_the_origin() {
    let page = get(ME_PATH, InMemoryEdgeKv::new(), None).await;
    assert_eq!(page.sentinel.as_deref(), Some("missing_capability"));
    assert!(!page.status.is_success());
}

#[test]
fn the_capsule_serves_two_routes_with_their_needs() {
    let routes = edge_routes();
    let shape: Vec<(&str, usize)> = routes.iter().map(|r| (r.path, r.needs.len())).collect();
    assert_eq!(shape, vec![("/s/{slug}", 1), (ME_PATH, 1)]);
}

proptest! {
    /// Any view in the store renders a page that names the station.
    #[test]
    fn any_stored_view_renders(stage in 0u32..100_000, discharge in 0u32..1_000_000) {
        let mut view = sample_station();
        if let Some(latest) = view.latest.as_mut() {
            latest.stage_cm = stage;
            latest.discharge_lps = discharge;
        }
        let kv = InMemoryEdgeKv::new().with("cedar", view.to_json());
        let rt = tokio::runtime::Builder::new_current_thread().build().expect("runtime");
        let page = rt.block_on(get("/s/cedar", kv, None));
        prop_assert_eq!(page.status, StatusCode::OK);
        let discharge_text = format!("{discharge} L/s");
        prop_assert!(page.body.contains(&discharge_text));
    }
}

#[tokio::test]
async fn a_view_under_another_station_key_renders_the_empty_state() {
    // The store holds Cedar's view under the key of Alder.
    let kv = InMemoryEdgeKv::new().with("alder", sample_station().to_json());
    let page = get("/s/alder", kv, None).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("No reading is published"));
    assert!(!page.body.contains("Cedar"));
}
