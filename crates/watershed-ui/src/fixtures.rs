//! Fixtures and mock routes for the catalogue and the preview.

use autumn_ui::AssetUrls;
use autumn_ui::fixture::{Catalogue, Fixture, Method, MockRequest};
use basin::ids::StationSlug;
use basin::lifecycle::StationState;
use basin::river::River;
use maud::{Markup, html};

use crate::components::{console_page, gauge_card, river_map, station_document};
use crate::views::{GaugeView, MapView, ReadingView, Safety, StationView};

fn slug(s: &str) -> StationSlug {
    // The fixture slugs are fixed and valid; the view tests use them.
    StationSlug::new(s).unwrap_or_else(|_| unreachable!("fixed fixture slug"))
}

/// A station with a reading in each safety state.
#[must_use]
pub fn sample_station() -> StationView {
    StationView {
        slug: slug("cedar"),
        name: "Cedar".into(),
        latitude: 51.507,
        longitude: -0.128,
        latest: Some(GaugeView {
            slug: slug("cedar"),
            name: "Cedar".into(),
            stage_cm: 84,
            discharge_lps: 1280,
            state: StationState::Flowing,
            safety: Safety::Solid,
            at: "12:00:00".into(),
            since: None,
        }),
        recent: vec![
            ReadingView {
                at: "12:00:00".into(),
                stage_cm: 84,
                discharge_lps: 1280,
                safety: Safety::Solid,
            },
            ReadingView {
                at: "11:59:58".into(),
                stage_cm: 80,
                discharge_lps: 1200,
                safety: Safety::Dashed,
            },
            ReadingView {
                at: "11:59:56".into(),
                stage_cm: 79,
                discharge_lps: 1180,
                safety: Safety::Gone,
            },
        ],
    }
}

/// The basin map with one dry station.
#[must_use]
pub fn sample_map() -> MapView {
    let mut map = MapView::of_river(&River::watershed(), StationState::Flowing);
    if let Some(s) = map.stations.iter_mut().find(|s| s.slug.as_str() == "cedar") {
        s.state = StationState::Dry;
        s.since = Some("12:00:03".into());
    }
    for (i, s) in map.stations.iter_mut().enumerate() {
        s.discharge_lps = u32::try_from(i).unwrap_or(0) * 300;
    }
    map.total = 1234;
    map.members = "8 members on every station".into();
    map
}

fn gauge(_: &dyn AssetUrls) -> Markup {
    sample_station()
        .latest
        .map_or_else(|| html! {}, |g| gauge_card(&g))
}

fn page(assets: &dyn AssetUrls) -> Markup {
    // Structured data off: see finding F-1.
    station_document(Some(&sample_station()), false).render(assets)
}

fn page_empty(assets: &dyn AssetUrls) -> Markup {
    station_document(None, false).render(assets)
}

fn map(_: &dyn AssetUrls) -> Markup {
    river_map(&sample_map())
}

fn console(_: &dyn AssetUrls) -> Markup {
    console_page(&sample_map())
}

fn map_mock(_: &MockRequest<'_>) -> Markup {
    river_map(&sample_map())
}

/// Add every fixture and mock route to a catalogue.
#[must_use]
pub fn register(c: Catalogue) -> Catalogue {
    c.fixture(Fixture::fragment("gauge-card", "Gauge card", gauge).group("Stations"))
        .fixture(Fixture::page("station-page", "Station page", page))
        .fixture(Fixture::page(
            "station-page-empty",
            "Station page, no reading",
            page_empty,
        ))
        .fixture(Fixture::fragment("river-map", "River map", map).group("Basin"))
        .fixture(Fixture::fragment("console-shell", "Console", console).group("Basin"))
        .mock(Method::Get, "/console/map", map_mock)
        .mock(Method::Post, "/console/stations/{slug}/kill", map_mock)
        .mock(Method::Post, "/console/stations/{slug}/freeze", map_mock)
        .mock(Method::Post, "/console/stations/{slug}/thaw", map_mock)
        .mock(Method::Post, "/console/stranger", map_mock)
        .mock(Method::Post, "/console/rain", map_mock)
}
