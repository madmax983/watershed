//! The public URL setting of the gauge reader.

use watershed_gauge_reader::settings::{Settings, SettingsError};

#[test]
fn an_http_origin_is_kept_without_a_trailing_slash() {
    let s = Settings::new("http://127.0.0.1:7000/").expect("valid");
    assert_eq!(s.public_url, "http://127.0.0.1:7000");
    let s = Settings::new("https://gauges.example").expect("valid");
    assert_eq!(s.public_url, "https://gauges.example");
}

#[test]
fn a_url_with_no_host_or_another_scheme_is_refused() {
    for bad in [
        "",
        "http://",
        "https:///",
        "ftp://gauges.example",
        "gauges.example",
    ] {
        assert_eq!(
            Settings::new(bad),
            Err(SettingsError::PublicUrl(bad.to_owned())),
            "{bad:?}"
        );
    }
}
