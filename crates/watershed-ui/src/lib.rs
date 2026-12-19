//! Watershed markup. It has no `autumn-web` dependency, so the edge capsule
//! can build it for `wasm32-wasip1`.
//!
//! Each component has a view model, a markup function and a fixture. The
//! fixtures are registered in [`catalogue`].

pub mod components;
pub mod fixtures;
pub mod json_ld;
mod views;

use autumn_ui::fixture::Catalogue;
use autumn_ui::{Document, scripts, tokens};
use maud::Markup;

pub use components::{console_page, coverage_panel, gauge_card, river_map, station_page};
pub use views::{
    CoverageRow, GaugeView, MapLink, MapStation, MapView, ReadingView, Safety, StandbyHealth,
    StandbyView, StationCoverage, StationView,
};

/// The path of the Autumn design tokens.
pub const TOKENS_CSS_PATH: &str = "/static/css/autumn-tokens.css";
/// The path of the Watershed stylesheet.
pub const WATERSHED_CSS_PATH: &str = "/static/css/watershed.css";
/// The Watershed stylesheet.
pub const WATERSHED_CSS: &str = include_str!("../static/css/watershed.css");
/// The path of the console action script.
pub const CONSOLE_JS_PATH: &str = "/static/js/watershed-console.js";

/// The bytes of a static file that Watershed pages link.
///
/// The origin serves these. The catalogue check reads them. One source, so
/// both see the same file.
#[must_use]
pub fn asset(path: &str) -> Option<&'static [u8]> {
    Some(match path {
        TOKENS_CSS_PATH => tokens::TOKENS_CSS.as_bytes(),
        WATERSHED_CSS_PATH => WATERSHED_CSS.as_bytes(),
        CONSOLE_JS_PATH => include_bytes!("../static/js/watershed-console.js"),
        scripts::HTMX_JS_PATH => scripts::HTMX_JS,
        scripts::THEME_JS_PATH => scripts::THEME_JS.as_bytes(),
        scripts::CSRF_JS_PATH => scripts::CSRF_JS.as_bytes(),
        _ => return None,
    })
}

/// The layout for every Watershed page and fragment.
#[must_use]
pub fn shell(title: &str, body: Markup) -> Document {
    Document::new(title, body)
        .stylesheet(TOKENS_CSS_PATH)
        .stylesheet(WATERSHED_CSS_PATH)
        .deferred_script(scripts::HTMX_JS_PATH)
        .deferred_script(CONSOLE_JS_PATH)
}

/// Every Watershed fixture and the mock routes their controls call.
#[must_use]
pub fn catalogue() -> Catalogue {
    fixtures::register(Catalogue::new().shell(shell))
}
