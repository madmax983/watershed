//! The station and reading pages, with schema.org data.
//!
//! A station is a schema.org `Place`. A reading is a `Dataset` about that
//! place: `Observation` is not in the Autumn vocabulary (finding F-8).

use autumn_ui::Document;
use autumn_web::Route;
use autumn_web::assets::Fingerprinted;
use autumn_web::json_ld::JsonLd;
use autumn_web::prelude::*;
use basin::ids::StationSlug;
use basin::lifecycle::StationState;
use basin::river::{River, StationSpec};
use maud::{Markup, html};
use watershed_ui::fixtures::sample_station;
use watershed_ui::{GaugeView, ReadingView, StationView};

/// The display name of a station: its slug with a capital first letter.
fn display_name(slug: &StationSlug) -> String {
    let mut chars = slug.as_str().chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// The fixed demo view of one station of the river.
fn view_of(index: u32, spec: &StationSpec) -> StationView {
    let template = sample_station();
    let name = display_name(&spec.slug);
    let step = |cm: u32| cm + index * 7;
    let recent: Vec<ReadingView> = template
        .recent
        .iter()
        .map(|r| ReadingView {
            stage_cm: step(r.stage_cm),
            discharge_lps: r.discharge_lps + index * 150,
            ..r.clone()
        })
        .collect();
    let latest = recent.first().map(|r| GaugeView {
        slug: spec.slug.clone(),
        name: name.clone(),
        stage_cm: r.stage_cm,
        discharge_lps: r.discharge_lps,
        state: StationState::Flowing,
        safety: r.safety,
        at: r.at.clone(),
        since: None,
    });
    StationView {
        slug: spec.slug.clone(),
        name,
        latitude: 51.5 - f64::from(spec.position.1) / 1000.0,
        longitude: -0.4 + f64::from(spec.position.0) / 1000.0,
        latest,
        recent,
    }
}

/// The view of the station named `slug`, or `None` for no such station.
#[must_use]
pub fn station_view(slug: &str) -> Option<StationView> {
    let river = River::watershed();
    river
        .stations()
        .iter()
        .zip(0_u32..)
        .find(|(spec, _)| spec.slug.as_str() == slug)
        .map(|(spec, index)| view_of(index, spec))
}

/// Every station of the river, in river order.
#[must_use]
pub fn station_views() -> Vec<StationView> {
    let river = River::watershed();
    river
        .stations()
        .iter()
        .zip(0_u32..)
        .map(|(spec, index)| view_of(index, spec))
        .collect()
}

/// The path of a station page.
fn station_path(slug: &StationSlug) -> String {
    format!("/s/{slug}")
}

/// The station as a schema.org `Place`.
///
/// It equals `watershed_ui::json_ld::value`, which the edge capsule uses.
#[must_use]
pub fn place(v: &StationView) -> JsonLd {
    let description = v.latest.as_ref().map_or_else(
        || "No reading yet.".to_owned(),
        |g| {
            format!(
                "Stage {} cm, discharge {} L/s at {}.",
                g.stage_cm, g.discharge_lps, g.at
            )
        },
    );
    JsonLd::new("Place")
        .id(station_path(&v.slug))
        .set("name", &v.name)
        .set("identifier", v.slug.as_str())
        .set("url", station_path(&v.slug))
        .set("description", description)
        .set("geo", geo(v))
}

fn geo(v: &StationView) -> JsonLd {
    JsonLd::node("GeoCoordinates")
        .set("latitude", v.latitude)
        .set("longitude", v.longitude)
}

/// Reading `index` of a station as a schema.org `Dataset`, or `None` when
/// the station has no such reading.
#[must_use]
pub fn reading_dataset(v: &StationView, index: usize) -> Option<JsonLd> {
    let r = v.recent.get(index)?;
    let url = format!("{}/readings/{index}", station_path(&v.slug));
    let about = JsonLd::node("Place")
        .id(station_path(&v.slug))
        .set("name", &v.name)
        .set("geo", geo(v));
    Some(
        JsonLd::new("Dataset")
            .id(url.clone())
            .set("name", format!("{} gauge reading at {}", v.name, r.at))
            .set(
                "description",
                format!(
                    "Stage {} cm and discharge {} L/s at {}. The reading is {}.",
                    r.stage_cm,
                    r.discharge_lps,
                    r.at,
                    r.safety.words()
                ),
            )
            .set("url", url)
            .set("keywords", "river gauge, stage, discharge")
            .set("variableMeasured", "stage (cm), discharge (L/s)")
            .set("temporalCoverage", r.at.as_str())
            .set("spatialCoverage", about),
    )
}

fn not_found(what: &str) -> AutumnError {
    AutumnError::not_found_msg(format!("no such {what}"))
}

/// The list of stations.
#[get("/")]
#[public]
pub async fn index() -> Markup {
    let body = html! {
        main class="ws-page" {
            header class="ws-header" { h1 { "Watershed gauging stations" } }
            ul {
                @for v in station_views() {
                    li { a href=(station_path(&v.slug)) { (v.name) } }
                }
            }
        }
    };
    watershed_ui::shell("Watershed", body).render(&Fingerprinted)
}

/// One station page, with its `Place` data.
///
/// # Errors
///
/// 404 for a station that the river does not have.
#[get("/s/{slug}")]
#[public]
pub async fn station(slug: Path<String>) -> AutumnResult<Markup> {
    let v = station_view(&slug).ok_or_else(|| not_found("station"))?;
    Ok(watershed_ui::components::station_document(Some(&v), false)
        .head(place(&v).render())
        .render(&Fingerprinted))
}

/// One reading page, with its `Dataset` data.
///
/// # Errors
///
/// 404 for an unknown station or reading.
#[get("/s/{slug}/readings/{index}")]
#[public]
pub async fn reading(Path((slug, index)): Path<(String, usize)>) -> AutumnResult<Markup> {
    let v = station_view(&slug).ok_or_else(|| not_found("station"))?;
    let data = reading_dataset(&v, index).ok_or_else(|| not_found("reading"))?;
    let r = v.recent.get(index).ok_or_else(|| not_found("reading"))?;
    let title = format!("{} reading at {}", v.name, r.at);
    let body = html! {
        main class="ws-page" {
            header class="ws-header" {
                h1 { (title) }
                a href=(station_path(&v.slug)) { (v.name) }
            }
            table class="readings" {
                tbody {
                    tr class=(r.safety.class()) {
                        td { (r.at) } td { (r.stage_cm) " cm" } td { (r.discharge_lps) " L/s" } td { (r.safety.words()) }
                    }
                }
            }
        }
    };
    Ok(page(&title, body)
        .head(data.render())
        .render(&Fingerprinted))
}

fn page(title: &str, body: Markup) -> Document {
    watershed_ui::shell(title, body)
}

/// Every route of the app.
#[must_use]
pub fn routes() -> Vec<Route> {
    routes![index, station, reading]
}
