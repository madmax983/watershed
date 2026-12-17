//! The coverage panel: each reading drawn by its coverage.

use maud::{Markup, html};

use basin::ids::StationSlug;

use crate::views::StationCoverage;

/// The coverage panel. A covered reading is solid, a pending one dashed, a
/// lost one gone.
///
/// Each station offers a takeover. There is one standby, so while it serves
/// a station, the other takeovers are off.
#[must_use]
pub fn coverage_panel(stations: &[StationCoverage]) -> Markup {
    let busy = stations
        .iter()
        .find(|s| s.served_by.is_some())
        .map(|s| &s.slug);
    html! {
        section id="coverage" aria-label="Reading coverage" hx-get="/console/coverage" hx-trigger="every 2s" hx-select="#coverage" hx-swap="outerHTML" {
            h2 { "Coverage" }
            @if stations.is_empty() {
                p class="ws-empty" { "No station reports coverage yet." }
            }
            @for s in stations {
                (station(s, busy))
            }
            div class="controls" {
                button class="control" type="button" hx-post="/console/flood" hx-target="#coverage" hx-select="#coverage" hx-swap="outerHTML" { "Make a flood" }
            }
        }
    }
}

fn plural(n: usize, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}

fn station(s: &StationCoverage, busy: Option<&StationSlug>) -> Markup {
    html! {
        article aria-label={ "Coverage of " (s.slug) } {
            h3 {
                (s.slug)
                @if let Some(by) = &s.served_by {
                    " " span class="state-restoring" { "served by " (by) }
                }
            }
            @if s.broken > 0 {
                p class="state-dry" role="alert" {
                    (plural(s.broken, "covered reading")) " are missing. Invariant I-7 is broken."
                }
            }
            @if s.lost > 0 {
                p class="state-frozen" {
                    (plural(s.lost, "reading")) " lost: " (if s.lost == 1 { "it was" } else { "they were" }) " pending when the station stopped."
                }
            }
            @if !s.ready {
                p class="ws-empty" { "No reading store is open." }
            } @else if s.rows.is_empty() {
                p class="ws-empty" { "No readings yet." }
            } @else {
                table class="readings" {
                    thead { tr { th { "Reading" } th { "At" } th { "Stage (cm)" } th { "Coverage" } } }
                    tbody {
                        @for r in &s.rows {
                            tr class=(r.safety().class()) {
                                td { (r.id) }
                                td { (r.at) }
                                td { (r.stage_cm) }
                                td { (r.word()) span class="visually-hidden" { ", " (r.safety().words()) } }
                            }
                        }
                    }
                }
            }
            div class="controls" role="group" aria-label={ "Takeover of " (s.slug) } {
                @if s.served_by.is_some() {
                    button class="control" type="button" hx-post={ "/console/stations/" (s.slug) "/giveback" } hx-target="#coverage" hx-select="#coverage" hx-swap="outerHTML" { "Give " (s.slug) " back" }
                } @else if let Some(other) = busy {
                    button class="control control-danger" type="button" disabled aria-describedby={ "busy-" (s.slug) } { "Kill " (s.slug) " and take over" }
                    span id={ "busy-" (s.slug) } class="ws-empty" { "The standby serves " (other) "." }
                } @else {
                    button class="control control-danger" type="button" hx-post={ "/console/stations/" (s.slug) "/takeover" } hx-target="#coverage" hx-select="#coverage" hx-swap="outerHTML" { "Kill " (s.slug) " and take over" }
                }
            }
        }
    }
}
