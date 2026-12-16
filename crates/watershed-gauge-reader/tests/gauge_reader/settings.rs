//! The settings of the gauge reader: the public URL and the two lists.

use watershed_gauge_reader::access::{AccessError, CallerId};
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

#[test]
fn the_lists_hold_names_and_secrets() {
    let s = Settings::new("http://localhost")
        .and_then(|s| s.with_callers(" ada = ada-caller-token-0001 , bot=bot-caller-token-0002,"))
        .and_then(|s| s.with_hydrologists("grace=grace-desk-key-0003"))
        .expect("valid");
    let callers: Vec<_> = s.callers.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(callers, ["ada", "bot"]);
    assert_eq!(s.callers[0].1.expose(), "ada-caller-token-0001");
    assert_eq!(s.hydrologists[0].0.as_str(), "grace");
    let empty = Settings::new("http://localhost")
        .and_then(|s| s.with_callers(""))
        .expect("valid");
    assert!(
        empty.callers.is_empty(),
        "no callers: every call is refused"
    );
}

#[test]
fn a_bad_list_is_refused_and_the_error_shows_no_secret() {
    let base = || Settings::new("http://localhost").expect("valid");
    for (text, want) in [
        ("ada", AccessError::Entry(1)),
        ("Ada=ada-caller-token-0001", AccessError::Name("Ada".into())),
        ("=ada-caller-token-0001", AccessError::Name(String::new())),
        ("ada=short", AccessError::ShortSecret("ada".into())),
        (
            "ada=ada-caller-token-0001,ada=ada-caller-token-0002",
            AccessError::Duplicate("ada".into()),
        ),
        (
            "ada=ada-caller-token-0001,bob=ada-caller-token-0001",
            AccessError::Duplicate("bob".into()),
        ),
    ] {
        let err = base().with_callers(text).expect_err(text);
        assert_eq!(err, SettingsError::Callers(want), "{text:?}");
        assert!(!err.to_string().contains("token-000"), "{err}");
    }
}

#[test]
fn a_caller_token_that_is_also_a_desk_key_is_refused() {
    let err = Settings::new("http://localhost")
        .and_then(|s| s.with_hydrologists("grace=shared-secret-00001"))
        .and_then(|s| s.with_callers("ada=shared-secret-00001"))
        .expect_err("shared");
    assert_eq!(
        err,
        SettingsError::SharedSecret(CallerId::new("ada").expect("id"))
    );
}

#[test]
fn debug_does_not_show_a_secret() {
    let s = Settings::new("http://localhost")
        .and_then(|s| s.with_callers("ada=ada-caller-token-0001"))
        .expect("valid");
    let text = format!("{s:?}");
    assert!(!text.contains("ada-caller-token-0001"), "{text}");
}
