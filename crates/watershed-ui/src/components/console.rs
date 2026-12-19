//! The console: the map and the controls to kill, freeze, thaw or restart
//! a station.

use maud::{Markup, html};

use super::river_map;
use crate::views::MapView;

/// The console body. The confluence wraps it in [`crate::shell`].
#[must_use]
pub fn console_page(map: &MapView) -> Markup {
    html! {
        main class="ws-page" {
            header class="ws-header" {
                h1 { "Watershed confluence" }
                span class="ws-muted" { "Autumn 0.12.0 at work" }
            }
            p id="console-action-status" class="action-status" role="status" aria-atomic="true" {}
            div id="console" hx-get="/console/map" hx-trigger="every 2s" hx-select="#map" hx-target="#map" hx-swap="outerHTML" {
                (river_map(map))
            }
            h2 { "Controls" }
            @for s in &map.stations {
                div class="controls" role="group" aria-label={ "Controls for " (s.slug) } {
                    button class="control control-danger" type="button" hx-post={ "/console/stations/" (s.slug) "/kill" } hx-target="#map" hx-select="#map" hx-swap="outerHTML" { "Kill " (s.slug) }
                    button class="control" type="button" hx-post={ "/console/stations/" (s.slug) "/freeze" } hx-target="#map" hx-select="#map" hx-swap="outerHTML" { "Freeze " (s.slug) }
                    button class="control" type="button" hx-post={ "/console/stations/" (s.slug) "/thaw" } hx-target="#map" hx-select="#map" hx-swap="outerHTML" { "Thaw " (s.slug) }
                    button class="control" type="button" hx-post={ "/console/stations/" (s.slug) "/restart" } hx-target="#map" hx-select="#map" hx-swap="outerHTML" { "Restart " (s.slug) }
                }
            }
            div class="controls" {
                button class="control" type="button" hx-post="/console/stranger" hx-target="#map" hx-select="#map" hx-swap="outerHTML" { "Add a stranger" }
                button class="control" type="button" hx-post="/console/rain" hx-target="#map" hx-select="#map" hx-swap="outerHTML" { "Make it rain" }
            }
        }
    }
}
