//! The public station page. It renders the same on the edge and the origin.

use autumn_ui::{AssetUrls, Document};
use maud::{Markup, html};

use super::gauge_card;
use crate::json_ld;
use crate::views::StationView;

/// The station page with its structured data.
///
/// `None` renders a stated empty state: a miss in the edge store is legal.
#[must_use]
pub fn station_page(view: Option<&StationView>, assets: &dyn AssetUrls) -> Markup {
    station_document(view, true).render(assets)
}

/// The station page as a document. `structured_data` adds the JSON-LD block.
///
/// The catalogue fixture turns the block off. See finding F-1.
#[must_use]
pub fn station_document(view: Option<&StationView>, structured_data: bool) -> Document {
    let title = view.map_or_else(
        || "Station".to_owned(),
        |v| format!("{} gauging station", v.name),
    );
    let body = html! {
        main class="ws-page" {
            header class="ws-header" {
                h1 { (title) }
                a href="/" { "Watershed" }
            }
            @match view {
                Some(v) => {
                    @if let Some(g) = &v.latest {
                        (gauge_card(g))
                    } @else {
                        p class="ws-empty" { "This station has not reported yet." }
                    }
                    h2 { "Recent readings" }
                    table class="readings" {
                        thead { tr { th scope="col" { "Time" } th scope="col" { "Stage" } th scope="col" { "Discharge" } th scope="col" { "Safety" } } }
                        tbody {
                            @for r in &v.recent {
                                tr class=(r.safety.class()) {
                                    td { (r.at) } td { (r.stage_cm) " cm" } td { (r.discharge_lps) " L/s" } td { (r.safety.words()) }
                                }
                            }
                        }
                    }
                    h2 { "Field note" }
                    form class="note-form" method="post" action={ "/s/" (v.slug) "/notes" } {
                        label for="note" { "Note for the hydrologist" }
                        textarea id="note" name="note" rows="3" {}
                        button class="control" type="submit" { "Send note" }
                    }
                }
                None => {
                    p class="ws-empty" { "No reading is published for this station yet." }
                }
            }
        }
    };
    let head = match view {
        Some(v) if structured_data => json_ld::script(v),
        _ => html! {},
    };
    Document::new(title, body)
        .theme_from_cookie()
        .csrf_from_origin()
        .stylesheet(crate::TOKENS_CSS_PATH)
        .stylesheet(crate::WATERSHED_CSS_PATH)
        .head(head)
}
