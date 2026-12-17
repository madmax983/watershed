//! Act 2, first failure: the NAT stand-in.
//!
//! The hidden station advertises an address that nothing listens on, on
//! both transports. On TCP, it stays at a one-member view: it sends pushes
//! but hears none. On iroh, the same two stations with the same seeding
//! share one view, because pushes come back on the connection the hidden
//! node opened. The open node never seeds the hidden one, so the only
//! address it has for a dial is the dead one.

#![allow(clippy::expect_used, reason = "tests")]

mod common;

use std::time::Duration;

use common::{Station, eventually, holds_for, port, udp_port};

const SECRET: &str = "0123456789abcdef0123456789abcdef";
const DEADLINE: Duration = Duration::from_secs(45);
/// How long a negative claim must hold: twelve push intervals and two
/// suspicion timeouts.
const WINDOW: Duration = Duration::from_secs(3);

fn members(s: &Station) -> usize {
    s.basin()
        .and_then(|b| b["members"].as_array().map(Vec::len))
        .unwrap_or(0)
}

fn total(s: &Station) -> u64 {
    s.basin().and_then(|b| b["total"].as_u64()).unwrap_or(0)
}

/// One unlabelled counter from the station's `/actuator/prometheus`.
fn counter(s: &Station, name: &str) -> Option<u64> {
    let (status, body) = s.request("GET", "/actuator/prometheus", None);
    if status != 200 {
        return None;
    }
    body.lines()
        .filter(|l| !l.starts_with('#'))
        .find_map(|l| l.strip_prefix(name)?.strip_prefix(' ')?.trim().parse().ok())
}

const SENT: &str = "autumn_cluster_pushes_sent_total";
const UNSENDABLE: &str = "autumn_cluster_pushes_unsendable_total";

fn rain(s: &Station) {
    let (status, body) = s.request("POST", "/rain", Some(r#"{"mm":3}"#));
    assert_eq!(status, 200, "{body}");
}

fn common_vars(node: &str, slug: &str, transport: &str) -> Vec<(&'static str, String)> {
    vec![
        ("WATERSHED_SLUG", slug.to_owned()),
        ("AUTUMN_CLUSTER__ENABLED", "true".to_owned()),
        ("AUTUMN_CLUSTER__SECRET", SECRET.to_owned()),
        ("AUTUMN_CLUSTER__TRANSPORT", transport.to_owned()),
        ("AUTUMN_CLUSTER__NODE_ID", node.to_owned()),
        ("AUTUMN_CLUSTER__PUSH_INTERVAL_MS", "250".to_owned()),
        ("AUTUMN_CLUSTER__SUSPICION_TIMEOUT_MS", "1500".to_owned()),
    ]
}

#[test]
fn on_tcp_an_undialable_station_stays_alone() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (open_port, hidden_port, nobody) = (port(), port(), port());
    let mut open = common_vars("open", "alder", "tcp");
    open.push((
        "AUTUMN_CLUSTER__BIND_ADDR",
        format!("127.0.0.1:{open_port}"),
    ));
    open.push((
        "AUTUMN_CLUSTER__ADVERTISE_ADDR",
        format!("127.0.0.1:{open_port}"),
    ));
    let mut hidden = common_vars("hidden", "birch", "tcp");
    hidden.push((
        "AUTUMN_CLUSTER__BIND_ADDR",
        format!("127.0.0.1:{hidden_port}"),
    ));
    // Nothing listens on `nobody`: this is the stand-in for NAT.
    hidden.push((
        "AUTUMN_CLUSTER__ADVERTISE_ADDR",
        format!("127.0.0.1:{nobody}"),
    ));
    hidden.push((
        "AUTUMN_CLUSTER__SEED_PEERS",
        format!("127.0.0.1:{open_port}"),
    ));
    let d = dir.path();
    let open = Station::start(&d.join("open.sock"), &d.join("open.log"), &open);
    let hidden = Station::start(&d.join("hidden.sock"), &d.join("hidden.log"), &hidden);

    eventually("open to hear the hidden station", DEADLINE, || {
        members(&open) == 2
    });
    rain(&open);
    rain(&hidden);
    eventually("open to count both readings", DEADLINE, || {
        total(&open) == 2
    });
    // The hidden station keeps sending, but nothing comes back.
    let sent_before = counter(&open, SENT).expect("open reports pushes sent");
    holds_for(
        "the hidden station alone, missing open's reading",
        WINDOW,
        || members(&hidden) == 1 && total(&hidden) == 1,
    );
    // F-5: open's only peer is the hidden station at its dead address. Each
    // push to it counts as sent, and none counts as unsendable, though the
    // hidden station heard none of them.
    let sent_after = counter(&open, SENT).expect("open reports pushes sent");
    assert!(
        sent_after > sent_before,
        "open counts its pushes to the dead address as sent: {sent_before} -> {sent_after}"
    );
    assert_eq!(counter(&open, UNSENDABLE), Some(0), "no push is unsendable");
    assert_eq!(members(&hidden), 1, "and still none arrived");
}

#[test]
fn on_iroh_the_same_station_sees_everything() {
    use autumn_web::iroh::load_or_create_secret_key;
    let dir = tempfile::tempdir().expect("tempdir");
    let d = dir.path();
    let id = |name: &str| {
        load_or_create_secret_key(&d.join(format!("{name}.key")))
            .expect("key")
            .public()
            .to_string()
    };
    let (open_id, hidden_id) = (id("open"), id("hidden"));
    let (open_port, hidden_port, nobody) = (udp_port(), udp_port(), udp_port());
    let iroh = |name: &str, port: u16| {
        vec![
            ("AUTUMN_IROH__ENABLED", "true".to_owned()),
            (
                "AUTUMN_IROH__SECRET_KEY_PATH",
                d.join(format!("{name}.key")).display().to_string(),
            ),
            ("AUTUMN_IROH__BIND_ADDR", format!("127.0.0.1:{port}")),
        ]
    };
    let mut open = common_vars("open", "alder", "iroh");
    open.extend(iroh("open", open_port));
    // Open does not seed the hidden station; it only lists it.
    open.push(("AUTUMN_IROH__ALLOWED_PEERS", hidden_id));
    let mut hidden = common_vars("hidden", "birch", "iroh");
    hidden.extend(iroh("hidden", hidden_port));
    hidden.push(("AUTUMN_IROH__ALLOWED_PEERS", open_id.clone()));
    // Nothing listens on `nobody`: the same stand-in for NAT as on TCP.
    hidden.push((
        "AUTUMN_CLUSTER__ADVERTISE_ADDR",
        format!("127.0.0.1:{nobody}"),
    ));
    hidden.push((
        "AUTUMN_CLUSTER__SEED_PEERS",
        format!("{open_id}@127.0.0.1:{open_port}"),
    ));
    let open = Station::start(&d.join("open.sock"), &d.join("open.log"), &open);
    let hidden = Station::start(&d.join("hidden.sock"), &d.join("hidden.log"), &hidden);

    eventually("both to see two members", DEADLINE, || {
        members(&open) == 2 && members(&hidden) == 2
    });
    rain(&open);
    rain(&hidden);
    eventually("one total on both", DEADLINE, || {
        total(&open) == 2 && total(&hidden) == 2
    });
}
