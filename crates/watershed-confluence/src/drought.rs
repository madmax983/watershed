//! Act 3, the drought: reading coverage, the flood, and the takeover.
//!
//! The confluence reads each station's `/coverage` over iroh. A ledger keeps
//! the last coverage of every reading it saw. When a reading goes away, the
//! ledger says how: a reading that was never covered is lost, as the design
//! permits; a reading that was covered is a broken invariant I-7.

use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError, RwLock};

use autumn_web::http::Client;
use autumn_web::prelude::*;
use autumn_web::wire::WireError;
use basin::coverage::Coverage;
use basin::ids::StationSlug;
use basin::lifecycle::StationEvent;
use serde::Serialize;
use watershed_station::api::coverage_endpoint;
use watershed_ui::{CoverageRow, StationCoverage, coverage_panel};

use crate::console::{Console, OwnOrigin, RAIN_MM};
use crate::gauges::{self, CALL_TIMEOUT, StationClient, now_ms};
use crate::plan::Plan;

/// Rain bursts that one press of "Make a flood" puts on each headwater.
pub const FLOOD_BURSTS: u32 = 6;
/// Rows of one station that the panel shows, newest first.
pub const PANEL_ROWS: usize = 12;

wire_client! {
    name = CoverageClient,
    endpoints = [coverage_endpoint]
}

/// One reading as the confluence read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenReading {
    /// The reading id.
    pub id: String,
    /// Stage, in centimetres.
    pub stage_cm: u32,
    /// When the station took it, in Unix milliseconds.
    pub at_ms: u64,
    /// The epoch of the database that took it.
    pub epoch: u64,
    /// The station's coverage answer. `None` for a word the confluence
    /// does not know.
    pub coverage: Option<Coverage>,
}

/// One station's coverage report, as the confluence keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageView {
    /// Whether the station has its reading store open.
    pub ready: bool,
    /// Why the store is not open.
    pub detail: String,
    /// Readings in the station's database.
    pub total: u64,
    /// The epoch of the station's replica bound, once it has one.
    pub epoch: Option<u64>,
    /// The readings in the report, oldest first.
    pub readings: Vec<SeenReading>,
}

impl CoverageView {
    /// True when the report holds every reading of the database. Only a
    /// full report can show that a reading is absent.
    #[must_use]
    pub fn is_full(&self) -> bool {
        u64::try_from(self.readings.len()).is_ok_and(|n| n == self.total)
    }
}

/// The coverage word that the station sends, as a [`Coverage`].
#[must_use]
pub fn parse_coverage(word: &str) -> Option<Coverage> {
    match word {
        "covered" => Some(Coverage::Covered),
        "pending" => Some(Coverage::Pending),
        "stale" => Some(Coverage::Stale),
        _ => None,
    }
}

/// Read one station's coverage. Every field read here is checked at build
/// time.
///
/// # Errors
///
/// Returns the wire error of a failed call.
#[contract_checked(client = CoverageClient)]
pub async fn read_coverage(station: CoverageClient) -> Result<CoverageView, WireError> {
    let report = station.coverage(NoBody).await?;
    let epoch = report.bound.map(|b| b.epoch);
    let readings = report
        .readings
        .into_iter()
        .map(|r| SeenReading {
            id: r.id,
            stage_cm: r.stage_cm,
            at_ms: r.at_ms,
            epoch: r.epoch,
            coverage: parse_coverage(&r.coverage),
        })
        .collect();
    Ok(CoverageView {
        ready: report.ready,
        detail: report.detail,
        total: report.total,
        epoch,
        readings,
    })
}

/// What the ledger knows of one reading.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LedgerRow {
    /// The reading id.
    pub id: String,
    /// Stage, in centimetres.
    pub stage_cm: u32,
    /// When the station took it, in Unix milliseconds.
    pub at_ms: u64,
    /// The epoch of the database that took it.
    pub epoch: u64,
    /// The last coverage word the station gave.
    pub last: String,
    /// Whether the reading is in the last full report.
    pub present: bool,
    /// Whether the station ever said the reading was covered.
    pub ever_covered: bool,
}

impl LedgerRow {
    fn coverage(&self) -> Option<Coverage> {
        if self.present {
            parse_coverage(&self.last)
        } else {
            None
        }
    }
}

/// The coverage history of one station.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Ledger {
    /// Whether the last report had the store open.
    pub ready: bool,
    /// Why the store was not open in the last report.
    pub detail: String,
    /// Readings in the station's database at the last report.
    pub total: u64,
    /// The epoch of the station's replica bound at the last report.
    pub epoch: Option<u64>,
    /// Every reading seen, by id.
    pub readings: BTreeMap<String, LedgerRow>,
    /// Reports read.
    pub reports: u64,
}

impl Ledger {
    /// Record one report. A full report marks each reading it does not
    /// hold as absent; a partial one marks nothing absent.
    pub fn observe(&mut self, view: &CoverageView) {
        self.reports += 1;
        self.ready = view.ready;
        self.detail.clone_from(&view.detail);
        if !view.ready {
            return;
        }
        self.total = view.total;
        self.epoch = view.epoch;
        let full = view.is_full();
        if full {
            for row in self.readings.values_mut() {
                row.present = false;
            }
        }
        for r in &view.readings {
            let word = r.coverage.map_or("unknown", basin_word);
            let row = self
                .readings
                .entry(r.id.clone())
                .or_insert_with(|| LedgerRow {
                    id: r.id.clone(),
                    stage_cm: r.stage_cm,
                    at_ms: r.at_ms,
                    epoch: r.epoch,
                    last: String::new(),
                    present: true,
                    ever_covered: false,
                });
            word.clone_into(&mut row.last);
            row.present = true;
            row.ever_covered |= r.coverage == Some(Coverage::Covered);
        }
    }

    /// Readings that went away and were never covered.
    #[must_use]
    pub fn lost(&self) -> Vec<&LedgerRow> {
        self.readings
            .values()
            .filter(|r| !r.present && !r.ever_covered)
            .collect()
    }

    /// Readings that went away after the station said they were covered.
    /// Not empty means invariant I-7 is broken.
    #[must_use]
    pub fn broken(&self) -> Vec<&LedgerRow> {
        self.readings
            .values()
            .filter(|r| !r.present && r.ever_covered)
            .collect()
    }

    /// Present readings with this coverage word.
    #[must_use]
    pub fn count(&self, word: &str) -> usize {
        self.readings
            .values()
            .filter(|r| r.present && r.last == word)
            .count()
    }
}

const fn basin_word(c: Coverage) -> &'static str {
    watershed_station::api::coverage_word(c)
}

/// Every station's ledger. Installed as an `AppState` extension.
#[derive(Debug, Default)]
pub struct Drought {
    ledgers: RwLock<BTreeMap<StationSlug, Ledger>>,
}

impl Drought {
    /// Record one report of `slug`.
    pub fn observe(&self, slug: &StationSlug, view: &CoverageView) {
        self.ledgers
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(slug.clone())
            .or_default()
            .observe(view);
    }

    /// A copy of every ledger.
    #[must_use]
    pub fn snapshot(&self) -> BTreeMap<StationSlug, Ledger> {
        self.ledgers
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

fn drought(state: &AppState) -> AutumnResult<Arc<Drought>> {
    state
        .extension::<Drought>()
        .ok_or_else(|| AutumnError::service_unavailable_msg("the coverage ledger is not installed"))
}

fn console(state: &AppState) -> AutumnResult<Arc<Console>> {
    state
        .extension::<Console>()
        .ok_or_else(|| AutumnError::service_unavailable_msg("the console is not installed"))
}

fn serving_member<'p>(
    plan: &'p Plan,
    console: &Console,
    slug: &StationSlug,
) -> Option<&'p crate::plan::Member> {
    plan.member(&console.supervisor.served_by(slug))
}

/// Read every station's coverage once, through the process that serves it.
///
/// A restoring station is restored when its store is open. The poll reads
/// each station's generation first, so an answer from a process that
/// stopped serving during the poll restores nothing.
pub async fn poll_coverage(state: &AppState) {
    let (Ok(console), Ok(drought)) = (console(state), drought(state)) else {
        return;
    };
    let plan = console.supervisor.plan().clone();
    let statuses = console.gauges.snapshot();
    let mut tasks = tokio::task::JoinSet::new();
    for station in plan.stations() {
        let Ok(slug) = StationSlug::new(station.name.clone()) else {
            continue;
        };
        let generation = statuses.get(&slug).map(gauges::StationStatus::generation);
        let Some(member) = serving_member(&plan, &console, &slug).cloned() else {
            continue;
        };
        let url = plan.iroh_url(&member);
        let http = Client::from_state(state);
        tasks.spawn(async move {
            let view =
                tokio::time::timeout(CALL_TIMEOUT, read_coverage(CoverageClient::new(url, http)))
                    .await
                    .ok()
                    .and_then(Result::ok);
            (slug, generation, view)
        });
    }
    while let Some(Ok((slug, generation, view))) = tasks.join_next().await {
        let Some(view) = view else {
            continue;
        };
        drought.observe(&slug, &view);
        if let Some(generation) = generation {
            let now = now_ms();
            console.gauges.update(&slug, |s| {
                s.observe_store(generation, view.ready, now);
            });
        }
    }
}

fn clock(ms: u64) -> String {
    let secs = ms / 1000;
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        (secs / 3600) % 24,
        (secs / 60) % 60,
        secs % 60,
        ms % 1000
    )
}

/// The panel view of one station.
#[must_use]
pub fn station_coverage(
    slug: StationSlug,
    served_by: Option<String>,
    ledger: &Ledger,
) -> StationCoverage {
    let mut rows: Vec<&LedgerRow> = ledger.readings.values().collect();
    rows.sort_by(|a, b| b.at_ms.cmp(&a.at_ms).then_with(|| b.id.cmp(&a.id)));
    StationCoverage {
        slug,
        served_by,
        ready: ledger.ready,
        rows: rows
            .into_iter()
            .take(PANEL_ROWS)
            .map(|r| CoverageRow {
                id: r.id.clone(),
                at: clock(r.at_ms),
                stage_cm: r.stage_cm,
                coverage: r.coverage(),
            })
            .collect(),
        lost: ledger.lost().len(),
        broken: ledger.broken().len(),
    }
}

fn panel_view(console: &Console, drought: &Drought) -> Vec<StationCoverage> {
    let ledgers = drought.snapshot();
    console
        .river
        .topo_order()
        .iter()
        .map(|slug| {
            let by = console.supervisor.served_by(slug);
            let served_by = (by != slug.as_str()).then_some(by);
            let ledger = ledgers.get(slug).cloned().unwrap_or_default();
            station_coverage(slug.clone(), served_by, &ledger)
        })
        .collect()
}

/// The coverage panel of the console.
#[must_use]
pub fn panel(state: &AppState) -> Markup {
    match (console(state), drought(state)) {
        (Ok(console), Ok(drought)) => coverage_panel(&panel_view(&console, &drought)),
        _ => coverage_panel(&[]),
    }
}

/// The coverage panel fragment that the console polls.
///
/// # Errors
///
/// 503 before the console is installed.
#[get("/console/coverage")]
#[public]
pub async fn console_coverage(State(state): State<AppState>) -> AutumnResult<Markup> {
    let console = console(&state)?;
    let drought = drought(&state)?;
    Ok(coverage_panel(&panel_view(&console, &drought)))
}

/// Put [`FLOOD_BURSTS`] bursts of rain on every headwater, through the
/// process that serves it. Each burst commits one reading.
///
/// # Errors
///
/// 403 from another origin; 503 before the console is installed.
#[post("/console/flood")]
#[public]
pub async fn console_flood(
    _from: OwnOrigin,
    State(state): State<AppState>,
) -> AutumnResult<Markup> {
    let console = console(&state)?;
    let drought = drought(&state)?;
    let plan = console.supervisor.plan().clone();
    for _ in 0..FLOOD_BURSTS {
        for slug in console.river.headwaters() {
            let Some(member) = serving_member(&plan, &console, slug) else {
                continue;
            };
            let client = StationClient::new(plan.iroh_url(member), Client::from_state(&state));
            let sent = tokio::time::timeout(CALL_TIMEOUT, gauges::send_rain(client, RAIN_MM)).await;
            if !matches!(sent, Ok(Ok(_))) {
                tracing::warn!(
                    station = slug.as_str(),
                    "console: flood did not reach the station"
                );
            }
        }
    }
    Ok(coverage_panel(&panel_view(&console, &drought)))
}

fn station_slug(console: &Console, slug: &str) -> AutumnResult<StationSlug> {
    StationSlug::new(slug)
        .ok()
        .filter(|s| console.river.spec(s).is_some())
        .ok_or_else(|| AutumnError::not_found_msg(format!("no station named {slug}")))
}

/// A supervisor operation that moves a station between processes.
#[derive(Debug, Clone, Copy)]
enum Handover {
    Takeover,
    Giveback,
}

/// Run `op` to its end, then mark the station restoring.
///
/// The operation runs in its own task. When the client goes away, the
/// server drops the handler, but not the task: a takeover or a giveback
/// never stops half way. The answer comes once the new process serves
/// the station; the rewire of the stations upstream goes on after it.
async fn handover(console: Arc<Console>, station: StationSlug, op: Handover) -> AutumnResult<()> {
    tokio::spawn(async move {
        let sup = &console.supervisor;
        match op {
            Handover::Takeover => sup.takeover(&station).await,
            Handover::Giveback => sup.giveback(&station).await,
        }
        .map_err(conflict)?;
        let now = now_ms();
        console.gauges.update(&station, |s| {
            s.apply(StationEvent::Killed, now);
            s.apply(StationEvent::RestoreStarted, now);
        });
        Ok(())
    })
    .await
    .map_err(|err| {
        AutumnError::internal_server_error_msg(format!("the {op:?} task failed: {err}"))
    })?
}

/// Kill a station with SIGKILL and let the standby take it over.
///
/// # Errors
///
/// 403 from another origin; 404 for an unknown station; 409 if the
/// supervisor refuses. A refused takeover kills nothing.
#[post("/console/stations/{slug}/takeover")]
#[public]
pub async fn console_takeover(
    _from: OwnOrigin,
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> AutumnResult<Markup> {
    let console = console(&state)?;
    let drought = drought(&state)?;
    let station = station_slug(&console, &slug)?;
    handover(Arc::clone(&console), station, Handover::Takeover).await?;
    Ok(coverage_panel(&panel_view(&console, &drought)))
}

/// Give a station back from the standby to its own process.
///
/// # Errors
///
/// 403 from another origin; 404 for an unknown station; 409 if the
/// supervisor refuses.
#[post("/console/stations/{slug}/giveback")]
#[public]
pub async fn console_giveback(
    _from: OwnOrigin,
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> AutumnResult<Markup> {
    let console = console(&state)?;
    let drought = drought(&state)?;
    let station = station_slug(&console, &slug)?;
    handover(Arc::clone(&console), station, Handover::Giveback).await?;
    Ok(coverage_panel(&panel_view(&console, &drought)))
}

fn conflict(err: impl std::fmt::Display) -> AutumnError {
    AutumnError::conflict_msg(err.to_string())
}

/// One station's coverage, as the drill reads it.
#[derive(Debug, Serialize)]
pub struct StationReport {
    /// The process that serves the station now.
    pub served_by: String,
    /// The ledger.
    #[serde(flatten)]
    pub ledger: Ledger,
    /// Ids of readings that went away and were never covered.
    pub lost: Vec<String>,
    /// Ids of readings that went away after they were covered (I-7).
    pub broken: Vec<String>,
}

/// Every station's coverage ledger as JSON.
///
/// # Errors
///
/// 503 before the console is installed.
#[get("/api/coverage")]
#[public]
pub async fn api_coverage(
    State(state): State<AppState>,
) -> AutumnResult<Json<BTreeMap<String, StationReport>>> {
    let console = console(&state)?;
    let drought = drought(&state)?;
    Ok(Json(
        drought
            .snapshot()
            .into_iter()
            .map(|(slug, ledger)| {
                let lost = ledger.lost().iter().map(|r| r.id.clone()).collect();
                let broken = ledger.broken().iter().map(|r| r.id.clone()).collect();
                (
                    slug.as_str().to_owned(),
                    StationReport {
                        served_by: console.supervisor.served_by(&slug),
                        ledger,
                        lost,
                        broken,
                    },
                )
            })
            .collect(),
    ))
}
