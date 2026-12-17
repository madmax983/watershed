//! Tests for station slugs.
use basin::ids::{SlugError, StationSlug};

#[test]
fn accepts_a_plain_slug() {
    let slug = StationSlug::new("alder").expect("valid");
    assert_eq!(slug.as_str(), "alder");
    assert_eq!(slug.to_string(), "alder");
}

#[test]
fn accepts_digits_and_inner_hyphens() {
    assert!(StationSlug::new("mill-race-2").is_ok());
}

#[test]
fn refuses_empty_long_and_bad_characters() {
    assert_eq!(StationSlug::new(""), Err(SlugError::Length(0)));
    assert_eq!(StationSlug::new("a".repeat(33)), Err(SlugError::Length(33)));
    assert!(StationSlug::new("a".repeat(32)).is_ok());
    assert_eq!(StationSlug::new("Alder"), Err(SlugError::Character('A')));
    assert_eq!(StationSlug::new("al der"), Err(SlugError::Character(' ')));
    assert_eq!(StationSlug::new("2alder"), Err(SlugError::Start));
    assert_eq!(StationSlug::new("-alder"), Err(SlugError::Start));
    assert_eq!(StationSlug::new("alder-"), Err(SlugError::Hyphen));
    assert_eq!(StationSlug::new("al--der"), Err(SlugError::Hyphen));
}

#[test]
fn serde_round_trip_validates() {
    let slug = StationSlug::new("cedar").expect("valid");
    let json = serde_json::to_string(&slug).expect("serialize");
    assert_eq!(json, "\"cedar\"");
    let back: StationSlug = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, slug);
    assert!(serde_json::from_str::<StationSlug>("\"Bad Slug\"").is_err());
}

/// The const check that guards the fixed slugs agrees with `new`.
#[test]
fn the_const_check_agrees_with_new_on_the_fixed_cases() {
    for s in [
        "",
        "alder",
        "mill-race-2",
        "Alder",
        "al der",
        "2alder",
        "-alder",
        "alder-",
        "al--der",
        "é",
        "a",
    ] {
        assert_eq!(
            basin::ids::is_valid(s),
            StationSlug::new(s).is_ok(),
            "{s:?}"
        );
    }
    assert!(basin::ids::is_valid(&"a".repeat(32)));
    assert!(!basin::ids::is_valid(&"a".repeat(33)));
}

proptest::proptest! {
    /// The const check and `new` accept the same slugs.
    #[test]
    fn the_const_check_agrees_with_new(s in "[a-z0-9A-Z -]{0,34}") {
        proptest::prop_assert_eq!(basin::ids::is_valid(&s), StationSlug::new(s).is_ok());
    }
}
