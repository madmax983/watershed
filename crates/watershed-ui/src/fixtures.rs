//! Fixtures and mock routes for the catalogue and the preview.

use autumn_ui::AssetUrls;
use autumn_ui::fixture::{Catalogue, Fixture, Method, MockRequest};
use basin::coverage::Coverage;
use basin::ids::StationSlug;
use basin::lifecycle::StationState;
use basin::river::River;
use maud::{Markup, html};

use crate::components::{console_page, coverage_panel, gauge_card, river_map, station_document};
use crate::views::{
    CoverageRow, GaugeView, MapView, ReadingView, Safety, StandbyHealth, StandbyView,
    StationCoverage, StationView,
};

/// The slugs that the fixtures use.
const CEDAR: &str = "cedar";
const ALDER: &str = "alder";

// A bad fixture slug does not compile.
const _: () = assert!(basin::ids::is_valid(CEDAR) && basin::ids::is_valid(ALDER));

fn slug(s: &str) -> StationSlug {
    // The const assertion above makes the fallback dead code; it keeps the
    // fixtures free of a panic.
    StationSlug::new(s).unwrap_or_else(|_| River::watershed().mouth().clone())
}

/// A station with a reading in each safety state.
#[must_use]
pub fn sample_station() -> StationView {
    StationView {
        slug: slug(CEDAR),
        name: "Cedar".into(),
        latitude: 51.507,
        longitude: -0.128,
        latest: Some(GaugeView {
            slug: slug(CEDAR),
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

/// The basin map with one dry station and the standby.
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
    map.standby = Some(StandbyView {
        health: StandbyHealth::Answering(8),
        serving: None,
    });
    map
}

fn row(id: &str, at: &str, stage_cm: u32, coverage: Option<Coverage>) -> CoverageRow {
    CoverageRow {
        id: id.into(),
        at: at.into(),
        stage_cm,
        coverage,
    }
}

/// Two stations after a takeover: cedar is served by the standby and lost
/// one pending reading; alder runs as usual.
#[must_use]
pub fn sample_coverage() -> Vec<StationCoverage> {
    vec![
        StationCoverage {
            slug: slug(CEDAR),
            served_by: Some("standby".into()),
            ready: true,
            rows: vec![
                row("b2-1", "12:00:09", 90, Some(Coverage::Pending)),
                row("b2-0", "12:00:07", 88, Some(Coverage::Covered)),
                row("b1-2", "12:00:03", 86, None),
                row("b1-1", "12:00:02", 85, Some(Coverage::Stale)),
                row("b1-0", "12:00:01", 84, Some(Coverage::Stale)),
            ],
            lost: 1,
            broken: 0,
        },
        StationCoverage {
            slug: slug(ALDER),
            served_by: None,
            ready: true,
            rows: vec![row("a1-0", "12:00:01", 40, Some(Coverage::Covered))],
            lost: 0,
            broken: 0,
        },
    ]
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

fn coverage(_: &dyn AssetUrls) -> Markup {
    coverage_panel(&sample_coverage())
}

fn coverage_mock(_: &MockRequest<'_>) -> Markup {
    coverage_panel(&sample_coverage())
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
        .fixture(Fixture::fragment("coverage-panel", "Coverage", coverage).group("Basin"))
        .mock(Method::Get, "/console/map", map_mock)
        .mock(Method::Post, "/console/stations/{slug}/kill", map_mock)
        .mock(Method::Post, "/console/stations/{slug}/freeze", map_mock)
        .mock(Method::Post, "/console/stations/{slug}/thaw", map_mock)
        .mock(Method::Post, "/console/stations/{slug}/restart", map_mock)
        .mock(Method::Post, "/console/stranger", map_mock)
        .mock(Method::Post, "/console/rain", map_mock)
        .mock(Method::Get, "/console/coverage", coverage_mock)
        .mock(Method::Post, "/console/flood", coverage_mock)
        .mock(
            Method::Post,
            "/console/stations/{slug}/takeover",
            coverage_mock,
        )
        .mock(
            Method::Post,
            "/console/stations/{slug}/giveback",
            coverage_mock,
        )
}
