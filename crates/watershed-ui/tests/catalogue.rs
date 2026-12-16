//! Act 1 checks: every fixture passes `autumn_ui::check`, and the check sees
//! the deliberate failure.
#![allow(clippy::expect_used, clippy::panic, reason = "test helpers")]

#[path = "fixtures/seeded.rs"]
mod seeded;
mod support;

use autumn_ui::check::{self, Problem, Source};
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

/// Entry 49: `check::catalogue` reads the files from the static dir, as the
/// preview serves them.
#[test]
fn the_catalogue_passes_the_check_with_the_static_dir() {
    if let Err(problems) = check::catalogue(&catalogue(), support::static_dir()) {
        panic!("{}", check::report(&problems));
    }
}

/// The static dir holds the tokens that `asset` serves, byte for byte.
#[test]
fn the_static_tokens_file_matches_the_served_tokens() {
    let path = support::static_dir().join("css/autumn-tokens.css");
    let on_disk = std::fs::read(&path).expect("tokens file");
    assert_eq!(
        Some(on_disk.as_slice()),
        asset(watershed_ui::TOKENS_CSS_PATH)
    );
    let css = support::static_dir().join("css/watershed.css");
    assert_eq!(
        Some(std::fs::read(css).expect("css").as_slice()),
        asset(watershed_ui::WATERSHED_CSS_PATH)
    );
}

fn seeded_problems(id: &'static str, render: fn(&dyn AssetUrls) -> maud::Markup) -> Vec<Problem> {
    check::catalogue(&seeded::with(id, render), support::static_dir()).expect_err("seeded fault")
}

/// The Act 1 failure through `check::catalogue`: one problem, on the seeded
/// fixture only.
#[test]
fn the_seeded_undrawn_gauge_is_the_only_problem() {
    let problems = seeded_problems("gauge-undrawn", seeded::undrawn_gauge);
    assert_eq!(
        problems,
        vec![Problem::UnstyledClass(
            Source::Fixture("gauge-undrawn".into()),
            seeded::UNDRAWN_CLASS.into()
        )],
        "{}",
        check::report(&problems)
    );
}

#[test]
fn an_inline_style_fails_the_check() {
    let problems = seeded_problems("styled-reading", seeded::styled_reading);
    assert!(
        problems.contains(&Problem::InlineStyle(Source::Fixture(
            "styled-reading".into()
        ))),
        "{}",
        check::report(&problems)
    );
}

#[test]
fn an_unanswered_control_fails_the_check() {
    let problems = seeded_problems("drain-control", seeded::unanswered_control);
    assert!(
        problems.iter().any(|p| matches!(
            p,
            Problem::Unanswered(Source::Fixture(id), _, url) if id == "drain-control" && url == "/console/drain"
        )),
        "{}",
        check::report(&problems)
    );
}

#[test]
fn a_missing_static_file_fails_the_check() {
    let problems = seeded_problems("missing-sheet", seeded::missing_sheet);
    assert!(
        problems.iter().any(|p| matches!(
            p,
            Problem::MissingFile(_, url) if url == "/static/css/missing.css"
        )),
        "{}",
        check::report(&problems)
    );
}

/// Boundary: with an empty static dir, the linked Watershed sheets are
/// missing files.
#[test]
fn an_empty_static_dir_gives_missing_files() {
    let empty = std::env::temp_dir().join(format!("ws-ui-empty-{}", std::process::id()));
    std::fs::create_dir_all(&empty).expect("dir");
    let problems = check::catalogue(&catalogue(), &empty).expect_err("no sheets");
    for path in [
        watershed_ui::TOKENS_CSS_PATH,
        watershed_ui::WATERSHED_CSS_PATH,
    ] {
        assert!(
            problems
                .iter()
                .any(|p| matches!(p, Problem::MissingFile(_, url) if url == path)),
            "{path}: {}",
            check::report(&problems)
        );
    }
}

/// Entry 46: the shell's stylesheets, read back from the catalogue and the
/// document.
#[test]
fn the_shell_lists_its_stylesheets() {
    let want = vec![
        watershed_ui::TOKENS_CSS_PATH,
        watershed_ui::WATERSHED_CSS_PATH,
    ];
    assert_eq!(catalogue().shell_stylesheets(), want);
    assert_eq!(shell("t", html! {}).stylesheets(), want.as_slice());
    let page = watershed_ui::components::station_document(None, false);
    assert_eq!(page.stylesheets(), want.as_slice());
}

/// Boundary: a catalogue with no shell links no stylesheet.
#[test]
fn a_catalogue_with_no_shell_has_no_stylesheets() {
    assert!(Catalogue::new().shell_stylesheets().is_empty());
}
