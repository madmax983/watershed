//! Lane conformance: one source, two lanes (R5, I-5, I-6).
//!
//! Each request goes through both lanes:
//!
//! - the edge lane: the capsule runtime (`serve_io_with_assets`) in this
//!   process, with a host that answers its store reads;
//! - the origin lane: the confluence's edge routes on a `TestApp`.
//!
//! I-5: when the edge serves, status, body and projected headers equal the
//! origin's (`compare_capsule`). I-6: the edge never serves a write, never
//! sets a cookie, and never serves the reader page without claims.
//!
//! A fixed corpus runs first; proptest then generates requests.
#![allow(clippy::expect_used, reason = "tests")]

mod edge_common;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};

use autumn_plugin_cloudflare::SESSION_KEY_PREFIX;
use autumn_web::edge::conformance::{Verdict, compare_capsule};
use autumn_web::edge::ui::EdgeAssets;
use autumn_web::edge::wire::{GuestFrame, HostFrame, from_line, to_line};
use autumn_web::edge::{
    EdgeCapability, EdgeIdentity, EdgeRequest, EdgeResponse, EdgeRole, EdgeUserId,
    FallthroughReason, serve_io_with_assets,
};
use autumn_web::session::SessionStore as _;
use autumn_web::test::TestClient;
use edge_common::{origin, sample_view};
use proptest::prelude::*;
use watershed_confluence::edge::sessions::{EXPIRES_KEY, ROLES_KEY, USER_KEY};
use watershed_confluence::edge::{Edge, now_secs};

// ── the edge lane: the capsule runtime and a host for it ─────────────

/// One end of a byte pipe: the guest's stdin, or the host's view of the
/// guest's stdout.
struct ChannelReader {
    rx: Receiver<Vec<u8>>,
    buf: Vec<u8>,
    pos: usize,
}

impl Read for ChannelReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if self.pos == self.buf.len() {
            match self.rx.recv() {
                Ok(next) => {
                    self.buf = next;
                    self.pos = 0;
                }
                Err(_) => return Ok(0),
            }
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

/// The guest's stdout: bytes the host reads.
struct GuestToHost(Sender<Vec<u8>>);

impl Write for GuestToHost {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0
            .send(bytes.to_vec())
            .map_err(|_| std::io::Error::other("the host is gone"))?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// What a host does with one request: the terminal frame, and the keys
/// the capsule read.
struct EdgeRun {
    frame: GuestFrame,
    reads: Vec<String>,
}

/// One capsule run, as the JS host runs it: the store hides `session:`
/// keys; the claims come from the host, never from the request.
fn run_capsule(request: EdgeRequest, store: &BTreeMap<String, Vec<u8>>) -> EdgeRun {
    let (to_guest, guest_in) = channel::<Vec<u8>>();
    let (guest_out, from_guest) = channel::<Vec<u8>>();
    let assets = EdgeAssets::new(Arc::new(autumn_web::assets::asset_map()));
    let routes = watershed_estuary::edge_routes();
    let guest = std::thread::spawn(move || {
        let reader = BufReader::new(ChannelReader {
            rx: guest_in,
            buf: Vec::new(),
            pos: 0,
        });
        serve_io_with_assets(routes, Some(assets), reader, GuestToHost(guest_out))
    });
    let frame = request.into_host_frame(&[EdgeCapability::Kv]);
    to_guest
        .send(to_line(&frame).expect("frame").into_bytes())
        .expect("send");
    let mut lines = BufReader::new(ChannelReader {
        rx: from_guest,
        buf: Vec::new(),
        pos: 0,
    })
    .lines();
    let mut reads = Vec::new();
    let frame = loop {
        let line = lines.next().expect("a guest line").expect("utf-8");
        match from_line::<GuestFrame>(&line).expect("a guest frame") {
            GuestFrame::KvGet { key } => {
                let value = if key.starts_with(SESSION_KEY_PREFIX) {
                    None
                } else {
                    store.get(&key).cloned()
                };
                reads.push(key);
                let answer = to_line(&HostFrame::KvValue { value }).expect("frame");
                to_guest.send(answer.into_bytes()).expect("send");
            }
            terminal => break terminal,
        }
    };
    drop(to_guest);
    guest.join().expect("guest").expect("serve_io");
    EdgeRun { frame, reads }
}

// ── the origin lane ──────────────────────────────────────────────────

/// A request both lanes get.
#[derive(Debug, Clone)]
struct Case {
    method: &'static str,
    uri: String,
    headers: Vec<(String, String)>,
    /// The claims the edge host gives, and the session the origin has.
    reader: Option<String>,
}

impl Case {
    fn get(uri: &str) -> Self {
        Self {
            method: "GET",
            uri: uri.to_owned(),
            headers: Vec::new(),
            reader: None,
        }
    }

    const fn method(mut self, method: &'static str) -> Self {
        self.method = method;
        self
    }

    fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_owned(), value.to_owned()));
        self
    }

    fn reader(mut self, user: &str) -> Self {
        self.reader = Some(user.to_owned());
        self
    }
}

/// The world both lanes see: the origin and its edge store.
struct Lanes {
    edge: Edge,
    client: TestClient,
    sessions: Mutex<u64>,
}

impl Lanes {
    fn new() -> Self {
        let edge = Edge::default();
        let client = origin(&edge);
        Self {
            edge,
            client,
            sessions: Mutex::new(0),
        }
    }

    /// The store as the edge host holds it: the views the origin publishes.
    fn store(&self) -> BTreeMap<String, Vec<u8>> {
        self.edge
            .snapshot()
            .into_iter()
            .map(|(k, v)| (k, v.into_bytes()))
            .collect()
    }

    /// A live session at the origin for `user`, as a cookie.
    async fn session_cookie(&self, user: &str) -> String {
        let n = {
            let mut n = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
            *n += 1;
            *n
        };
        let id = format!("00000000-0000-4000-8000-{n:012}");
        let data = std::collections::HashMap::from([
            (USER_KEY.to_owned(), user.to_owned()),
            (ROLES_KEY.to_owned(), "reader".to_owned()),
            (EXPIRES_KEY.to_owned(), (now_secs() + 3600).to_string()),
        ]);
        self.edge.sessions().save(&id, data).await.expect("save");
        format!("autumn.sid={id}")
    }

    async fn origin(&self, case: &Case) -> EdgeResponse {
        let mut req = match case.method {
            "GET" => self.client.get(&case.uri),
            "HEAD" => self.client.head(&case.uri),
            "POST" => self.client.post(&case.uri).form("note=n"),
            "PUT" => self.client.put(&case.uri),
            "DELETE" => self.client.delete(&case.uri),
            _ => self.client.patch(&case.uri),
        };
        for (name, value) in &case.headers {
            req = req.header(name, value);
        }
        if let Some(user) = &case.reader {
            req = req.header("cookie", &self.session_cookie(user).await);
        }
        let res = req.send().await;
        EdgeResponse {
            status: res.status.as_u16(),
            headers: res.headers,
            body: res.body,
        }
    }

    fn edge_lane(&self, case: &Case) -> EdgeRun {
        let mut request = EdgeRequest::get(case.uri.clone());
        case.method.clone_into(&mut request.method);
        request.headers.clone_from(&case.headers);
        if let Some(user) = &case.reader {
            // The host resolved a live record: these are its claims.
            request = request.with_identity(EdgeIdentity::new(
                EdgeUserId::new(user.clone()),
                vec![EdgeRole::new("reader")],
            ));
        }
        run_capsule(request, &self.store())
    }

    /// Run `case` through both lanes and check I-5 and I-6. Returns the
    /// edge outcome for further checks.
    async fn check(&self, case: &Case) -> Result<GuestFrame, String> {
        let edge = self.edge_lane(case).frame;
        let GuestFrame::Response(served) = &edge else {
            return Ok(edge);
        };
        if !matches!(case.method, "GET" | "HEAD") {
            return Err(format!(
                "I-6: the edge served a {} {}",
                case.method, case.uri
            ));
        }
        if served
            .headers
            .iter()
            .any(|(n, _)| n.eq_ignore_ascii_case("set-cookie"))
        {
            return Err(format!("I-6: the edge set a cookie on {}", case.uri));
        }
        if case.uri.starts_with(watershed_estuary::ME_PATH) && case.reader.is_none() {
            return Err("I-6: the edge served the reader page without claims".into());
        }
        let origin = self.origin(case).await;
        match compare_capsule(&origin, served) {
            Verdict::Reproduced => Ok(edge),
            Verdict::Diverged { detail } => Err(format!(
                "I-5: {} {} diverged: {detail}",
                case.method, case.uri
            )),
        }
    }
}

const fn served(frame: &GuestFrame) -> Option<&EdgeResponse> {
    match frame {
        GuestFrame::Response(r) => Some(r),
        _ => None,
    }
}

const fn reason(frame: &GuestFrame) -> Option<FallthroughReason> {
    match frame {
        GuestFrame::Fallthrough { reason, .. } => Some(*reason),
        _ => None,
    }
}

fn header<'a>(r: &'a EdgeResponse, name: &str) -> Option<&'a str> {
    r.headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

fn lanes_with_views() -> Lanes {
    let lanes = Lanes::new();
    assert!(lanes.edge.put_view(&sample_view("alder")));
    assert!(lanes.edge.put_view(&sample_view("cedar")));
    lanes
}

// ── the fixed corpus ─────────────────────────────────────────────────

#[tokio::test]
async fn a_station_page_is_the_same_on_both_lanes() {
    let lanes = lanes_with_views();
    let edge = lanes.check(&Case::get("/s/alder")).await.expect("I-5");
    let page = served(&edge).expect("the edge serves the page");
    assert_eq!(page.status, 200);
    assert!(String::from_utf8_lossy(&page.body).contains("Alder gauging station"));
}

#[tokio::test]
async fn a_miss_is_the_same_empty_state_on_both_lanes() {
    let lanes = lanes_with_views();
    let edge = lanes.check(&Case::get("/s/birch")).await.expect("I-5");
    let page = served(&edge).expect("served");
    assert!(String::from_utf8_lossy(&page.body).contains("No reading is published"));
}

#[tokio::test]
async fn a_path_that_is_not_a_slug_is_the_same_on_both_lanes() {
    let lanes = lanes_with_views();
    let edge = lanes.check(&Case::get("/s/Not_A_Slug")).await.expect("I-5");
    assert_eq!(served(&edge).map(|r| r.status), Some(404));
}

#[tokio::test]
async fn the_page_links_the_framework_scripts_through_the_asset_map() {
    // Entry 32: theme and CSRF slots, at the URLs the origin gives.
    let lanes = lanes_with_views();
    let edge = lanes.check(&Case::get("/s/cedar")).await.expect("I-5");
    let body = String::from_utf8_lossy(&served(&edge).expect("served").body).into_owned();
    for script in ["/static/js/autumn-theme.", "/static/js/autumn-csrf."] {
        assert!(body.contains(script), "{script} missing");
    }
}

#[tokio::test]
async fn an_html_page_says_vary_accept() {
    // Entry 36.
    let lanes = lanes_with_views();
    let edge = lanes
        .check(&Case::get("/s/alder").header("accept", "text/html"))
        .await
        .expect("I-5");
    assert_eq!(
        header(served(&edge).expect("served"), "vary"),
        Some("Accept")
    );
}

#[tokio::test]
async fn a_markdown_request_falls_through() {
    // Entry 36.
    let lanes = lanes_with_views();
    let edge = lanes
        .check(&Case::get("/s/alder").header("accept", "text/markdown"))
        .await
        .expect("checked");
    assert_eq!(reason(&edge), Some(FallthroughReason::CapsuleError));
}

#[tokio::test]
async fn head_is_the_same_on_both_lanes() {
    let lanes = lanes_with_views();
    let edge = lanes
        .check(&Case::get("/s/alder").method("HEAD"))
        .await
        .expect("I-5");
    assert!(served(&edge).expect("served").body.is_empty());
}

#[tokio::test]
async fn a_write_falls_through() {
    // I-6.
    let lanes = lanes_with_views();
    for method in ["POST", "PUT", "DELETE", "PATCH"] {
        let edge = lanes
            .check(&Case::get("/s/alder/notes").method(method))
            .await
            .expect("checked");
        assert_eq!(
            reason(&edge),
            Some(FallthroughReason::MethodNotEdgeEligible)
        );
    }
}

#[tokio::test]
async fn the_reader_page_without_claims_falls_through() {
    // I-6.
    let lanes = lanes_with_views();
    let edge = lanes
        .check(&Case::get("/me/stations"))
        .await
        .expect("checked");
    assert_eq!(reason(&edge), Some(FallthroughReason::MissingCapability));
}

#[tokio::test]
async fn the_reader_page_with_claims_is_the_same_on_both_lanes() {
    let lanes = lanes_with_views();
    let edge = lanes
        .check(&Case::get("/me/stations").reader("hydrologist-7"))
        .await
        .expect("I-5");
    let body = String::from_utf8_lossy(&served(&edge).expect("served").body).into_owned();
    assert!(body.contains("hydrologist-7"));
}

#[tokio::test]
async fn a_cookie_on_the_request_changes_nothing() {
    let lanes = lanes_with_views();
    let edge = lanes
        .check(&Case::get("/s/alder").header("cookie", "autumn.sid=abc; theme=dark"))
        .await
        .expect("I-5");
    assert!(served(&edge).is_some());
}

#[tokio::test]
async fn an_unknown_path_falls_through() {
    let lanes = lanes_with_views();
    let edge = lanes.check(&Case::get("/console")).await.expect("checked");
    assert_eq!(reason(&edge), Some(FallthroughReason::UnknownRoute));
}

#[test]
fn the_capsule_never_reads_a_session_key() {
    let lanes = lanes_with_views();
    let run = lanes.edge_lane(&Case::get("/me/stations").reader("u"));
    assert!(run.reads.is_empty(), "{:?}", run.reads);
    let run = lanes.edge_lane(&Case::get("/s/alder"));
    assert_eq!(run.reads, vec!["alder".to_owned()]);
}

// ── generated requests ───────────────────────────────────────────────

fn slug_or_not() -> impl Strategy<Value = String> {
    prop_oneof![
        3 => prop::sample::select(vec!["alder", "birch", "cedar", "dunlin", "elm", "fen"])
            .prop_map(str::to_owned),
        1 => "[a-z][a-z0-9-]{0,12}",
        1 => "[A-Za-z0-9_.%:-]{1,12}",
    ]
}

fn accept() -> impl Strategy<Value = Option<&'static str>> {
    prop::option::of(prop::sample::select(vec![
        "text/html",
        "text/html,application/xhtml+xml;q=0.9,*/*;q=0.8",
        "text/markdown",
        "text/markdown;q=0.5, text/html",
        "application/json",
        "*/*",
    ]))
}

fn name() -> impl Strategy<Value = String> {
    // Markup and script breakers, quotes and non-ASCII text.
    "[A-Za-z <>&\"'é\u{2028}/]{1,20}"
}

#[derive(Debug, Clone)]
struct Generated {
    case: Case,
    station_name: String,
    discharge: u32,
}

fn generated() -> impl Strategy<Value = Generated> {
    let page = (slug_or_not(), prop::option::of("[a-z=&0-9]{1,10}")).prop_map(|(slug, query)| {
        query.map_or_else(|| format!("/s/{slug}"), |q| format!("/s/{slug}?{q}"))
    });
    let uri = prop_oneof![4 => page, 1 => Just("/me/stations".to_owned()), 1 => Just("/s/alder/notes".to_owned())];
    let method = prop::sample::select(vec!["GET", "GET", "GET", "HEAD", "POST", "PUT", "DELETE"]);
    (
        uri,
        method,
        accept(),
        prop::option::of("[a-z0-9-]{1,16}"),
        any::<bool>(),
        name(),
        0u32..1_000_000,
    )
        .prop_map(
            |(uri, method, accept, reader, cookie, station_name, discharge)| {
                let mut case = Case::get(&uri).method(method);
                if let Some(accept) = accept {
                    case = case.header("accept", accept);
                }
                if cookie {
                    // A second session cookie would make the host's claims and
                    // the origin's session both void, so a reader gets only a
                    // theme cookie.
                    let jar = if reader.is_some() {
                        "theme=dark"
                    } else {
                        "autumn.sid=forged; theme=dark"
                    };
                    case = case.header("cookie", jar);
                }
                case.reader = reader;
                Generated {
                    case,
                    station_name,
                    discharge,
                }
            },
        )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    /// I-5 and I-6 over generated requests and generated store contents.
    #[test]
    fn both_lanes_agree_on_generated_requests(g in generated()) {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let lanes = Lanes::new();
        for slug in ["alder", "cedar"] {
            let mut view = sample_view(slug);
            view.name.clone_from(&g.station_name);
            if let Some(latest) = view.latest.as_mut() {
                latest.discharge_lps = g.discharge;
            }
            let _ = lanes.edge.put_view(&view);
        }
        let outcome = rt.block_on(lanes.check(&g.case));
        prop_assert!(outcome.is_ok(), "{}", outcome.err().unwrap_or_default());
    }
}
