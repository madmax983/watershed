//! The gauge card: one station's latest reading.

use maud::{Markup, html};

use super::{state_class, state_words};
use crate::views::GaugeView;

/// Render a gauge card.
#[must_use]
pub fn gauge_card(g: &GaugeView) -> Markup {
    html! {
        article class={ "gauge-card " (g.safety.class()) } aria-labelledby={ "gauge-" (g.slug) } {
            h3 id={ "gauge-" (g.slug) } { (g.name) }
            p class=(state_class(g.state)) { (state_words(g.state, g.since.as_deref())) }
            dl class="gauge-figures" {
                dt { "Stage" } dd { (g.stage_cm) " cm" }
                dt { "Discharge" } dd { (g.discharge_lps) " L/s" }
                dt { "Reading" } dd { (g.safety.words()) }
            }
            p class="ws-muted" { "Measured " (g.at) }
        }
    }
}
