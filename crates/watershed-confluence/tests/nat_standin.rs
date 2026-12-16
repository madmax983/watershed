//! Act 2, first failure: the NAT stand-in.
//!
//! On the TCP transport, a station that advertises an address nothing can
//! dial stays at a one-member view: it sends pushes but hears none. On the
//! iroh transport, the same two stations with the same seeding share one
//! view, because pushes come back on the connection the hidden node opened.

#![allow(clippy::expect_used, reason = "tests")]

mod common;

use std::time::Duration;

use common::{Station, eventually, port};

const SECRET: &str = "0123456789abcdef0123456789abcdef";
const DEADLINE: Duration = Duration::from_secs(45);

fn members(s: &Station) -> usize {
    s.basin()
        .and_then(|b| b["members"].as_array().map(Vec::len))
        .unwrap_or(0)
}

fn total(s: &Station) -> u64 {
    s.basin().and_then(|b| b["total"].as_u64()).unwrap_or(0)
}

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
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(members(&hidden), 1, "the hidden station sees only itself");
    assert_eq!(
        total(&hidden),
        1,
        "the hidden station misses open's reading"
    );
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
    let (open_port, hidden_port) = (port(), port());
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
