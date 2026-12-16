//! The edge seed: the one reader account and the admin token come from a
//! file that only the owner can read.
#![allow(clippy::expect_used, reason = "tests")]

use std::os::unix::fs::PermissionsExt as _;

use watershed_confluence::edge::seed::{Account, AdminToken, SEED_READER, Seed, SeedError};

#[test]
fn the_first_start_makes_an_owner_only_seed_and_later_starts_read_it() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("run").join("edge-seed.json");
    let made = Seed::load_or_create(&path).expect("made");
    assert_eq!(made.reader, SEED_READER);
    assert!(made.password.len() >= 32 && made.admin_token.len() >= 32);
    assert_ne!(made.password, made.admin_token);
    let perms = std::fs::metadata(&path).expect("meta").permissions().mode();
    assert_eq!(perms & 0o777, 0o600);
    assert_eq!(Seed::load_or_create(&path).expect("read"), made);
}

#[test]
fn a_seed_with_an_empty_value_is_refused() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("edge-seed.json");
    std::fs::write(&path, r#"{"reader":"r","password":"","admin_token":"t"}"#).expect("write");
    assert!(matches!(
        Seed::load_or_create(&path),
        Err(SeedError::Empty("password"))
    ));
}

#[test]
fn the_seed_debug_text_has_no_secret() {
    let seed = Seed::generate().expect("seed");
    let text = format!("{seed:?}");
    assert!(!text.contains(&seed.password) && !text.contains(&seed.admin_token));
}

#[test]
fn the_account_takes_only_its_name_and_password() {
    let account = Account::new("hydrologist", "pw");
    assert!(account.check("hydrologist", "pw"));
    assert!(!account.check("hydrologist", "pW"));
    assert!(!account.check("hydrologist", ""));
    assert!(!account.check("someone", "pw"));
}

#[test]
fn the_admin_token_takes_only_itself() {
    let token = AdminToken::new("tok");
    assert!(token.check("tok"));
    assert!(!token.check("to"));
    assert!(!token.check("tok "));
    assert!(!token.check(""));
}
