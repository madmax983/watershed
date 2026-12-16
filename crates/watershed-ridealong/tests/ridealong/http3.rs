//! Entry 26: HTTP/3 beside TLS, with `Alt-Svc`, against the real gauge
//! house process. The client is `h3-quinn`; the TCP clients are `curl`.

use crate::common::{House, Started, curl, h3_get, make_certs, post_quantum_provider, tls_table};

fn h3_house() -> House {
    let toml = format!(
        "{}[server.http3]\nenabled = true\nalt_svc_max_age = 60\n",
        tls_table("")
    );
    House::start(&toml, &[], make_certs)
}

fn alt_svc_line(headers: &str) -> Option<String> {
    headers
        .lines()
        .find(|l| l.to_ascii_lowercase().starts_with("alt-svc:"))
        .map(|l| l.trim().to_owned())
}

#[test]
fn tcp_responses_advertise_h3_on_the_same_port() {
    let house = h3_house();
    let want = format!("h3=\":{}\"; ma=60", house.port);
    for (version, status_line) in [("--http1.1", "HTTP/1.1 200"), ("--http2", "HTTP/2 200")] {
        let (code, out) = curl(house.dir.path(), house.port, version, "/reading");
        assert_eq!(code, 0, "{version}: {out}\n{}", house.log());
        assert!(out.contains(status_line), "{version}: {out}");
        let line = alt_svc_line(&out).unwrap_or_else(|| panic!("{version}: no Alt-Svc\n{out}"));
        assert!(line.contains(&want), "{version}: {line}");
    }
}

#[tokio::test]
async fn the_process_answers_over_h3() {
    let house = h3_house();
    let reply = h3_get(
        house.dir.path(),
        house.port,
        post_quantum_provider(),
        "/reading",
    )
    .await
    .unwrap_or_else(|e| panic!("h3 GET: {e}\n{}", house.log()));
    assert_eq!(reply.status, 200);
    assert!(reply.body.contains("\"stage_cm\":142"), "{}", reply.body);
    assert!(
        reply.headers.get("alt-svc").is_none(),
        "Alt-Svc goes on TCP responses only: {:?}",
        reply.headers
    );
    let health = h3_get(
        house.dir.path(),
        house.port,
        post_quantum_provider(),
        "/health",
    )
    .await
    .expect("h3 health");
    assert_eq!(health.status, 200);
}

#[test]
fn without_http3_there_is_no_alt_svc() {
    let house = House::start(&tls_table(""), &[], make_certs);
    let (code, out) = curl(house.dir.path(), house.port, "--http1.1", "/reading");
    assert_eq!(code, 0, "{out}");
    assert!(alt_svc_line(&out).is_none(), "{out}");
}

#[test]
fn http3_without_tls_does_not_boot() {
    let started = House::launch("[server.http3]\nenabled = true\n", &[], |_| {});
    match started {
        Started::Exited(status, log) => {
            assert!(!status.success(), "{status}\n{log}");
            assert!(log.to_ascii_lowercase().contains("tls"), "{log}");
        }
        Started::Running(house) => panic!("h3 without TLS booted:\n{}", house.log()),
    }
}
