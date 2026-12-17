//! Station settings: happy path and each refusal.

#![allow(clippy::expect_used, reason = "test helpers")]

use std::collections::BTreeMap;

use watershed_station::core::Role;
use watershed_station::settings::{Settings, SettingsError};

fn read(pairs: &[(&str, &str)]) -> Result<Settings, SettingsError> {
    let map: BTreeMap<String, String> = pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    Settings::from_vars(|k| map.get(k).cloned())
}

#[test]
fn a_station_with_a_downstream() {
    let s = read(&[
        ("WATERSHED_SLUG", "alder"),
        ("WATERSHED_DOWNSTREAM", "iroh://abc@127.0.0.1:1"),
    ])
    .expect("valid");
    assert_eq!(
        s.role.slug().map(basin::ids::StationSlug::as_str),
        Some("alder")
    );
    assert_eq!(s.downstream.as_deref(), Some("iroh://abc@127.0.0.1:1"));
}

#[test]
fn the_mouth_has_no_downstream() {
    let s = read(&[("WATERSHED_SLUG", "fen"), ("WATERSHED_DOWNSTREAM", "")]).expect("valid");
    assert_eq!(s.downstream, None);
}

#[test]
fn standby_and_stranger_need_no_slug() {
    assert_eq!(
        read(&[("WATERSHED_ROLE", "standby")]).expect("ok").role,
        Role::Standby
    );
    assert_eq!(
        read(&[("WATERSHED_ROLE", "stranger")]).expect("ok").role,
        Role::Stranger
    );
}

#[test]
fn refusals() {
    assert_eq!(read(&[]), Err(SettingsError::NoSlug));
    assert_eq!(
        read(&[("WATERSHED_ROLE", "mayor")]),
        Err(SettingsError::Role("mayor".into()))
    );
    assert!(matches!(
        read(&[("WATERSHED_SLUG", "Alder")]),
        Err(SettingsError::Slug(_))
    ));
    assert_eq!(
        read(&[
            ("WATERSHED_SLUG", "alder"),
            ("WATERSHED_DOWNSTREAM", "http://x")
        ]),
        Err(SettingsError::Downstream("http://x".into()))
    );
    assert_eq!(
        read(&[("WATERSHED_SLUG", "alder"), ("WATERSHED_PARENT_PID", "x")]),
        Err(SettingsError::Parent("x".into()))
    );
    assert_eq!(
        read(&[("WATERSHED_SLUG", "alder"), ("WATERSHED_PARENT_PID", "42")]).map(|s| s.parent),
        Ok(Some(42))
    );
}

#[test]
fn the_hydro_root_is_read_when_set() {
    let s = read(&[
        ("WATERSHED_SLUG", "alder"),
        ("WATERSHED_HYDRO_ROOT", "/data/hydro"),
    ])
    .expect("valid");
    assert_eq!(s.hydro_root, Some(std::path::PathBuf::from("/data/hydro")));
    let s = read(&[("WATERSHED_SLUG", "alder"), ("WATERSHED_HYDRO_ROOT", "")]).expect("valid");
    assert_eq!(s.hydro_root, None, "empty means the default");
}

#[test]
fn a_relative_hydro_root_is_refused() {
    assert_eq!(
        read(&[
            ("WATERSHED_SLUG", "alder"),
            ("WATERSHED_HYDRO_ROOT", "data/hydro")
        ]),
        Err(SettingsError::HydroRoot("data/hydro".into()))
    );
}

#[test]
fn the_confluence_id_is_read_when_set() {
    let s = read(&[("WATERSHED_SLUG", "alder"), ("WATERSHED_CONFLUENCE", "abc")]).expect("valid");
    assert_eq!(s.confluence.as_deref(), Some("abc"));
    let s = read(&[("WATERSHED_SLUG", "alder"), ("WATERSHED_CONFLUENCE", "")]).expect("valid");
    assert_eq!(s.confluence, None, "empty means no peer may rewire");
}
