//! The two edge pages. Each one is a function of its request, the edge
//! store and the asset URLs, so both lanes give the same bytes.

use autumn_edge::prelude::*;
use autumn_edge::ui::Document;
use basin::ids::StationSlug;
use basin::river::River;
use maud::{Markup, html};
use watershed_ui::StationView;

use crate::{station_key, station_path};

/// The public page of one station.
///
/// It reads the station view from the edge store. A miss, or a value that
/// is not a view, renders the stated empty state with status 200. A path
/// that is not a slug gets 404 and reads no key.
#[get("/s/{slug}")]
#[edge(needs(kv))]
#[cfg_attr(not(target_arch = "wasm32"), autumn_web::public)]
pub async fn station_page(
    Path(slug): Path<String>,
    cache: EdgeCache,
    assets: EdgeAssets,
) -> (StatusCode, Html<String>) {
    let Ok(slug) = StationSlug::new(slug) else {
        return (StatusCode::NOT_FOUND, Html(not_found(&assets)));
    };
    let view = cache
        .get_string(&station_key(&slug))
        .and_then(|json| StationView::parse(&json))
        .filter(|view| view.slug == slug);
    let page = watershed_ui::station_page(view.as_ref(), &assets);
    (StatusCode::OK, Html(page.into_string()))
}

/// The reader's own page: who the claims name, and a link to each station.
///
/// The edge host gives the claims from a live session record. Without
/// claims the capsule declines and the origin answers. The route is open:
/// the identity extractor, not a guard, refuses a request with no claims.
#[get("/me/stations")]
#[edge(needs(identity))]
#[cfg_attr(not(target_arch = "wasm32"), autumn_web::public)]
pub async fn me_stations(identity: EdgeIdentity, assets: EdgeAssets) -> Html<String> {
    let river = River::watershed();
    let roles: Vec<&str> = identity.roles().iter().map(EdgeRole::as_str).collect();
    let body = html! {
        main class="ws-page" {
            header class="ws-header" {
                h1 { "Your stations" }
                a href="/" { "Watershed" }
            }
            p { "Signed in as " strong { (identity.user_id().as_str()) } }
            @if !roles.is_empty() {
                p { "Roles: " (roles.join(", ")) }
            }
            ul {
                @for slug in river.topo_order() {
                    li { a href=(station_path(slug.as_str())) { (slug.as_str()) } }
                }
            }
        }
    };
    Html(
        document("Your stations", body)
            .render(&assets)
            .into_string(),
    )
}

/// The page for a path that names no station.
fn not_found(assets: &EdgeAssets) -> String {
    let body = html! {
        main class="ws-page" {
            h1 { "No such station" }
            p class="ws-empty" { "A station name has lower-case letters, digits and hyphens." }
        }
    };
    document("No such station", body)
        .render(assets)
        .into_string()
}

/// The layout of the edge pages. The station page has its own.
fn document(title: &str, body: Markup) -> Document {
    Document::new(title, body)
        .theme_from_cookie()
        .csrf_from_origin()
        .stylesheet(watershed_ui::TOKENS_CSS_PATH)
        .stylesheet(watershed_ui::WATERSHED_CSS_PATH)
}
