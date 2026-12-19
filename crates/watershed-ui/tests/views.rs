//! View model and markup tests.
#![allow(clippy::expect_used, reason = "test helpers")]

use autumn_ui::Unhashed;
use basin::lifecycle::StationState;
use proptest::prelude::*;
use watershed_ui::fixtures::{sample_map, sample_station};
use watershed_ui::{
    GaugeView, Safety, StandbyView, StationView, console_page, gauge_card, river_map, station_page,
};

#[test]
fn station_view_round_trips_as_json() {
    let v = sample_station();
    let json = v.to_json();
    assert_eq!(StationView::parse(&json), Some(v));
}

#[test]
fn station_view_parse_refuses_bad_json() {
    assert_eq!(StationView::parse("{"), None);
    assert_eq!(StationView::parse(r#"{"slug":"Bad Slug"}"#), None);
}

#[test]
fn station_page_renders_the_station() {
    let v = sample_station();
    let html = station_page(Some(&v), &Unhashed).into_string();
    assert!(html.contains("Cedar"));
    assert!(html.contains("<h1"));
    assert!(html.contains(&format!(
        "{} cm",
        v.latest.as_ref().expect("latest").stage_cm
    )));
}

#[test]
fn station_page_states_the_empty_state_on_a_miss() {
    let html = station_page(None, &Unhashed).into_string();
    assert!(html.contains("No reading is published for this station yet."));
}

#[test]
fn gauge_card_shows_state_and_safety_in_words() {
    let g = GaugeView {
        state: StationState::Dry,
        safety: Safety::Gone,
        since: Some("12:00:03".into()),
        ..sample_station().latest.expect("latest")
    };
    let html = gauge_card(&g).into_string();
    assert!(html.contains("dry since 12:00:03"));
    assert!(html.contains("reading-gone"));
    assert!(html.contains("lost in a rewind"));
}

#[test]
fn river_map_has_six_stations_and_the_total() {
    let html = river_map(&sample_map()).into_string();
    assert_eq!(html.matches("<circle").count(), 6);
    assert!(html.contains("Basin total"));
    assert!(html.contains("role=\"img\""));
}

#[test]
fn the_console_has_a_restart_for_each_station() {
    // A viewer who kills a station can bring it back from the console.
    let map = sample_map();
    let html = console_page(&map).into_string();
    for s in &map.stations {
        assert!(html.contains(&format!(
            r#"hx-post="/console/stations/{}/restart""#,
            s.slug
        )));
        assert!(html.contains(&format!("Restart {}", s.slug)));
    }
}

#[test]
fn river_map_shows_the_standby_in_words() {
    // R1: the console shows six stations and one standby.
    let mut map = sample_map();
    let html = river_map(&map).into_string();
    assert!(html.contains(r#"<p id="standby" class="state-flowing">"#));
    assert!(html.contains("Standby: standing by; sees 8 members"));

    map.standby = Some(StandbyView {
        health: watershed_ui::StandbyHealth::Answering(8),
        serving: Some(basin::ids::StationSlug::new("cedar").expect("slug")),
    });
    let html = river_map(&map).into_string();
    assert!(html.contains("Standby: serves cedar; sees 8 members"));
    assert!(html.contains("state-restoring"));

    map.standby = Some(StandbyView {
        health: watershed_ui::StandbyHealth::Unreachable,
        serving: None,
    });
    assert!(
        river_map(&map)
            .into_string()
            .contains("Standby: not answering")
    );

    map.standby = None;
    assert!(!river_map(&map).into_string().contains("standby"));
}

#[test]
fn json_ld_describes_a_place() {
    let v = sample_station();
    let ld = watershed_ui::json_ld::value(&v);
    assert_eq!(ld["@context"], "https://schema.org");
    assert_eq!(ld["@type"], "Place");
    assert_eq!(ld["name"], v.name);
    assert_eq!(ld["geo"]["@type"], "GeoCoordinates");
    assert!(ld["geo"]["latitude"].is_number());
}

#[test]
fn json_ld_script_escapes_closing_tags() {
    let mut v = sample_station();
    v.name = "</script><b>x".into();
    let html = watershed_ui::json_ld::script(&v).into_string();
    assert!(!html.contains("</script><b>"));
    assert!(html.starts_with("<script type=\"application/ld+json\">"));
}

proptest! {
    /// Any name renders without breaking out of its element.
    #[test]
    fn names_are_escaped(name in ".{0,40}") {
        let mut v = sample_station();
        v.name = name;
        let html = station_page(Some(&v), &Unhashed).into_string();
        prop_assert!(!html.contains("<script>"));
    }
}
