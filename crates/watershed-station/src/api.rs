//! The station's wire endpoints. Peers reach them only over iroh.
//!
//! `Level` is the contract that Act 6 breaks: the `canary` feature stops the
//! station from sending `stage_cm`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use autumn_web::cluster::ClusterHandle;
use autumn_web::http::Client;
use autumn_web::iroh::IrohPeer;
use autumn_web::prelude::*;
use basin::ids::StationSlug;
use serde::{Deserialize, Serialize};

use crate::core::{Change, StationCore};
use crate::fleets::Storage;
use crate::store::{NewReading, ReadingStore, StoredReading};

/// The most readings one coverage report lists, newest last.
pub const COVERAGE_LIMIT: u32 = 500;

/// Name of the cluster counter that holds the basin total.
pub const BASIN_TOTAL: &str = "basin_readings";

/// How long a station tries to send one report downstream. It covers a
/// successor that boots, waits for the old slot lease to lapse, and
/// restores its store.
pub const SEND_DEADLINE: Duration = Duration::from_mins(1);
/// How long one downstream report may take.
const SEND_CALL: Duration = Duration::from_secs(5);
/// The first pause after a failed report. Each next pause is twice as
/// long, up to [`SEND_MAX_PAUSE`].
const SEND_FIRST_PAUSE: Duration = Duration::from_millis(100);
/// The longest pause between two tries of one report.
const SEND_MAX_PAUSE: Duration = Duration::from_secs(2);

/// The level of one station at one instant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, WireShape)]
pub struct Level {
    /// The station.
    #[wire(type = "string")]
    pub station: StationSlug,
    /// Water stage above the gauge datum, in centimetres.
    #[cfg_attr(feature = "canary", serde(skip_serializing))]
    pub stage_cm: u32,
    /// Discharge, in litres per second.
    pub discharge_lps: u32,
    /// When the last reading was committed, in Unix milliseconds.
    pub at_ms: u64,
}

/// A discharge report from an upstream station.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, WireShape)]
pub struct FlowReport {
    /// The upstream station.
    #[wire(type = "string")]
    pub from: StationSlug,
    /// Its discharge, in litres per second.
    pub discharge_lps: u32,
}

/// Rain on a station, in millimetres per interval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, WireShape)]
pub struct Rain {
    /// Rain, in millimetres.
    pub mm: u32,
}

/// What one member sees of the cluster.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, WireShape)]
pub struct BasinView {
    /// This member's cluster node id.
    pub node: String,
    /// The role of this process.
    pub role: String,
    /// The basin total as this member sees it.
    pub total: u64,
    /// Readings this member committed.
    pub readings: u64,
    /// Member rows, as `node_id status`. The first row is this member.
    pub members: Vec<String>,
}

/// Where a station sends its discharge.
#[derive(Debug, Clone, Default)]
pub struct Wiring {
    /// `iroh://<id>@<ip:port>` of the process that serves the downstream
    /// station. `None` at the mouth. The confluence moves it after a
    /// takeover and after a giveback.
    downstream: Arc<RwLock<Option<String>>>,
    /// The confluence's endpoint id. Only that peer can move `downstream`.
    confluence: Option<String>,
    /// One report at a time, so reports cannot arrive out of order.
    send_lock: Arc<tokio::sync::Mutex<()>>,
    /// The number of the newest send. An older send that fails stops:
    /// the newer one sends the latest level.
    latest_send: Arc<AtomicU64>,
}

impl Wiring {
    /// Wiring that sends to `downstream` and takes changes from the peer
    /// `confluence` only.
    #[must_use]
    pub fn new(downstream: Option<String>, confluence: Option<String>) -> Self {
        Self {
            downstream: Arc::new(RwLock::new(downstream)),
            confluence,
            send_lock: Arc::default(),
            latest_send: Arc::default(),
        }
    }

    /// The downstream URL now.
    #[must_use]
    pub fn downstream(&self) -> Option<String> {
        self.downstream
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set_downstream(&self, url: String) {
        *self
            .downstream
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(url);
    }

    /// Whether the peer with endpoint id `peer` can move the downstream.
    #[must_use]
    pub fn may_rewire(&self, peer: &str) -> bool {
        self.confluence.as_deref() == Some(peer)
    }
}

/// A station's downstream: the process that its discharge goes to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, WireShape)]
pub struct Downstream {
    /// `iroh://<id>@<ip:port>` of that process.
    pub url: String,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn core(state: &AppState) -> AutumnResult<Arc<StationCore>> {
    state
        .extension::<StationCore>()
        .ok_or_else(|| AutumnError::service_unavailable_msg("station state is not installed"))
}

fn not_a_station() -> AutumnError {
    AutumnError::not_found_msg("this process is not a gauging station")
}

fn count_reading(state: &AppState) {
    if let Some(cluster) = state.extension::<ClusterHandle>() {
        cluster.counter(BASIN_TOTAL).increment();
    }
}

/// The store, when this station keeps its readings in fleets.
///
/// # Errors
///
/// 503 while the fleets are set but their databases are not open yet.
fn ready_store(state: &AppState) -> AutumnResult<Option<Arc<ReadingStore>>> {
    let Some(storage) = state.extension::<Storage>() else {
        return Ok(None);
    };
    if !storage.wanted() {
        return Ok(None);
    }
    storage.store().map(Some).ok_or_else(|| {
        AutumnError::service_unavailable_msg(format!(
            "the reading store is not ready: {}",
            storage.last_error().unwrap_or_default()
        ))
    })
}

/// Keep a committed level in the fleets. The reading is acknowledged only
/// once both fleets hold it.
async fn keep(store: Option<&ReadingStore>, level: &Level) -> AutumnResult<()> {
    if let Some(store) = store {
        store
            .commit(NewReading {
                stage_cm: level.stage_cm,
                discharge_lps: level.discharge_lps,
                at_ms: level.at_ms,
            })
            .await
            .map_err(|e| AutumnError::service_unavailable_msg(e.to_string()))?;
    }
    Ok(())
}

/// Take one reading: commit it, then show it, count it and send it on.
///
/// The level changes only once the fleets hold the reading, so a failed
/// commit changes nothing. The work runs in its own task: a dropped
/// request cannot stop it between the commit and the change.
///
/// # Errors
///
/// 404 if this process is not a station; 503 if the commit fails.
async fn take_reading(state: &AppState, change: Change) -> AutumnResult<Level> {
    let store = ready_store(state)?;
    let core = core(state)?;
    let state = state.clone();
    let at_ms = now_ms();
    let task = tokio::spawn(async move {
        let level = core
            .record(change, at_ms, |level| async move {
                keep(store.as_deref(), &level).await
            })
            .await?
            .ok_or_else(not_a_station)?;
        count_reading(&state);
        crate::sketches::record_level(&state, &level);
        send_downstream(&state);
        Ok(level)
    });
    task.await
        .map_err(|e| AutumnError::internal_server_error_msg(format!("the reading stopped: {e}")))?
}

wire_client! { name = DownstreamClient, endpoints = [report_flow_endpoint] }

/// Send this station's discharge to the next station downstream.
///
/// The call goes in the background. Sends take turns, and each try reads
/// the URL and the level when its turn comes, so the last report is the
/// latest level at the latest downstream. A failed report is tried again,
/// with a longer pause each time, until [`SEND_DEADLINE`]. A newer send
/// stops an older one, so at most one send tries again at a time.
fn send_downstream(state: &AppState) {
    let Some(wiring) = state.extension::<Wiring>() else {
        return;
    };
    let ticket = wiring.latest_send.fetch_add(1, Ordering::SeqCst) + 1;
    let http = Client::from_state(state);
    let state = state.clone();
    tokio::spawn(async move {
        let end = tokio::time::Instant::now() + SEND_DEADLINE;
        let mut pause = SEND_FIRST_PAUSE;
        loop {
            match try_report(&wiring, ticket, &http, &state).await {
                Tried::Sent | Tried::Superseded | Tried::Nothing => return,
                Tried::Failed => {}
            }
            if tokio::time::Instant::now() + pause >= end {
                tracing::warn!("station: the downstream report failed until the deadline");
                return;
            }
            tokio::time::sleep(pause).await;
            pause = (pause * 2).min(SEND_MAX_PAUSE);
        }
    });
}

/// What one try of a downstream report did.
enum Tried {
    /// The downstream took the report.
    Sent,
    /// A newer send carries the latest level.
    Superseded,
    /// There is no downstream or no level to send.
    Nothing,
    /// The report did not arrive.
    Failed,
}

/// Send the level now, in turn, unless a newer send waits.
async fn try_report(wiring: &Wiring, ticket: u64, http: &Client, state: &AppState) -> Tried {
    let _turn = wiring.send_lock.lock().await;
    if wiring.latest_send.load(Ordering::SeqCst) != ticket {
        return Tried::Superseded;
    }
    // Read the URL in turn: a send after a rewire goes to the new one.
    let Some(url) = wiring.downstream() else {
        return Tried::Nothing;
    };
    let Some(level) = state.extension::<StationCore>().and_then(|c| c.level()) else {
        return Tried::Nothing;
    };
    let client = DownstreamClient::new(url, http.clone());
    let report = FlowReport {
        from: level.station,
        discharge_lps: level.discharge_lps,
    };
    match tokio::time::timeout(SEND_CALL, client.report_flow(report)).await {
        Ok(Ok(_)) => Tried::Sent,
        Ok(Err(err)) => {
            tracing::warn!(error = %err, "station: the downstream report failed; it is tried again");
            Tried::Failed
        }
        Err(_) => {
            tracing::warn!("station: the downstream report timed out; it is tried again");
            Tried::Failed
        }
    }
}

/// The station's current level.
///
/// # Errors
///
/// 404 if this process is not a station.
#[endpoint(service = "station")]
#[get("/level")]
#[public]
pub async fn level(State(state): State<AppState>) -> AutumnResult<Json<Level>> {
    core(&state)?.level().map(Json).ok_or_else(not_a_station)
}

/// Take a discharge report from upstream, commit a reading, and pass the
/// new discharge on.
///
/// # Errors
///
/// 404 if this process is not a station.
#[endpoint(service = "station")]
#[post("/flow")]
#[public]
pub async fn report_flow(
    State(state): State<AppState>,
    Json(report): Json<FlowReport>,
) -> AutumnResult<Json<Level>> {
    let change = Change::Inflow {
        from: report.from,
        discharge_lps: report.discharge_lps,
    };
    take_reading(&state, change).await.map(Json)
}

/// Set the rain on this station, commit a reading, and pass the new
/// discharge on.
///
/// # Errors
///
/// 404 if this process is not a station.
#[endpoint(service = "station")]
#[post("/rain")]
#[public]
pub async fn rain(
    State(state): State<AppState>,
    Json(rain): Json<Rain>,
) -> AutumnResult<Json<Level>> {
    take_reading(&state, Change::Rain { mm: rain.mm })
        .await
        .map(Json)
}

/// This member's view of the cluster and of the basin total.
///
/// # Errors
///
/// 503 if the station state or the cluster is not installed.
#[endpoint(service = "station")]
#[get("/basin")]
#[public]
pub async fn basin(State(state): State<AppState>) -> AutumnResult<Json<BasinView>> {
    let core = core(&state)?;
    let cluster = state
        .extension::<ClusterHandle>()
        .ok_or_else(|| AutumnError::service_unavailable_msg("the cluster is off"))?;
    let members = cluster
        .members()
        .iter()
        .map(|m| format!("{} {}", m.id, m.status))
        .collect();
    Ok(Json(BasinView {
        node: cluster.node_id().to_owned(),
        role: core.role().label().to_owned(),
        total: cluster.counter(BASIN_TOTAL).get(),
        readings: core.readings(),
        members,
    }))
}

/// Move this station's downstream, then send the current level there.
///
/// Only the confluence can call this. After a takeover it points each
/// upstream station at the successor; after a giveback, back at the
/// station's own process.
///
/// # Errors
///
/// 403 if the caller is not the confluence (over the Unix socket too);
/// 400 if the URL is not an `iroh://` URL.
#[endpoint(service = "station")]
#[put("/wiring/downstream")]
#[public]
pub async fn rewire(
    peer: IrohPeer,
    State(state): State<AppState>,
    Json(target): Json<Downstream>,
) -> AutumnResult<Json<Downstream>> {
    let wiring = state
        .extension::<Wiring>()
        .ok_or_else(|| AutumnError::service_unavailable_msg("the wiring is not installed"))?;
    if !wiring.may_rewire(&peer.endpoint_id.to_string()) {
        return Err(AutumnError::forbidden_msg(
            "only the confluence can move a station's downstream",
        ));
    }
    if !target.url.starts_with("iroh://") {
        return Err(AutumnError::bad_request_msg(
            "a downstream must be an iroh:// URL",
        ));
    }
    wiring.set_downstream(target.url.clone());
    tracing::info!(downstream = %target.url, "station: the downstream moved");
    send_downstream(&state);
    Ok(Json(target))
}

/// The endpoint id of the iroh peer that called. Over TCP this is 403.
#[get("/whoami")]
#[public]
pub async fn whoami(peer: IrohPeer) -> String {
    peer.endpoint_id.to_string()
}

/// A request to call one peer's `/whoami` from this station.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, WireShape)]
pub struct Dial {
    /// `iroh://<id>@<ip:port>` of the peer.
    pub url: String,
}

/// What happened when this station called a peer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, WireShape)]
pub struct DialResult {
    /// `true` if the peer answered with a success status.
    pub ok: bool,
    /// The peer's answer, or the client error.
    pub detail: String,
}

/// Call a peer's `/whoami` and report the result.
///
/// The drill uses this for I-3: a call to a peer that this station does
/// not list fails in the iroh client, before any request leaves.
///
/// # Errors
///
/// 400 if the URL is not an `iroh://` URL.
#[endpoint(service = "station")]
#[post("/dial")]
#[public]
pub async fn dial(
    State(state): State<AppState>,
    Json(dial): Json<Dial>,
) -> AutumnResult<Json<DialResult>> {
    if !dial.url.starts_with("iroh://") {
        return Err(AutumnError::bad_request_msg("only iroh:// URLs are dialed"));
    }
    let url = format!("{}/whoami", dial.url.trim_end_matches('/'));
    let result = match Client::from_state(&state).get(url).send().await {
        Ok(resp) => DialResult {
            ok: resp.is_success(),
            detail: resp.text(),
        },
        Err(err) => DialResult {
            ok: false,
            detail: err.to_string(),
        },
    };
    Ok(Json(result))
}

/// A replica bound: every commit to the file after `since_ns` and at or
/// before `through_ns`, under `epoch`, is in the replica.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, WireShape)]
pub struct BoundView {
    /// When this process started to replicate the file, in Unix ns.
    pub since_ns: i64,
    /// The last instant shipped, in Unix ns.
    pub through_ns: i64,
    /// The epoch of the bound. `0`: no ownership.
    pub epoch: u64,
}

impl BoundView {
    fn of(bound: autumn_web::db::fleet_replication::ReplicaBound) -> Option<Self> {
        Some(Self {
            since_ns: crate::store::unix_ns(bound.since())?,
            through_ns: crate::store::unix_ns(bound.through())?,
            epoch: bound.epoch().map_or(0, autumn_web::lock::FencingToken::get),
        })
    }
}

/// One reading and what the replica bound says about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, WireShape)]
pub struct ReadingCoverage {
    /// The reading id. It is unique across takeovers.
    pub id: String,
    /// Stage, in centimetres.
    pub stage_cm: u32,
    /// Discharge, in litres per second.
    pub discharge_lps: u32,
    /// When the station took the reading, in Unix milliseconds.
    pub at_ms: u64,
    /// The epoch of the database that took it.
    pub epoch: u64,
    /// When the commit returned, in Unix ns.
    pub committed_at_ns: Option<i64>,
    /// `covered`, `pending` or `stale`.
    pub coverage: String,
}

/// A station's readings and their coverage (entry 28).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, WireShape)]
pub struct CoverageReport {
    /// The station.
    #[wire(type = "string")]
    pub station: StationSlug,
    /// Whether the readings are in fleets and the databases are open.
    pub ready: bool,
    /// Why the store is not ready, or empty.
    pub detail: String,
    /// Readings in the readings database.
    pub total: u64,
    /// Samples in the hydro database.
    pub hydro_rows: u64,
    /// The bound of the readings database, once a tick proved it.
    pub bound: Option<BoundView>,
    /// The bound of the hydro database, once a ship proved it.
    pub hydro_bound: Option<BoundView>,
    /// The newest readings, oldest first, at most [`COVERAGE_LIMIT`].
    pub readings: Vec<ReadingCoverage>,
}

/// The word for a coverage answer.
#[must_use]
pub const fn coverage_word(coverage: basin::coverage::Coverage) -> &'static str {
    match coverage {
        basin::coverage::Coverage::Covered => "covered",
        basin::coverage::Coverage::Pending => "pending",
        basin::coverage::Coverage::Stale => "stale",
    }
}

fn reading_coverage(store: &ReadingStore, r: &StoredReading) -> ReadingCoverage {
    ReadingCoverage {
        id: r.id.to_string(),
        stage_cm: r.stage_cm,
        discharge_lps: r.discharge_lps,
        at_ms: r.at_ms,
        epoch: r.epoch,
        committed_at_ns: r.committed_at_ns,
        coverage: coverage_word(store.coverage(r)).to_owned(),
    }
}

/// Each reading with its coverage under the current replica bound.
///
/// # Errors
///
/// 404 if this process is not a station; 503 if a database fails.
#[endpoint(service = "station")]
#[get("/coverage")]
#[public]
pub async fn coverage(State(state): State<AppState>) -> AutumnResult<Json<CoverageReport>> {
    let core = core(&state)?;
    let station = core.role().slug().cloned().ok_or_else(not_a_station)?;
    let storage = state.extension::<Storage>();
    let Some(store) = storage.as_ref().and_then(|s| s.store()) else {
        let detail = storage.as_ref().map_or_else(
            || "this station keeps no fleets".to_owned(),
            |s| {
                if s.wanted() {
                    s.last_error()
                        .unwrap_or_else(|| "opening the databases".to_owned())
                } else {
                    "this station keeps no fleets".to_owned()
                }
            },
        );
        return Ok(Json(CoverageReport {
            station,
            ready: false,
            detail,
            total: 0,
            hydro_rows: 0,
            bound: None,
            hydro_bound: None,
            readings: Vec::new(),
        }));
    };
    let unavailable =
        |e: crate::store::StoreError| AutumnError::service_unavailable_msg(e.to_string());
    let all = store.readings().await.map_err(unavailable)?;
    let hydro_rows = store.samples().await.map_err(unavailable)?.len();
    let skip = all.len().saturating_sub(COVERAGE_LIMIT as usize);
    // Each row is judged by the bound at the time of its judgement. Read
    // the reported bounds after that: a bound only grows, so the report
    // never shows a row as covered past its own bound.
    let readings = all[skip..]
        .iter()
        .map(|r| reading_coverage(&store, r))
        .collect();
    let bound = store.bound().and_then(BoundView::of);
    let hydro_bound = store.hydro_bound().and_then(BoundView::of);
    Ok(Json(CoverageReport {
        station,
        ready: true,
        detail: String::new(),
        total: u64::try_from(all.len()).unwrap_or(u64::MAX),
        hydro_rows: u64::try_from(hydro_rows).unwrap_or(u64::MAX),
        bound,
        hydro_bound,
        readings,
    }))
}
