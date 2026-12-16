//! Act 1 checks: every fixture passes `autumn_ui::check`, and the check sees
//! the deliberate failure.
#![allow(clippy::expect_used, reason = "test helpers")]

use autumn_ui::check::{self, Problem};
use autumn_ui::fixture::{Catalogue, Fixture};
use autumn_ui::{AssetUrls, Unhashed};
use maud::html;
use watershed_ui::{asset, catalogue, shell};

fn fetch(path: &str) -> Option<Vec<u8>> {
    asset(path).map(<[u8]>::to_vec)
}

#[test]
fn every_fixture_passes_the_catalogue_check() {
    if let Err(problems) = check::catalogue_with(&catalogue(), &fetch) {
        panic!("{}", check::report(&problems));
    }
}

#[test]
fn the_catalogue_has_the_four_components() {
    let c = catalogue();
    assert!(c.validate().is_ok());
    for id in [
        "gauge-card",
        "station-page",
        "station-page-empty",
        "river-map",
        "console-shell",
    ] {
        assert!(c.find(id).is_some(), "fixture {id} is missing");
    }
}

/// The failure that Act 1 shows: a class with no rule in a linked stylesheet.
#[test]
fn an_unstyled_class_fails_the_check() {
    fn broken(_: &dyn AssetUrls) -> maud::Markup {
        html! { p class="no-such-rule" { "dry" } }
    }
    let c = Catalogue::new()
        .shell(shell)
        .fixture(Fixture::fragment("broken", "Broken", broken));
    let problems = check::catalogue_with(&c, &fetch).expect_err("must fail");
    assert!(
        problems
            .iter()
            .any(|p| matches!(p, Problem::UnstyledClass(_, class) if class == "no-such-rule")),
        "{}",
        check::report(&problems)
    );
}

/// Finding F-1: a JSON-LD block counts as an inline script.
#[test]
fn finding_json_ld_block_fails_the_check() {
    fn with_ld(_: &dyn AssetUrls) -> maud::Markup {
        watershed_ui::json_ld::script(&watershed_ui::fixtures::sample_station())
    }
    let c = Catalogue::new().shell(shell).fixture(Fixture::fragment(
        "with-ld",
        "With JSON-LD",
        with_ld,
    ));
    let problems = check::catalogue_with(&c, &fetch).expect_err("pinned finding F-1");
    assert!(
        problems
            .iter()
            .any(|p| matches!(p, Problem::InlineScript(_)))
    );
}

#[test]
fn every_linked_asset_is_served() {
    let html = shell("t", html! {}).render(&Unhashed).into_string();
    for path in ["/static/css/autumn-tokens.css", "/static/css/watershed.css"] {
        assert!(html.contains(path), "{path} not linked");
        assert!(asset(path).is_some(), "{path} not served");
    }
    assert!(asset("/static/nothing.css").is_none());
}
