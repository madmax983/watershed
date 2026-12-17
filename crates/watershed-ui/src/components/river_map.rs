//! The river map: a fixed drawing with six positions.

use maud::{Markup, html};

use basin::lifecycle::StationState;

use super::{state_class, state_words};
use crate::views::MapView;

const fn dot_class(state: StationState) -> &'static str {
    match state {
        StationState::Starting => "station-dot dot-starting",
        StationState::Flowing => "station-dot dot-flowing",
        StationState::Frozen => "station-dot dot-frozen",
        StationState::Dry => "station-dot dot-dry",
        StationState::Restoring => "station-dot dot-restoring",
    }
}

/// Render the map, with a table that says the same in words.
#[must_use]
pub fn river_map(map: &MapView) -> Markup {
    let label = format!("River map of {} stations", map.stations.len());
    html! {
        section id="map" aria-labelledby="map-title" {
            h2 id="map-title" { "The basin" }
            p class="basin-total" { "Basin total: " (map.total) " readings" }
            svg class="river-map" viewBox="0 0 700 400" role="img" aria-label=(label) {
                @for link in &map.links {
                    @if let (Some((x1, y1)), Some((x2, y2))) = (map.position(&link.from), map.position(&link.to)) {
                        @let dry = map.state(&link.from) == Some(StationState::Dry);
                        line class=(if dry { "river-link-dry" } else { "river-link" }) x1=(x1) y1=(y1) x2=(x2) y2=(y2) {}
                    }
                }
                @for s in &map.stations {
                    circle class=(dot_class(s.state)) cx=(s.x) cy=(s.y) r="18" {}
                    text class="station-label" x=(s.x) y=(s.y + 40) text-anchor="middle" { (s.slug) }
                }
            }
            table class="readings" {
                caption class="visually-hidden" { "Stations in words" }
                thead { tr { th scope="col" { "Station" } th scope="col" { "State" } th scope="col" { "Discharge" } } }
                tbody {
                    @for s in &map.stations {
                        tr {
                            th scope="row" { (s.slug) }
                            td class=(state_class(s.state)) { (state_words(s.state, s.since.as_deref())) }
                            td { (s.discharge_lps) " L/s" }
                        }
                    }
                }
            }
            @if let Some(standby) = &map.standby {
                p id="standby" class=(standby.class()) { "Standby: " (standby.words()) }
            }
            @if !map.members.is_empty() {
                p class="ws-muted" { (map.members) }
            }
        }
    }
}
