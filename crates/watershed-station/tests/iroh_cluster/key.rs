//! Entry 15: one endpoint per process, dialed by key; the key file is
//! owner-only.

use std::os::unix::fs::PermissionsExt as _;

use crate::support::TempDir;
use autumn_web::config::IrohConfig;
use autumn_web::iroh::{
    IrohError, IrohNode, load_or_create_secret_key, load_or_create_secret_key_with,
};

fn mode(path: &std::path::Path) -> u32 {
    std::fs::metadata(path)
        .expect("metadata")
        .permissions()
        .mode()
        & 0o777
}

#[test]
fn a_new_key_is_owner_only_in_an_owner_only_dir() {
    let dir = TempDir::new("iroh-key");
    let path = dir.path().join("iroh").join("secret.key");
    let key = load_or_create_secret_key(&path).expect("new key");
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(path.parent().expect("dir")), 0o700);
    let text = std::fs::read_to_string(&path).expect("read");
    assert_eq!(text.trim_end().len(), 64);
    assert!(text.trim_end().chars().all(|c| c.is_ascii_hexdigit()));
    let again = load_or_create_secret_key(&path).expect("same key");
    assert_eq!(key.public(), again.public(), "the identity is stable");
    assert_eq!(key.public().to_string().len(), 64);
}

#[test]
fn a_readable_key_is_refused_with_key_mode() {
    let dir = TempDir::new("iroh-key");
    let path = dir.path().join("secret.key");
    let key = load_or_create_secret_key(&path).expect("new key");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    match load_or_create_secret_key(&path) {
        Err(IrohError::KeyMode { mode, .. }) => assert_eq!(mode, 0o644),
        other => panic!("want KeyMode, got {other:?}"),
    }
    let opted = load_or_create_secret_key_with(&path, true).expect("opt-in");
    assert_eq!(opted.public(), key.public());
}

/// Boundary: group-only read is refused too; 32 raw bytes are a key;
/// other bytes are not.
#[test]
fn group_read_raw_bytes_and_junk() {
    let dir = TempDir::new("iroh-key");
    let raw = dir.path().join("raw.key");
    std::fs::write(&raw, [7_u8; 32]).expect("write");
    std::fs::set_permissions(&raw, std::fs::Permissions::from_mode(0o600)).expect("chmod");
    assert!(load_or_create_secret_key(&raw).is_ok());
    std::fs::set_permissions(&raw, std::fs::Permissions::from_mode(0o640)).expect("chmod");
    assert!(matches!(
        load_or_create_secret_key(&raw),
        Err(IrohError::KeyMode { mode: 0o640, .. })
    ));
    let junk = dir.path().join("junk.key");
    std::fs::write(&junk, "not a key").expect("write");
    std::fs::set_permissions(&junk, std::fs::Permissions::from_mode(0o600)).expect("chmod");
    assert!(matches!(
        load_or_create_secret_key(&junk),
        Err(IrohError::KeyLength { .. })
    ));
}

/// The endpoint's id is the key's public half, and it dials on loopback.
#[tokio::test]
async fn the_endpoint_id_is_the_key() {
    let dir = TempDir::new("iroh-key");
    let path = dir.path().join("node.key");
    let id = crate::support::key_id(&path);
    let config = IrohConfig {
        enabled: true,
        secret_key_path: path,
        bind_addr: "127.0.0.1:0".to_owned(),
        ..IrohConfig::default()
    };
    let node = IrohNode::bind(&config).await.expect("bind");
    assert_eq!(node.id().to_string(), id);
    assert!(
        node.dial_addr().starts_with(&format!("{id}@127.0.0.1:")),
        "{}",
        node.dial_addr()
    );
    node.close().await;
}

/// Boundary: a node with a readable key does not bind.
#[tokio::test]
async fn a_node_with_a_readable_key_does_not_bind() {
    let dir = TempDir::new("iroh-key");
    let path = dir.path().join("node.key");
    let _ = crate::support::key_id(&path);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    let config = IrohConfig {
        enabled: true,
        secret_key_path: path,
        bind_addr: "127.0.0.1:0".to_owned(),
        ..IrohConfig::default()
    };
    assert!(matches!(
        IrohNode::bind(&config).await,
        Err(IrohError::KeyMode { .. })
    ));
}
