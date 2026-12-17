//! Helpers for the edge tests: the origin under test and sample views.

#![allow(dead_code, clippy::expect_used, reason = "test helpers")]

use autumn_web::edge::EdgeCache;
use autumn_web::edge_support::EdgeIdentityLayer;
use autumn_web::reexports::axum;
use autumn_web::test::{TestApp, TestClient, TestResponse};
use basin::ids::StationSlug;
use watershed_confluence::edge::seed::Seed;
use watershed_confluence::edge::{self, Edge};
use watershed_ui::StationView;
use watershed_ui::fixtures::sample_station;

/// The confluence's edge routes over `edge`, wired as `edge::mount` and
/// `watershed_confluence::app` wire them on the app.
pub fn origin(edge: &Edge) -> TestClient {
    let installed = edge.clone();
    TestApp::new()
        .routes(edge::routes())
        .layer(axum::middleware::from_fn(edge::local::local_only))
        .layer(EdgeCache::layer(edge.kv()))
        .layer(EdgeIdentityLayer::new(edge.identity()))
        .state_initializer(move |state| state.insert_extension(installed))
        .build()
}

/// The fixture station, renamed to `slug`.
pub fn sample_view(slug: &str) -> StationView {
    let slug = StationSlug::new(slug).expect("slug");
    let mut view = sample_station();
    view.name = edge::views::station_name(&slug);
    if let Some(latest) = view.latest.as_mut() {
        latest.slug = slug.clone();
        latest.name.clone_from(&view.name);
    }
    view.slug = slug;
    view
}

/// The `name=value` part of the response's `Set-Cookie`.
pub fn cookie_of(response: &TestResponse) -> String {
    response
        .header("set-cookie")
        .and_then(|c| c.split(';').next())
        .expect("a session cookie")
        .to_owned()
}

/// The seeded reader of the test edge.
pub const READER: &str = "hydrologist";
/// The seeded reader's password.
pub const PASSWORD: &str = "test-password";
/// The admin token of the test edge.
pub const ADMIN_TOKEN: &str = "test-admin-token";

/// An edge with the test seed.
pub fn seeded() -> Edge {
    let seed = Seed {
        reader: READER.into(),
        password: PASSWORD.into(),
        admin_token: ADMIN_TOKEN.into(),
    };
    Edge::default()
        .with_account(seed.account())
        .with_admin(seed.admin())
}
