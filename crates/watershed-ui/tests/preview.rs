//! Entries 50 and 54: the fixture preview, in process and as a binary.
#![allow(clippy::expect_used, reason = "tests")]

mod support;

use std::io::ErrorKind;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use autumn_ui::fixture::{Catalogue, Fixture};
use autumn_ui::preview::{self, DEFAULT_CSP, FIXTURE_PREFIX, Preview, Request};
use autumn_ui::{AssetUrls, scripts};
use maud::{Markup, html};
use support::{eventually, free_port, get, request, static_dir};
use watershed_ui::{TOKENS_CSS_PATH, WATERSHED_CSS, catalogue};

fn preview() -> Preview {
    Preview::new(catalogue()).static_dir(static_dir())
}

fn handle(method: &str, target: &str) -> preview::Response {
    preview().handle(&Request::new(method, target))
}

fn body(response: &preview::Response) -> String {
    String::from_utf8_lossy(&response.body).into_owned()
}

#[test]
fn the_index_lists_every_fixture() {
    let index = handle("GET", "/");
    assert_eq!(index.status, 200);
    for fixture in catalogue().fixtures() {
        assert!(
            body(&index).contains(&format!("{FIXTURE_PREFIX}{}", fixture.id)),
            "{} is not listed",
            fixture.id
        );
    }
}

#[test]
fn each_fixture_is_a_whole_page_in_the_shell() {
    for fixture in catalogue().fixtures() {
        let page = handle("GET", &format!("{FIXTURE_PREFIX}{}", fixture.id));
        assert_eq!(page.status, 200, "{}", fixture.id);
        let html = body(&page);
        assert!(html.contains("<html"), "{}", fixture.id);
        assert!(html.contains(TOKENS_CSS_PATH), "{}", fixture.id);
        assert!(
            html.contains(scripts::LIVE_RELOAD_SCRIPT_PATH),
            "{}",
            fixture.id
        );
    }
}

#[test]
fn an_unknown_fixture_is_404() {
    assert_eq!(
        handle("GET", &format!("{FIXTURE_PREFIX}no-such")).status,
        404
    );
}

#[test]
fn the_static_dir_and_the_framework_files_are_served() {
    let css = handle("GET", "/static/css/watershed.css");
    assert_eq!(css.status, 200);
    assert_eq!(css.body, WATERSHED_CSS.as_bytes());
    let htmx = handle("GET", scripts::HTMX_JS_PATH);
    assert_eq!(htmx.status, 200);
    assert_eq!(htmx.body, scripts::HTMX_JS);
    assert_eq!(handle("GET", "/static/css/nothing.css").status, 404);
    assert_eq!(handle("GET", "/static/../Cargo.toml").status, 404);
}

#[test]
fn a_mock_route_answers_the_console_controls() {
    let map = handle("GET", "/console/map");
    assert_eq!(map.status, 200);
    assert!(body(&map).contains("river-map"), "{}", body(&map));
    let kill = handle("POST", "/console/stations/cedar/kill");
    assert_eq!(kill.status, 200);
    assert_eq!(handle("POST", "/console/flood").status, 200);
    assert_eq!(handle("POST", "/console/drain").status, 404);
}

#[test]
fn every_answer_carries_the_default_policy() {
    let index = handle("GET", "/");
    let csp = index
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-security-policy"))
        .map(|(_, v)| v.as_str());
    assert_eq!(csp, Some(DEFAULT_CSP));
    let none = Preview::new(catalogue())
        .csp("")
        .handle(&Request::new("GET", "/"));
    assert!(
        !none
            .headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("content-security-policy"))
    );
}

#[test]
fn the_live_reload_poll_answers() {
    let poll = handle("GET", scripts::LIVE_RELOAD_PATH);
    assert_eq!(poll.status, 200);
    assert!(body(&poll).contains("\"version\""), "{}", body(&poll));
}

#[test]
fn the_preview_check_agrees_with_the_catalogue_check() {
    assert!(preview().check().is_ok());
    assert!(Preview::new(catalogue()).check().is_err(), "no static dir");
}

#[test]
fn a_bound_preview_serves_over_tcp() {
    let server = preview().bind("127.0.0.1:0").expect("bind");
    let addr = server.local_addr().expect("addr").to_string();
    std::thread::spawn(move || server.run());
    let index = get(&addr, "/");
    assert_eq!(index.status, 200);
    assert!(index.text().contains("station-page"));
    let mock = request(&addr, "POST", "/console/rain", "");
    assert_eq!(mock.status, 200);
}

fn dup(_: &dyn AssetUrls) -> Markup {
    html! { p { "twice" } }
}

/// Entry 54: `preview::run` refuses an invalid catalogue before it binds.
#[test]
fn run_refuses_an_invalid_catalogue() {
    let twice = Catalogue::new()
        .fixture(Fixture::fragment("gauge", "Gauge", dup))
        .fixture(Fixture::fragment("gauge", "Gauge again", dup));
    let err = preview::run(twice).expect_err("duplicate fixture");
    assert_eq!(err.kind(), ErrorKind::InvalidInput);
    assert!(err.to_string().contains("gauge"), "{err}");
    let bad_id = Catalogue::new().fixture(Fixture::fragment("Bad Id", "Bad", dup));
    let err = preview::run(bad_id).expect_err("bad id");
    assert_eq!(err.kind(), ErrorKind::InvalidInput);
}

/// The preview binary, killed on drop.
struct PreviewBin(Child);

impl Drop for PreviewBin {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start_bin(vars: &[(&str, String)]) -> PreviewBin {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_watershed-ui-preview"));
    for key in [
        preview::ADDR_ENV,
        preview::STATIC_DIR_ENV,
        preview::CSP_ENV,
        preview::PLUGIN_ASSETS_ENV,
        preview::RELOAD_STATE_ENV,
    ] {
        cmd.env_remove(key);
    }
    let child = cmd
        .envs(vars.iter().map(|(k, v)| (*k, v.as_str())))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start the preview binary");
    PreviewBin(child)
}

/// Entry 54: the one-line binary reads its address and static dir from the
/// environment, as `autumn dev --ui` sets them.
#[test]
fn the_binary_serves_on_the_address_from_the_env() {
    let addr = format!("127.0.0.1:{}", free_port());
    let _bin = start_bin(&[
        (preview::ADDR_ENV, addr.clone()),
        (preview::STATIC_DIR_ENV, static_dir().display().to_string()),
        (preview::CSP_ENV, "default-src 'self'".to_owned()),
    ]);
    eventually("the preview binary", Duration::from_secs(30), || {
        get(&addr, "/").status == 200
    });
    let tokens = get(&addr, TOKENS_CSS_PATH);
    assert_eq!(tokens.status, 200);
    assert_eq!(
        tokens.header("content-security-policy").as_deref(),
        Some("default-src 'self'")
    );
}

/// Boundary: with no static dir in the env, the app's files are not found.
#[test]
fn the_binary_without_a_static_dir_has_no_app_files() {
    let addr = format!("127.0.0.1:{}", free_port());
    let _bin = start_bin(&[(preview::ADDR_ENV, addr.clone())]);
    eventually("the preview binary", Duration::from_secs(30), || {
        get(&addr, "/").status == 200
    });
    assert_eq!(get(&addr, TOKENS_CSS_PATH).status, 404);
    assert_eq!(get(&addr, scripts::HTMX_JS_PATH).status, 200);
}
