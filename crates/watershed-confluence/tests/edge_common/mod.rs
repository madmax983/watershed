//! Helpers for the edge tests: the origin under test, sample views and a
//! fake edge store.

#![allow(dead_code, clippy::expect_used, reason = "test helpers")]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use autumn_web::edge::EdgeCache;
use autumn_web::edge_support::EdgeIdentityLayer;
use autumn_web::reexports::axum;
use autumn_web::session::{SessionConfig, SessionLayer};
use autumn_web::test::{TestApp, TestClient, TestResponse};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use base64::Engine as _;
use basin::ids::StationSlug;
use hmac::{Hmac, KeyInit as _, Mac as _};
use sha2::Sha256;
use tokio::sync::Notify;
use watershed_confluence::edge::seed::Seed;
use watershed_confluence::edge::target::EdgeTarget;
use watershed_confluence::edge::{self, Edge, now_secs};
use watershed_ui::StationView;
use watershed_ui::fixtures::sample_station;

/// The confluence's edge routes over `edge`, wired as `edge::mount` and
/// `watershed_confluence::app` wire them on the app. The session layer
/// reads the edge's session store, as `with_session_store` does.
pub fn origin(edge: &Edge) -> TestClient {
    let installed = edge.clone();
    TestApp::new()
        .routes(edge::routes())
        .layer(axum::middleware::from_fn(edge::local::local_only))
        .layer(EdgeCache::layer(edge.kv()))
        .layer(EdgeIdentityLayer::new(edge.identity()))
        .layer(SessionLayer::new(edge.sessions(), SessionConfig::default()))
        .state_initializer(move |state| state.insert_extension(installed))
        .build()
}

/// The fixture station, renamed to `slug`.
pub fn sample_view(slug: &str) -> StationView {
    let slug = StationSlug::new(slug).expect("slug");
    let mut view = sample_station();
    view.name = edge::views::station_name(&slug);
    if let Some(latest) = view.latest.as_mut() {
        latest.slug = slug.clone();
        latest.name.clone_from(&view.name);
    }
    view.slug = slug;
    view
}

/// The `name=value` part of the response's `Set-Cookie`.
pub fn cookie_of(response: &TestResponse) -> String {
    response
        .header("set-cookie")
        .and_then(|c| c.split(';').next())
        .expect("a session cookie")
        .to_owned()
}

/// The session id in a `name=value` cookie.
pub fn id_of(cookie: &str) -> String {
    cookie
        .split_once('=')
        .and_then(|(_, v)| v.split('.').next())
        .expect("a session id")
        .to_owned()
}

/// The seeded reader of the test edge.
pub const READER: &str = "hydrologist";
/// The seeded reader's password.
pub const PASSWORD: &str = "test-password";
/// The admin token of the test edge.
pub const ADMIN_TOKEN: &str = "test-admin-token";
/// The publish secret of the fake edge: 16 bytes or more.
pub const SECRET: &str = "edge-secret-0123456789";

/// An edge with the test seed.
pub fn seeded() -> Edge {
    let seed = Seed {
        reader: READER.into(),
        password: PASSWORD.into(),
        admin_token: ADMIN_TOKEN.into(),
    };
    Edge::default()
        .with_account(seed.account())
        .with_admin(seed.admin())
}

/// Sign the seeded reader in through the origin route, with `cookie` if
/// given. Returns the response.
pub async fn sign_in(client: &TestClient, cookie: Option<&str>) -> TestResponse {
    let mut request = client
        .post("/me/session")
        .form(&format!("user={READER}&password={PASSWORD}"));
    if let Some(cookie) = cookie {
        request = request.header("cookie", cookie);
    }
    request.send().await
}

/// How the fake edge answers a publish.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Answer {
    /// Take the batch.
    #[default]
    Take,
    /// `503`: the store is down. A client can send it again.
    Unavailable,
    /// `400`: the store refuses the batch.
    Refuse,
}

/// One entry of a publish, decoded. `None` is a delete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub shard: String,
    pub version: u64,
    pub key: String,
    pub value: Option<Vec<u8>>,
}

/// An edge store as the JS host keeps it: one value and version per key.
/// An equal or newer version writes; an older one is stale.
#[derive(Default)]
struct Store {
    values: BTreeMap<String, (u64, Vec<u8>)>,
    seen: Vec<Seen>,
    requests: Vec<String>,
    answer: Answer,
    hold: Option<String>,
}

/// A fake edge host on loopback.
#[derive(Clone, Default)]
pub struct FakeEdge {
    store: Arc<Mutex<Store>>,
    pub held: Arc<Notify>,
    pub release: Arc<Notify>,
}

impl FakeEdge {
    /// The view under `key`.
    pub fn value(&self, key: &str) -> Option<StationView> {
        let bytes = self.raw(key)?;
        StationView::parse(std::str::from_utf8(&bytes).ok()?)
    }

    /// The bytes under `key`.
    pub fn raw(&self, key: &str) -> Option<Vec<u8>> {
        Some(self.store.lock().expect("lock").values.get(key)?.1.clone())
    }

    /// The shard of each request, in order.
    pub fn requests(&self) -> Vec<String> {
        self.store.lock().expect("lock").requests.clone()
    }

    /// Each entry of each batch the store took, in order.
    pub fn seen(&self) -> Vec<Seen> {
        self.store.lock().expect("lock").seen.clone()
    }

    /// Set how the store answers.
    pub fn answer(&self, answer: Answer) {
        self.store.lock().expect("lock").answer = answer;
    }

    /// Hold the next publish to `shard` until the test notifies `release`.
    pub fn hold(&self, shard: &str) {
        self.store.lock().expect("lock").hold = Some(shard.to_owned());
    }
}

/// The longest clock skew the JS host takes, in seconds.
pub const MAX_SKEW: u64 = 300;

/// `true` when a publish passes the JS host's check under [`SECRET`]. The
/// recipe is written here with `hmac` and `sha2`, not with the plugin: the
/// timestamp header is within [`MAX_SKEW`] of now, and the signature
/// header is `v1=` and the hex HMAC-SHA256 of `<timestamp>.<body>`.
pub fn verified(headers: &HeaderMap, body: &[u8]) -> bool {
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    let (Some(ts), Some(sig)) = (
        header("x-autumn-edge-timestamp"),
        header("x-autumn-edge-signature"),
    ) else {
        return false;
    };
    let Ok(time) = ts.parse::<u64>() else {
        return false;
    };
    if time.abs_diff(now_secs()) > MAX_SKEW {
        return false;
    }
    let Some(hex_mac) = sig.strip_prefix("v1=") else {
        return false;
    };
    let Ok(mac_bytes) = hex::decode(hex_mac) else {
        return false;
    };
    let mut mac = Hmac::<Sha256>::new_from_slice(SECRET.as_bytes()).expect("key");
    mac.update(ts.as_bytes());
    mac.update(b".");
    mac.update(body);
    mac.verify_slice(&mac_bytes).is_ok()
}

/// The fake Worker: it checks the signature as the JS host does (401 on a
/// bad one), then keeps the batch as [`Answer`] says.
async fn publish(
    State(edge): State<FakeEdge>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> (StatusCode, String) {
    if !verified(&headers, &body) {
        return (StatusCode::UNAUTHORIZED, "bad signature".into());
    }
    let batch: serde_json::Value = serde_json::from_slice(&body).expect("json");
    let shard = batch["shard"].as_str().expect("shard").to_owned();
    let held = {
        let mut store = edge.store.lock().expect("lock");
        store.requests.push(shard.clone());
        match store.answer {
            Answer::Take => {}
            Answer::Unavailable => return (StatusCode::SERVICE_UNAVAILABLE, "down".into()),
            Answer::Refuse => return (StatusCode::BAD_REQUEST, "refused".into()),
        }
        store.hold.take_if(|s| *s == shard).is_some()
    };
    if held {
        edge.held.notify_one();
        edge.release.notified().await;
    }
    let version = batch["version"].as_u64().expect("version");
    let mut store = edge.store.lock().expect("lock");
    let (mut written, mut stale) = (0, 0);
    for entry in batch["entries"].as_array().expect("entries") {
        let key = entry["key"].as_str().expect("key").to_owned();
        // A null value deletes the key.
        let value = entry["value_b64"].as_str().map(|b64| {
            base64::engine::general_purpose::STANDARD
                .decode(b64)
                .expect("base64")
        });
        store.seen.push(Seen {
            shard: shard.clone(),
            version,
            key: key.clone(),
            value: value.clone(),
        });
        if store.values.get(&key).is_some_and(|(v, _)| *v > version) {
            stale += 1;
            continue;
        }
        match value {
            Some(value) => {
                store.values.insert(key, (version, value));
            }
            None => {
                store.values.remove(&key);
            }
        }
        written += 1;
    }
    drop(store);
    (
        StatusCode::OK,
        format!(r#"{{"written":{written},"stale":{stale}}}"#),
    )
}

/// Start a fake edge host. Returns its URL and the store.
pub async fn fake_edge_url() -> (String, FakeEdge) {
    let edge = FakeEdge::default();
    let router = axum::Router::new()
        .route(
            autumn_plugin_cloudflare::PUBLISH_PATH,
            axum::routing::post(publish),
        )
        .with_state(edge.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        axum::serve(listener, router).await.expect("serve");
    });
    (format!("http://{addr}"), edge)
}

/// Start a fake edge host. Returns a target for it and the store.
pub async fn fake_edge() -> (EdgeTarget, FakeEdge) {
    let (url, edge) = fake_edge_url().await;
    let target = EdgeTarget::new(&url, SECRET).expect("target");
    (target, edge)
}

/// A loopback host that takes each connection and never answers.
pub async fn silent_host() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let _open = stream;
                std::future::pending::<()>().await;
            });
        }
    });
    format!("http://{addr}")
}
