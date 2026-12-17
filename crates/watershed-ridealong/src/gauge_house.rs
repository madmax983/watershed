//! The gauge house: a small app with no `.routes()` handlers.
//!
//! Its one route comes from a merged axum router, the way a plugin mounts
//! its services. The ride-along tests run it as a real process for
//! devtools, HTTP/3 and post-quantum TLS.

use autumn_web::AppState;
use autumn_web::app::AppBuilder;
use autumn_web::reexports::axum::{Json, Router, routing::get};
use serde::Serialize;

/// The path of the gauge house reading.
pub const READING_PATH: &str = "/reading";

/// The reading that the gauge house shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct HouseReading {
    /// The stage, in centimetres.
    pub stage_cm: u32,
}

/// The stage that the gauge house always shows.
pub const HOUSE_STAGE_CM: u32 = 142;

async fn reading() -> Json<HouseReading> {
    Json(HouseReading {
        stage_cm: HOUSE_STAGE_CM,
    })
}

/// The merged router.
pub fn router() -> Router<AppState> {
    Router::new().route(READING_PATH, get(reading))
}

/// The app: the merged router only, and no `.routes()` call.
#[must_use]
pub fn app() -> AppBuilder {
    autumn_web::app().merge(router())
}
