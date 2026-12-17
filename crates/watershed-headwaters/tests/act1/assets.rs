//! Entries 45 and 51: the app serves the framework scripts with the bytes
//! that `autumn_ui::scripts` holds, and `Fingerprinted` hashes them.

use autumn_ui::AssetUrls as _;
use autumn_ui::scripts;
use autumn_web::assets::Fingerprinted;
use autumn_web::test::TestApp;
use watershed_headwaters::pages;

#[tokio::test]
async fn the_served_scripts_are_the_autumn_ui_bytes() {
    let client = TestApp::new().routes(pages::routes()).build();
    for (path, bytes) in [
        (scripts::HTMX_JS_PATH, scripts::HTMX_JS),
        (scripts::HTMX_SSE_JS_PATH, scripts::HTMX_SSE_JS),
        (scripts::IDIOMORPH_JS_PATH, scripts::IDIOMORPH_JS),
        (scripts::HTMX_CSRF_JS_PATH, scripts::HTMX_CSRF_JS.as_bytes()),
        (scripts::THEME_JS_PATH, scripts::THEME_JS.as_bytes()),
        (scripts::CSRF_JS_PATH, scripts::CSRF_JS.as_bytes()),
    ] {
        let res = client.get(path).send().await;
        res.assert_ok();
        assert_eq!(res.body, bytes, "{path}");
    }
}

#[tokio::test]
async fn the_watershed_sheets_are_served_from_static() {
    let client = TestApp::new().routes(pages::routes()).build();
    for path in [
        watershed_ui::TOKENS_CSS_PATH,
        watershed_ui::WATERSHED_CSS_PATH,
    ] {
        let res = client.get(path).send().await;
        res.assert_ok();
        assert_eq!(
            Some(res.body.as_slice()),
            watershed_ui::asset(path),
            "{path}"
        );
    }
}

#[tokio::test]
async fn a_fingerprinted_script_url_serves_the_same_bytes() {
    let hashed = Fingerprinted.url(scripts::HTMX_JS_PATH);
    assert_ne!(hashed, scripts::HTMX_JS_PATH);
    assert!(hashed.starts_with("/static/js/htmx."), "{hashed}");
    let client = TestApp::new().routes(pages::routes()).build();
    let res = client.get(&hashed).send().await;
    res.assert_ok();
    assert_eq!(res.body, scripts::HTMX_JS);
    assert_eq!(
        res.header("cache-control"),
        Some("public, max-age=31536000, immutable")
    );
}

/// Boundary: a path outside `/static/` comes back as it is.
#[test]
fn a_path_outside_static_is_not_hashed() {
    assert_eq!(Fingerprinted.url("/_stories"), "/_stories");
    assert_eq!(Fingerprinted.url("/s/cedar"), "/s/cedar");
}

/// Finding: in a debug build an app file has no manifest, so its URL is
/// the bare path.
#[cfg(debug_assertions)]
#[test]
fn an_app_file_is_not_hashed_in_a_debug_build() {
    assert_eq!(
        Fingerprinted.url(watershed_ui::WATERSHED_CSS_PATH),
        watershed_ui::WATERSHED_CSS_PATH
    );
}
