//! Entries 12 and 13: the forms of `[iroh] relay`, and an env relay mode
//! that clears the relay URLs of the TOML.

use crate::support::TempDir;
use autumn_web::config::{AutumnConfig, ConfigError, IrohRelayMode, MockEnv};

fn load(toml: &str) -> Result<AutumnConfig, ConfigError> {
    let dir = TempDir::new("iroh-config");
    let path = dir.path().join("autumn.toml");
    std::fs::write(&path, toml).expect("write");
    AutumnConfig::load_from(&path)
}

fn urls(list: &[&str]) -> Vec<String> {
    list.iter().map(|u| (*u).to_owned()).collect()
}

#[test]
fn relay_takes_one_url() {
    let c = load("[iroh]\nrelay = \"https://r.example\"\n").expect("parses");
    assert_eq!(c.iroh.relay, IrohRelayMode::Custom);
    assert_eq!(c.iroh.relay_urls, urls(&["https://r.example"]));
}

#[test]
fn relay_takes_a_list() {
    let c =
        load("[iroh]\nrelay = [\"https://a.example\", \"https://b.example\"]\n").expect("parses");
    assert_eq!(c.iroh.relay, IrohRelayMode::Custom);
    assert_eq!(
        c.iroh.relay_urls,
        urls(&["https://a.example", "https://b.example"])
    );
    assert!(c.iroh.validate().is_ok());
}

#[test]
fn relay_takes_comma_separated_urls() {
    let c = load("[iroh]\nrelay = \"https://a.example,https://b.example\"\n").expect("parses");
    assert_eq!(c.iroh.relay, IrohRelayMode::Custom);
    assert_eq!(
        c.iroh.relay_urls,
        urls(&["https://a.example", "https://b.example"])
    );
}

#[test]
fn relay_modes_parse() {
    for (mode, want) in [
        ("disabled", IrohRelayMode::Disabled),
        ("n0", IrohRelayMode::N0),
    ] {
        let c = load(&format!("[iroh]\nrelay = \"{mode}\"\n")).expect(mode);
        assert_eq!(c.iroh.relay, want, "{mode}");
        assert!(c.iroh.relay_urls.is_empty());
    }
}

/// The default is no relay: nothing leaves the machine (R14).
#[test]
fn the_default_relay_is_disabled_and_lookup_is_static() {
    let c = load("").expect("empty file");
    assert_eq!(c.iroh.relay, IrohRelayMode::Disabled);
    assert_eq!(
        c.iroh.address_lookup,
        autumn_web::config::IrohAddressLookup::Static
    );
}

#[test]
fn a_list_and_relay_urls_together_are_an_error() {
    let err =
        load("[iroh]\nrelay = [\"https://a.example\"]\nrelay_urls = [\"https://b.example\"]\n")
            .expect_err("two places for the URLs");
    assert!(err.to_string().contains("relay_urls"), "{err}");
}

#[test]
fn a_list_that_mixes_a_mode_and_a_url_is_an_error() {
    let err = load("[iroh]\nrelay = [\"n0\", \"https://a.example\"]\n").expect_err("mixed");
    assert!(err.to_string().contains("relay"), "{err}");
}

/// Boundary: `custom` with no URL, and an `http://` relay without the opt-in.
#[test]
fn custom_needs_a_url_and_http_needs_the_opt_in() {
    let err = load("[iroh]\nrelay = \"custom\"\n").expect_err("no URL");
    assert!(err.to_string().contains("relay_urls"), "{err}");
    let err = load("[iroh]\nrelay = \"http://relay.local\"\n").expect_err("http");
    assert!(err.to_string().contains("https://"), "{err}");
    let ok =
        load("[iroh]\nrelay = \"http://relay.local\"\nallow_http_relay = true\n").expect("opt-in");
    assert_eq!(ok.iroh.relay_urls, urls(&["http://relay.local"]));
}

const CUSTOM: &str =
    "[iroh]\nrelay = \"custom\"\nrelay_urls = [\"https://a.example\", \"https://b.example\"]\n";

fn with_env_relay(value: &str) -> AutumnConfig {
    let mut c = load(CUSTOM).expect("custom TOML");
    c.apply_env_overrides_with_env(&MockEnv::new().with("AUTUMN_IROH__RELAY", value));
    c
}

/// Entry 13: `n0` from the env clears the TOML URLs, and boot validation
/// passes.
#[test]
fn an_env_mode_clears_the_toml_urls() {
    for (value, mode) in [
        ("n0", IrohRelayMode::N0),
        ("disabled", IrohRelayMode::Disabled),
    ] {
        let c = with_env_relay(value);
        assert_eq!(c.iroh.relay, mode, "{value}");
        assert!(
            c.iroh.relay_urls.is_empty(),
            "{value}: {:?}",
            c.iroh.relay_urls
        );
        assert!(c.validate().is_ok(), "{value}: {:?}", c.validate());
    }
}

/// Boundary: `custom` from the env keeps the TOML URLs; URLs from the env
/// replace them.
#[test]
fn env_custom_keeps_and_env_urls_replace() {
    let kept = with_env_relay("custom");
    assert_eq!(kept.iroh.relay, IrohRelayMode::Custom);
    assert_eq!(
        kept.iroh.relay_urls,
        urls(&["https://a.example", "https://b.example"])
    );
    let replaced = with_env_relay("https://c.example");
    assert_eq!(replaced.iroh.relay_urls, urls(&["https://c.example"]));
    assert!(replaced.validate().is_ok());
}

/// Finding: a relay value in the env that does not parse is skipped with a
/// warning on stderr. Boot goes on with the TOML relay.
#[test]
fn an_invalid_env_relay_is_ignored() {
    let c = with_env_relay("n0,https://a.example");
    assert_eq!(c.iroh.relay, IrohRelayMode::Custom);
    assert_eq!(
        c.iroh.relay_urls,
        urls(&["https://a.example", "https://b.example"])
    );
    assert!(c.validate().is_ok());
}

fn cluster_on_iroh(env: MockEnv) -> AutumnConfig {
    let mut c = load("").expect("defaults");
    let env = env
        .with("AUTUMN_IROH__ENABLED", "true")
        .with("AUTUMN_CLUSTER__ENABLED", "true")
        .with("AUTUMN_CLUSTER__TRANSPORT", "iroh")
        .with("AUTUMN_CLUSTER__SECRET", crate::support::SECRET);
    c.apply_env_overrides_with_env(&env);
    c
}

/// Finding: `AUTUMN_CLUSTER__SEED_PEERS=""` is a list with one blank seed,
/// so a cluster on iroh fails validation. `AUTUMN_IROH__ALLOWED_PEERS`
/// drops blank entries instead.
#[test]
fn an_empty_env_seed_list_is_one_blank_seed() {
    let c = cluster_on_iroh(MockEnv::new().with("AUTUMN_CLUSTER__SEED_PEERS", ""));
    assert_eq!(c.cluster.seed_peers, vec![String::new()]);
    let err = c.validate().expect_err("a blank seed");
    assert!(err.to_string().contains("seed_peers[0]"), "{err}");
    let peers = cluster_on_iroh(MockEnv::new().with("AUTUMN_IROH__ALLOWED_PEERS", ""));
    assert!(peers.iroh.allowed_peers.is_empty());
}

/// Boundary: with the variable unset, there are no seeds and the config
/// is valid.
#[test]
fn no_env_seed_list_is_no_seeds() {
    let c = cluster_on_iroh(MockEnv::new());
    assert!(c.cluster.seed_peers.is_empty());
    assert!(c.validate().is_ok(), "{:?}", c.validate());
}
