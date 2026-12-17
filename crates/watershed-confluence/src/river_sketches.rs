//! Act 5 at the confluence: what the river carried.
//!
//! The confluence reads every station's sketches over iroh, merges them,
//! and shows each answer beside the exact answer from the records. It
//! reads on request, not in the poll loop, because a snapshot carries the
//! record.

mod report;

use std::time::Duration;

use autumn_web::http::Client;
use autumn_web::prelude::*;
use autumn_web::wire::WireError;
use serde::Deserialize;
use watershed_station::sketches::{
    BatchReceipt, Reading, ReadingBatch, SketchSnapshot, record_readings_endpoint,
    sketches_endpoint,
};

use crate::console::Console;
use crate::plan::{Member, Plan};

pub use report::{
    DistinctLine, FREQUENCY_ROWS, FrequencyLine, FrequencyRow, HITTER_MERGE, HitterCheck,
    HitterLine, LISTED_PAIR, MAX_PAIR_NOTES, MembershipLine, NotePair, NotesLine, PROBES,
    RiverReport, SAMPLE_BOUND, SAMPLE_MERGE, SampleLine, StageLine, StageRow, StationLine,
    river_report,
};

/// How long the confluence waits for one station's sketches. A snapshot
/// carries the record, so it is larger than a level.
pub const SKETCH_TIMEOUT: Duration = Duration::from_secs(10);

wire_client! {
    name = SketchClient,
    endpoints = [sketches_endpoint, record_readings_endpoint]
}

/// Read one station's sketches.
///
/// # Errors
///
/// Returns the wire error of a failed call.
#[contract_checked(client = SketchClient)]
pub async fn read_sketches(station: SketchClient) -> Result<SketchSnapshot, WireError> {
    station.sketches(NoBody).await
}

/// Send a logger batch to one station.
///
/// # Errors
///
/// Returns the wire error of a failed call.
#[contract_checked(client = SketchClient)]
pub async fn send_readings(
    station: SketchClient,
    readings: Vec<Reading>,
) -> Result<BatchReceipt, WireError> {
    station.record_readings(ReadingBatch { readings }).await
}

fn console(state: &AppState) -> AutumnResult<std::sync::Arc<Console>> {
    state
        .extension::<Console>()
        .ok_or_else(|| AutumnError::service_unavailable_msg("the console is not installed"))
}

fn client(state: &AppState, plan: &Plan, member: &Member) -> SketchClient {
    SketchClient::new(plan.iroh_url(member), Client::from_state(state))
}

/// The process that serves `station` now: the standby after a takeover.
fn serving<'p>(plan: &'p Plan, console: &Console, station: &'p Member) -> &'p Member {
    station
        .slug()
        .and_then(|slug| plan.member(&console.supervisor.served_by(slug)))
        .unwrap_or(station)
}

/// Read every station, through the process that serves it, and build the
/// report. A station that does not answer in time is listed as missing.
///
/// # Errors
///
/// 503 before the console is installed; 502 when a snapshot does not
/// decode.
pub async fn collect(state: &AppState) -> AutumnResult<RiverReport> {
    let console = console(state)?;
    let plan = console.supervisor.plan().clone();
    let mut tasks = tokio::task::JoinSet::new();
    for member in plan.stations() {
        let station = client(state, &plan, serving(&plan, &console, member));
        let name = member.name.clone();
        tasks.spawn(async move {
            let snap = tokio::time::timeout(SKETCH_TIMEOUT, read_sketches(station)).await;
            (name, snap.ok().and_then(Result::ok))
        });
    }
    let (mut snaps, mut missing) = (Vec::new(), Vec::new());
    while let Some(joined) = tasks.join_next().await {
        match joined {
            Ok((_, Some(snap))) => snaps.push(snap),
            Ok((name, None)) => missing.push(name),
            Err(err) => tracing::warn!(error = %err, "sketches: a read task failed"),
        }
    }
    snaps.sort_by(|a, b| a.station.cmp(&b.station));
    missing.sort();
    let mut report = river_report(&snaps).map_err(|err| {
        AutumnError::internal_server_error_msg(format!("a station sent bad sketches: {err}"))
    })?;
    report.within &= missing.is_empty();
    report.missing = missing;
    Ok(report)
}

/// The merged sketches beside the exact answers, as JSON.
///
/// # Errors
///
/// 503 before the console is installed; 500 when a snapshot does not
/// decode.
#[get("/api/sketches")]
#[public]
pub async fn api_sketches(State(state): State<AppState>) -> AutumnResult<Json<RiverReport>> {
    Ok(Json(collect(&state).await?))
}

/// A logger batch for one station, sent through the console.
#[derive(Debug, Deserialize)]
pub struct StationBatch {
    /// The station, by name.
    pub station: String,
    /// The readings.
    pub readings: Vec<Reading>,
}

/// Send a logger batch to one station, through the process that serves
/// it, and return its receipt.
///
/// # Errors
///
/// 403 from another origin; 404 for an unknown station; 502 if the station
/// does not answer or refuses the batch.
#[post("/api/sketches/readings")]
#[public]
pub async fn api_sketch_readings(
    _from: crate::console::OwnOrigin,
    State(state): State<AppState>,
    Json(batch): Json<StationBatch>,
) -> AutumnResult<Json<BatchReceipt>> {
    let console = console(&state)?;
    let plan = console.supervisor.plan().clone();
    let member = plan
        .stations()
        .find(|m| m.name == batch.station)
        .ok_or_else(|| AutumnError::not_found_msg(format!("no station named {}", batch.station)))?;
    let station = client(&state, &plan, serving(&plan, &console, member));
    let receipt = tokio::time::timeout(SKETCH_TIMEOUT, send_readings(station, batch.readings))
        .await
        .map_err(|_| AutumnError::service_unavailable_msg("the station did not answer"))??;
    Ok(Json(receipt))
}

const fn yes_no(ok: bool) -> &'static str {
    if ok { "within" } else { "OUT OF BOUND" }
}

fn panel(r: &RiverReport) -> Markup {
    html! {
        main class="sketches" {
            h1 { "What the river carried" }
            p { (r.readings) " readings from " (r.stations.len()) " stations. R8: " (yes_no(r.within)) "." }
            @if !r.missing.is_empty() {
                p { "Missing: " (r.missing.join(", ")) }
            }
            table {
                thead { tr { th { "sketch" } th { "answer" } th { "exact" } th { "bound" } th { "check" } th { "merged = stream" } } }
                tbody {
                    tr {
                        td { "HyperLogLog: distinct discharges" }
                        td { (r.distinct.estimate) } td { (r.distinct.exact) }
                        td { "± " (format!("{:.1}", r.distinct.bound)) }
                        td { (yes_no(r.distinct.within)) } td { (r.distinct.merged_equals_stream) }
                    }
                    @for row in &r.frequency.rows {
                        tr {
                            td { "Count-Min: stage " (row.stage_cm) " cm" }
                            td { (row.estimate) } td { (row.exact) }
                            td { "+" (r.frequency.error_bound) }
                            td { (yes_no(r.frequency.within)) } td { (r.frequency.merged_equals_stream) }
                        }
                    }
                    tr {
                        td { "Bloom: fresh ids reported seen" }
                        td { (r.membership.probe_hits) " of " (r.membership.probes) }
                        td { "0 (" (r.membership.false_negatives) " false negatives)" }
                        td { "≤ " (r.membership.allowed_hits) }
                        td { (yes_no(r.membership.within)) } td { (r.membership.merged_equals_stream) }
                    }
                    @for row in &r.stage.rows {
                        tr {
                            td { "DdSketch: stage p" (format!("{:.0}", row.q * 100.0)) }
                            td { (format!("{:.1}", row.estimate_cm)) } td { (format!("{:.1}", row.exact_cm)) }
                            td { "± " (r.stage.relative_accuracy * 100.0) " % of stage + " (r.stage.offset_cm) }
                            td { (yes_no(row.within)) } td { (r.stage.merged_equals_stream) }
                        }
                    }
                    @for row in r.hitters.rows.iter().take(5) {
                        tr {
                            td { "Space-Saving: " (row.discharge_lps) " l/s" }
                            td { (row.lower) " to " (row.upper) } td { (row.exact) }
                            td { "no merge" } td { (yes_no(row.within)) } td { "n/a" }
                        }
                    }
                    tr {
                        td { "Reservoir: samples" } td { "per station" } td { "-" }
                        td { (r.samples.bound) } td { (yes_no(r.samples.within)) } td { "n/a (random)" }
                    }
                    @for pair in &r.notes.pairs {
                        tr {
                            td { "MinHash: " (pair.a) " ~ " (pair.b) @if pair.near_duplicate { " (near duplicate)" } }
                            td { (format!("{:.2}", pair.estimate)) } td { (format!("{:.2}", pair.exact)) }
                            td { "± " (format!("{:.2}", r.notes.bound)) }
                            td { (yes_no(pair.within)) } td { (r.notes.merged_equals_stream) }
                        }
                    }
                }
            }
            h2 { "Replays flagged by the Bloom filter" }
            ul {
                @for s in &r.stations {
                    li { (s.station) ": " (s.readings) " readings, " (s.replays) " replays flagged" }
                }
            }
        }
    }
}

/// The console panel: each merged answer beside the exact one.
///
/// # Errors
///
/// 503 before the console is installed.
#[get("/console/sketches")]
#[public]
pub async fn console_sketches(State(state): State<AppState>) -> AutumnResult<Markup> {
    let report = collect(&state).await?;
    Ok(watershed_ui::shell("Watershed sketches", panel(&report)).render(&autumn_ui::Unhashed))
}
