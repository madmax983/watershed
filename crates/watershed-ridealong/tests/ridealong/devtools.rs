//! Entry 38: the dev-only devtools protocol, its discovery header and its
//! guard, against the real gauge house process (a debug build).

use crate::common::{House, Reply, http_request};
use autumn_devtools_core::protocol::{
    BASE_PATH, Discovery, HEADER, Hello, PROBLEM_FORBIDDEN, PROTOCOL, RequestsPage,
};
use autumn_web::config::AutumnConfig;
use autumn_web::prelude::*;
use autumn_web::test::TestApp;

const MARK: (&str, &str) = (HEADER, "1");

fn devtools_on(extra: &[(&'static str, &'static str)]) -> House {
    let mut vars = vec![("AUTUMN_DEV__DEVTOOLS", "true")];
    vars.extend_from_slice(extra);
    House::start("", &vars, |_| {})
}

fn hello(house: &House, host: &str, headers: &[(&str, &str)]) -> Reply {
    http_request(
        house.port,
        "GET",
        &format!("{BASE_PATH}/hello"),
        host,
        headers,
    )
}

fn assert_forbidden(reply: &Reply) {
    assert_eq!(reply.status, 403, "{reply:?}");
    assert_eq!(reply.json()["type"], PROBLEM_FORBIDDEN, "{reply:?}");
    assert!(
        !reply
            .headers
            .iter()
            .any(|(k, _)| k.starts_with("access-control-")),
        "a refusal carries no CORS header: {reply:?}"
    );
}

#[test]
fn a_dev_process_answers_hello_and_advertises_the_protocol() {
    let house = devtools_on(&[]);
    let reading = house.http("GET", "/reading", &[]);
    assert_eq!(reading.status, 200);
    let discovery = Discovery::parse(reading.header(HEADER).expect("discovery header"))
        .expect("the header parses");
    assert_eq!(discovery.version, 1);
    assert_eq!(discovery.path, BASE_PATH);

    let reply = hello(&house, "localhost", &[MARK]);
    assert_eq!(reply.status, 200, "{reply:?}\n{}", house.log());
    let hello: Hello = serde_json::from_str(&reply.body).expect("hello");
    assert_eq!(hello.protocol, PROTOCOL);
    assert_eq!(hello.profile, "dev");
    assert_eq!(hello.boot, discovery.boot);
}

#[test]
fn the_request_buffer_records_the_reading() {
    let house = devtools_on(&[]);
    assert_eq!(house.http("GET", "/reading", &[]).status, 200);
    let reply = http_request(
        house.port,
        "GET",
        &format!("{BASE_PATH}/requests?since_seq=0"),
        "localhost",
        &[MARK],
    );
    assert_eq!(reply.status, 200, "{reply:?}");
    let page: RequestsPage = serde_json::from_str(&reply.body).expect("page");
    let body = serde_json::to_string(&page.records).expect("json");
    assert!(body.contains("/reading"), "{body}");
}

#[test]
fn the_guard_refuses_a_foreign_host_a_missing_mark_and_a_foreign_origin() {
    let house = devtools_on(&[]);
    assert_forbidden(&hello(&house, "evil.example", &[MARK]));
    assert_forbidden(&hello(&house, "localhost", &[]));
    assert_forbidden(&hello(
        &house,
        "localhost",
        &[MARK, ("origin", "https://evil.example")],
    ));
}

#[test]
fn local_hosts_and_extension_origins_pass_the_guard() {
    let house = devtools_on(&[]);
    for host in [
        "localhost",
        "127.0.0.1",
        "[::1]",
        "gauge.localhost",
        "basin.test",
    ] {
        assert_eq!(hello(&house, host, &[MARK]).status, 200, "{host}");
    }
    let ext = hello(
        &house,
        "localhost",
        &[MARK, ("origin", "chrome-extension://abcdefghijklmnop")],
    );
    assert_eq!(ext.status, 200, "{ext:?}");
}

#[test]
fn the_allow_lists_widen_and_narrow_the_guard() {
    let house = devtools_on(&[
        ("AUTUMN_DEV__DEVTOOLS_ALLOWED_HOSTS", "gauge-house.lan"),
        ("AUTUMN_DEV__DEVTOOLS_EXTENSION_IDS", "watershedpanel"),
    ]);
    assert_eq!(hello(&house, "gauge-house.lan", &[MARK]).status, 200);
    assert_forbidden(&hello(&house, "other.lan", &[MARK]));
    let listed = hello(
        &house,
        "localhost",
        &[MARK, ("origin", "chrome-extension://watershedpanel")],
    );
    assert_eq!(listed.status, 200, "{listed:?}");
    assert_forbidden(&hello(
        &house,
        "localhost",
        &[MARK, ("origin", "chrome-extension://otherpanel")],
    ));
}

#[test]
fn with_devtools_off_there_is_no_route_and_no_header() {
    let house = House::start("", &[("AUTUMN_DEV__DEVTOOLS", "false")], |_| {});
    let reading = house.http("GET", "/reading", &[]);
    assert_eq!(reading.status, 200);
    assert!(reading.header(HEADER).is_none(), "{reading:?}");
    assert_eq!(hello(&house, "localhost", &[MARK]).status, 404);
}

#[get("/ping")]
async fn ping() -> &'static str {
    "pong"
}

/// A prod profile has no devtools, even with the flag on. `TestApp`, so the
/// test needs no prod secrets.
#[tokio::test]
async fn a_prod_profile_has_no_devtools_routes() {
    let mut config = AutumnConfig {
        profile: Some("prod".to_owned()),
        ..AutumnConfig::default()
    };
    config.dev.devtools = true;
    config.security.trusted_hosts.hosts = vec!["localhost".to_owned()];
    let client = TestApp::new().routes(routes![ping]).config(config).build();
    let resp = client
        .get(&format!("{BASE_PATH}/hello"))
        .header("host", "localhost")
        .header(HEADER, "1")
        .send()
        .await;
    resp.assert_status(404);
    assert!(resp.header(HEADER).is_none());
}
