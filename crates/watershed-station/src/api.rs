//! The station's wire endpoints. Peers reach them only over iroh.
//!
//! `Level` is the contract that Act 6 breaks: the `canary` feature stops the
//! station from sending `stage_cm`.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use autumn_web::cluster::ClusterHandle;
use autumn_web::http::Client;
use autumn_web::iroh::IrohPeer;
use autumn_web::prelude::*;
use basin::ids::StationSlug;
use serde::{Deserialize, Serialize};

use crate::core::StationCore;

/// Name of the cluster counter that holds the basin total.
pub const BASIN_TOTAL: &str = "basin_readings";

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
    /// `iroh://<id>@<ip:port>` of the downstream station. `None` at the mouth.
    pub downstream: Option<String>,
    /// One report at a time, so reports cannot arrive out of order.
    pub send_lock: Arc<tokio::sync::Mutex<()>>,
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

wire_client! { name = DownstreamClient, endpoints = [report_flow_endpoint] }

/// Send this station's discharge to the next station downstream.
///
/// The call goes in the background. Sends take turns, and each send reads
/// the level when its turn comes, so the last report is the latest level.
/// A failure is logged; the next reading sends the level again.
fn send_downstream(state: &AppState) {
    let Some(wiring) = state.extension::<Wiring>() else {
        return;
    };
    let Some(url) = wiring.downstream.clone() else {
        return;
    };
    let client = DownstreamClient::new(url, Client::from_state(state));
    let state = state.clone();
    tokio::spawn(async move {
        let _turn = wiring.send_lock.lock().await;
        let Some(level) = state.extension::<StationCore>().and_then(|c| c.level()) else {
            return;
        };
        let report = FlowReport {
            from: level.station,
            discharge_lps: level.discharge_lps,
        };
        if let Err(err) = client.report_flow(report).await {
            tracing::warn!(error = %err, "station: the downstream report failed");
        }
    });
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
    let level = core(&state)?
        .inflow(report.from, report.discharge_lps, now_ms())
        .ok_or_else(not_a_station)?;
    count_reading(&state);
    crate::sketches::record_level(&state, &level);
    send_downstream(&state);
    Ok(Json(level))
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
    let level = core(&state)?
        .rain(rain.mm, now_ms())
        .ok_or_else(not_a_station)?;
    count_reading(&state);
    crate::sketches::record_level(&state, &level);
    send_downstream(&state);
    Ok(Json(level))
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
