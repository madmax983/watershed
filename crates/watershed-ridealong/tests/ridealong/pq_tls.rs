//! Entry 55: `[server.tls] key_exchange = "post_quantum_only"` refuses a
//! client with no ML-KEM group, on TCP and on QUIC. Real process.

use crate::common::{
    House, Started, classical_provider, client_config, curl, h3_get, make_certs,
    post_quantum_provider, tls_get, tls_table,
};

fn house(key_exchange: Option<&str>, vars: &[(&str, &str)]) -> House {
    let line = key_exchange.map_or_else(String::new, |k| format!("key_exchange = \"{k}\""));
    let toml = format!("{}[server.http3]\nenabled = true\n", tls_table(&line));
    House::start(&toml, vars, make_certs)
}

#[test]
fn a_post_quantum_only_listener_takes_a_hybrid_client() {
    let house = house(Some("post_quantum_only"), &[]);
    let config = client_config(house.dir.path(), post_quantum_provider(), &[b"http/1.1"]);
    let (group, reply) =
        tls_get(house.port, config, "/reading").unwrap_or_else(|e| panic!("{e}\n{}", house.log()));
    assert_eq!(group, rustls::NamedGroup::X25519MLKEM768);
    assert_eq!(reply.status, 200);
}

#[test]
fn a_post_quantum_only_listener_refuses_a_classical_client() {
    let house = house(Some("post_quantum_only"), &[]);
    let config = client_config(house.dir.path(), classical_provider(), &[b"http/1.1"]);
    let refused = tls_get(house.port, config, "/reading");
    assert!(refused.is_err(), "{refused:?}");
    // curl links OpenSSL 3.0, which has no ML-KEM: a real classical client.
    let (code, out) = curl(house.dir.path(), house.port, "--http1.1", "/reading");
    assert_ne!(code, 0, "{out}");
}

#[tokio::test]
async fn the_quic_listener_has_the_same_rule() {
    let house = house(Some("post_quantum_only"), &[]);
    let dir = house.dir.path();
    let refused = h3_get(dir, house.port, classical_provider(), "/reading").await;
    assert!(refused.is_err(), "{refused:?}");
    let ok = h3_get(dir, house.port, post_quantum_provider(), "/reading")
        .await
        .expect("a hybrid QUIC client connects");
    assert_eq!(ok.status, 200);
}

#[test]
fn the_default_hybrid_listener_keeps_classical_clients() {
    let house = house(None, &[]);
    let config = client_config(house.dir.path(), classical_provider(), &[b"http/1.1"]);
    let (group, reply) = tls_get(house.port, config, "/reading").expect("classical connects");
    assert_eq!(group, rustls::NamedGroup::X25519);
    assert_eq!(reply.status, 200);
    let config = client_config(house.dir.path(), post_quantum_provider(), &[b"http/1.1"]);
    let (group, _) = tls_get(house.port, config, "/reading").expect("hybrid connects");
    assert_eq!(group, rustls::NamedGroup::X25519MLKEM768);
}

#[test]
fn an_unknown_key_exchange_in_toml_stops_the_boot() {
    let toml = tls_table("key_exchange = \"classical\"");
    match House::launch(&toml, &[], make_certs) {
        Started::Exited(status, log) => {
            assert!(!status.success(), "{status}");
            assert!(
                log.contains("key_exchange") || log.contains("classical"),
                "{log}"
            );
        }
        Started::Running(house) => panic!("booted with key_exchange=classical:\n{}", house.log()),
    }
}

#[test]
fn the_env_override_sets_post_quantum_only() {
    let house = house(
        None,
        &[("AUTUMN_SERVER__TLS__KEY_EXCHANGE", "post_quantum_only")],
    );
    let config = client_config(house.dir.path(), classical_provider(), &[b"http/1.1"]);
    assert!(tls_get(house.port, config, "/reading").is_err());
}

/// Finding: a bad env value is ignored with a warning on stderr, and the
/// listener stays hybrid. A typo turns the post-quantum rule off. TOML
/// refuses the same mistake (test above).
#[test]
fn a_misspelt_env_override_fails_open_to_hybrid() {
    let house = house(
        None,
        &[("AUTUMN_SERVER__TLS__KEY_EXCHANGE", "post-quantum-only")],
    );
    let config = client_config(house.dir.path(), classical_provider(), &[b"http/1.1"]);
    let (group, reply) = tls_get(house.port, config, "/reading").expect("classical still connects");
    assert_eq!(group, rustls::NamedGroup::X25519);
    assert_eq!(reply.status, 200);
    assert!(
        house.log().contains("is not valid, ignoring"),
        "{}",
        house.log()
    );
}
