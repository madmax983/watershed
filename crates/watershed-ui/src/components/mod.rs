//! The components.

mod console;
mod coverage;
mod gauge_card;
mod river_map;
mod station_page;

pub use console::console_page;
pub use coverage::coverage_panel;
pub use gauge_card::gauge_card;
pub use river_map::river_map;
pub use station_page::{station_document, station_page};

use basin::lifecycle::StationState;

/// The text class for a station state.
pub(crate) const fn state_class(state: StationState) -> &'static str {
    match state {
        StationState::Starting => "state-starting",
        StationState::Flowing => "state-flowing",
        StationState::Frozen => "state-frozen",
        StationState::Dry => "state-dry",
        StationState::Restoring => "state-restoring",
    }
}

/// The words for a state, with the time it started.
pub(crate) fn state_words(state: StationState, since: Option<&str>) -> String {
    since.map_or_else(
        || state.label().to_owned(),
        |t| format!("{} since {t}", state.label()),
    )
}
