//! Seeded bad fixtures. Each one breaks one rule of `autumn_ui::check`.
//!
//! The Act 1 failure is `gauge-undrawn`: a gauge card with a class that no
//! linked stylesheet has a rule for.

use autumn_ui::AssetUrls;
use autumn_ui::fixture::{Catalogue, Fixture};
use maud::{Markup, html};

/// The class with no rule in `watershed.css`.
pub const UNDRAWN_CLASS: &str = "gauge-undrawn";

/// A gauge card that uses [`UNDRAWN_CLASS`].
pub fn undrawn_gauge(_: &dyn AssetUrls) -> Markup {
    html! {
        article class={ "gauge-card " (UNDRAWN_CLASS) } {
            h3 { "Cedar" }
            p class="state-flowing" { "flowing" }
        }
    }
}

/// A reading with an inline style.
pub fn styled_reading(_: &dyn AssetUrls) -> Markup {
    html! { p class="ws-muted" style="color: red" { "84 cm" } }
}

/// A control whose URL no mock route answers.
pub fn unanswered_control(_: &dyn AssetUrls) -> Markup {
    html! { button class="control" hx-post="/console/flood" { "Flood" } }
}

/// A link to a stylesheet that does not exist.
pub fn missing_sheet(assets: &dyn AssetUrls) -> Markup {
    html! { a class="control" href=(assets.url("/static/css/missing.css")) { "Styles" } }
}

/// The real catalogue plus one seeded fixture.
pub fn with(id: &'static str, render: fn(&dyn AssetUrls) -> Markup) -> Catalogue {
    watershed_ui::catalogue().fixture(Fixture::fragment(id, "Seeded", render))
}
