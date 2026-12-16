//! The Watershed edge lane.
//!
//! One source serves two lanes. The capsule (`edge-capsule`, built for
//! `wasm32-wasip1`) runs [`edge_routes`]. The confluence mounts the same
//! handlers as origin routes.

pub mod pages;

use autumn_edge::EdgeRoute;

pub use pages::{me_stations, station_page};

/// The path of the reader page.
pub const ME_PATH: &str = "/me/stations";

/// The edge store key of a station view. One key per station.
#[must_use]
pub fn station_key(slug: &basin::ids::StationSlug) -> String {
    slug.as_str().to_owned()
}

/// The path of a station page.
#[must_use]
pub fn station_path(slug: &basin::ids::StationSlug) -> String {
    format!("/s/{}", slug.as_str())
}

/// Every route the capsule serves.
#[must_use]
pub fn edge_routes() -> Vec<EdgeRoute> {
    autumn_edge::edge_routes![pages::station_page, pages::me_stations]
}
