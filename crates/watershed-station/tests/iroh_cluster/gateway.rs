//! Entry 21: `Gateway` is a local HTTP/1.1 port to one iroh peer. The
//! callee is a real station process that serves its app over iroh.

use std::io::{Read as _, Write as _};
use std::net::TcpStream;
use std::time::Duration;

use autumn_web::config::IrohConfig;
use autumn_web::iroh::{Gateway, IrohNode};

use crate::support::{Member, Station, TempDir, split_answer};

/// A station that serves its app over iroh to `allowed` only.
fn serving_station(dir: &TempDir, allowed: &[&Member]) -> (Member, Station) {
    let me = Member::new(dir.path(), "callee");
    let allowed: Vec<&str> = allowed.iter().map(|m| m.id.as_str()).collect();
    let vars: Vec<(String, String)> = [
        ("AUTUMN_IROH__ENABLED", "true".to_owned()),
        ("AUTUMN_IROH__SECRET_KEY_PATH", me.key.display().to_string()),
        ("AUTUMN_IROH__BIND_ADDR", format!("127.0.0.1:{}", me.udp)),
        ("AUTUMN_IROH__RELAY", "disabled".to_owned()),
        ("AUTUMN_IROH__SERVE_APP", "true".to_owned()),
        ("AUTUMN_IROH__ALLOWED_PEERS", allowed.join(",")),
        ("WATERSHED_SLUG", "cedar".to_owned()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    let station = Station::start(dir.path(), "callee", &vars);
    station.wait_up();
    (me, station)
}

/// A gateway with the key of `caller` to `peer`, on a loopback port.
async fn gateway(caller: &Member, peer: &str) -> (String, tokio::sync::oneshot::Sender<()>) {
    let config = IrohConfig {
        enabled: true,
        secret_key_path: caller.key.clone(),
        bind_addr: "127.0.0.1:0".to_owned(),
        ..IrohConfig::default()
    };
    let node = IrohNode::bind(&config).await.expect("bind");
    let gateway = Gateway::new(node, peer)
        .expect("gateway")
        .timeout(Duration::from_secs(20));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("listen");
    let addr = listener.local_addr().expect("addr").to_string();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        let _ = gateway
            .serve(listener, async {
                let _ = stopped.await;
            })
            .await;
    });
    (addr, stop)
}

/// One request through the gateway, with extra header lines.
async fn call(addr: &str, path: &str, extra: &str) -> (u16, String) {
    let addr = addr.to_owned();
    let req = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n{extra}\r\n");
    tokio::task::spawn_blocking(move || {
        let Ok(mut stream) = TcpStream::connect(&addr) else {
            return (0, String::new());
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
        let _ = stream.write_all(req.as_bytes());
        let mut raw = Vec::new();
        let _ = stream.read_to_end(&mut raw);
        split_answer(&raw)
    })
    .await
    .expect("join")
}

#[tokio::test(flavor = "multi_thread")]
async fn the_gateway_reaches_the_station_as_its_own_id() {
    let dir = TempDir::new("gateway");
    let caller = Member::new(dir.path(), "caller");
    let (target, station) = serving_station(&dir, &[&caller]);
    let (addr, _stop) = gateway(&caller, &target.dial()).await;
    let (status, body) = call(&addr, "/whoami", "").await;
    assert_eq!(status, 200, "{body}\n{}", station.log_text());
    assert_eq!(body.trim(), caller.id);
    let (status, _) = call(&addr, "/level", "").await;
    assert_eq!(status, 200);
    let (status, _) = call(&addr, "/no-such-route", "").await;
    assert_eq!(status, 404, "the peer's status passes through");
    // Over the station's own socket the iroh-only route refuses.
    assert_eq!(station.get("/whoami").0, 403);
}

/// Boundary: the gateway refuses a foreign `Origin` or `Host` before it
/// sends anything.
#[tokio::test(flavor = "multi_thread")]
async fn the_gateway_refuses_other_sites() {
    let dir = TempDir::new("gateway");
    let caller = Member::new(dir.path(), "caller");
    let (target, _station) = serving_station(&dir, &[&caller]);
    let (addr, _stop) = gateway(&caller, &target.dial()).await;
    let (status, _) = call(&addr, "/whoami", "Origin: http://evil.example\r\n").await;
    assert_eq!(status, 403);
    let (status, _) = call(&addr, "/whoami", "Sec-Fetch-Site: cross-site\r\n").await;
    assert_eq!(status, 403);
    let raw = "GET /whoami HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\n\r\n";
    let addr2 = addr.clone();
    let (status, _) = tokio::task::spawn_blocking(move || {
        let mut stream = TcpStream::connect(&addr2).expect("connect");
        stream.write_all(raw.as_bytes()).expect("write");
        let mut out = Vec::new();
        let _ = stream.read_to_end(&mut out);
        split_answer(&out)
    })
    .await
    .expect("join");
    assert_eq!(status, 403);
}

/// A caller that the station does not list gets 502: the station closes
/// the connection.
#[tokio::test(flavor = "multi_thread")]
async fn an_unlisted_caller_gets_502() {
    let dir = TempDir::new("gateway");
    let listed = Member::new(dir.path(), "listed");
    let stranger = Member::new(dir.path(), "stranger");
    let (target, _station) = serving_station(&dir, &[&listed]);
    let (addr, _stop) = gateway(&stranger, &target.dial()).await;
    let (status, body) = call(&addr, "/whoami", "").await;
    assert_eq!(status, 502, "{body}");
}

/// Boundary: a peer string that is not an endpoint id is refused at once.
#[tokio::test]
async fn a_bad_peer_is_refused() {
    let dir = TempDir::new("gateway");
    let caller = Member::new(dir.path(), "caller");
    let config = IrohConfig {
        enabled: true,
        secret_key_path: caller.key.clone(),
        bind_addr: "127.0.0.1:0".to_owned(),
        ..IrohConfig::default()
    };
    let node = IrohNode::bind(&config).await.expect("bind");
    assert!(Gateway::new(node.clone(), "not-an-id").is_err());
    assert!(Gateway::new(node.clone(), &format!("iroh://{}/path", caller.id)).is_err());
    node.close().await;
}
