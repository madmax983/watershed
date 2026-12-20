//! The console: the map, the controls, and the JSON the drill reads.

pub mod own_origin;

pub use own_origin::OwnOrigin;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant, SystemTime};

use autumn_web::cluster::ClusterHandle;
use autumn_web::http::Client;
use autumn_web::prelude::*;
use basin::ids::StationSlug;
use basin::lifecycle::{StationEvent, StationState};
use basin::river::River;
use http::{HeaderMap, HeaderValue};
use serde::{Deserialize, Serialize};
use watershed_station::api::{BASIN_TOTAL, DialResult};
use watershed_ui::{MapView, StandbyHealth, StandbyView, console_page, river_map};

use crate::gauges::{self, CALL_TIMEOUT, Gauges, Membership, StationClient, StationStatus, now_ms};
use crate::plan::{Member, Pacing, Plan};
use crate::supervisor::Supervisor;

/// How often the console polls every station.
pub const POLL_EVERY: Duration = Duration::from_millis(500);
/// Rain that one press of "Make it rain" puts on each headwater, in mm.
pub const RAIN_MM: u32 = 5;
/// The log text of an iroh allow-list refusal.
pub const REFUSAL_TEXT: &str = "not on the allow-list";
const STANDBY_RECENT_FOR: Duration = Duration::from_secs(5);
const FLY_GAUGE_POLL: Duration = Duration::from_secs(3);
const FLY_COVERAGE_POLL: Duration = Duration::from_secs(6);
const FLY_STANDBY_RECENT_FOR: Duration = Duration::from_secs(15);

/// The API reports the latest poll. The map also shows a recent answer
/// while it retries, without claiming the standby currently answers.
#[derive(Debug, Default)]
struct StandbyPoll {
    latest: Option<Membership>,
    last_answer: Option<(Instant, usize)>,
    checked: bool,
}

impl StandbyPoll {
    const fn observe(&mut self, response: Option<Membership>, now: Instant) {
        if let Some(membership) = &response {
            self.last_answer = Some((now, membership.members));
        }
        self.latest = response;
        self.checked = true;
    }

    fn health(&self, now: Instant, pacing: Pacing) -> StandbyHealth {
        let recent_for = match pacing {
            Pacing::Local => STANDBY_RECENT_FOR,
            Pacing::SharedCpu => FLY_STANDBY_RECENT_FOR,
        };
        match self.last_answer {
            Some((at, members)) if now.saturating_duration_since(at) < recent_for => {
                if self.latest.is_some() {
                    StandbyHealth::Answering(members)
                } else {
                    StandbyHealth::Retrying(members)
                }
            }
            _ if self.checked => StandbyHealth::Unreachable,
            _ => StandbyHealth::Checking,
        }
    }
}

#[cfg(test)]
mod standby_poll_tests {
    use super::*;

    #[test]
    fn a_missed_probe_retains_only_recent_information() {
        let now = Instant::now();
        let mut poll = StandbyPoll::default();
        assert_eq!(poll.health(now, Pacing::Local), StandbyHealth::Checking);
        let answer = Membership {
            total: 0,
            members: 8,
            readings: 0,
        };
        poll.observe(Some(answer.clone()), now);
        assert_eq!(poll.health(now, Pacing::Local), StandbyHealth::Answering(8));
        poll.observe(None, now + CALL_TIMEOUT);
        assert_eq!(
            poll.health(now + CALL_TIMEOUT, Pacing::Local),
            StandbyHealth::Retrying(8)
        );
        assert!(poll.latest.is_none());
        let expired = now + STANDBY_RECENT_FOR;
        assert_eq!(
            poll.health(expired, Pacing::Local),
            StandbyHealth::Unreachable
        );
        assert_eq!(
            poll.health(expired, Pacing::SharedCpu),
            StandbyHealth::Retrying(8)
        );
        assert_eq!(
            poll.health(now + FLY_STANDBY_RECENT_FOR, Pacing::SharedCpu),
            StandbyHealth::Unreachable
        );
        poll.observe(Some(answer), expired);
        assert_eq!(
            poll.health(expired, Pacing::Local),
            StandbyHealth::Answering(8)
        );
    }
}

/// Everything the console needs. Installed as an `AppState` extension.
#[derive(Debug)]
pub struct Console {
    /// The process supervisor.
    pub supervisor: Arc<Supervisor>,
    /// The river.
    pub river: River,
    /// The last poll of each station.
    pub gauges: Gauges,
    standby: RwLock<StandbyPoll>,
    refusals: Mutex<RefusalLogs>,
}

impl Console {
    /// A console for the basin that `supervisor` runs.
    #[must_use]
    pub fn new(supervisor: Arc<Supervisor>, river: River) -> Self {
        let gauges = Gauges::new(river.topo_order().iter().cloned());
        Self {
            supervisor,
            river,
            gauges,
            standby: RwLock::new(StandbyPoll::default()),
            refusals: Mutex::default(),
        }
    }

    fn plan(&self) -> &Plan {
        self.supervisor.plan()
    }
}

fn console(state: &AppState) -> AutumnResult<Arc<Console>> {
    state
        .extension::<Console>()
        .ok_or_else(|| AutumnError::service_unavailable_msg("the console is not installed"))
}

fn client(state: &AppState, plan: &Plan, member: &Member) -> StationClient {
    StationClient::new(plan.iroh_url(member), Client::from_state(state))
}

async fn within<T>(fut: impl Future<Output = Result<T, autumn_web::wire::WireError>>) -> Option<T> {
    tokio::time::timeout(CALL_TIMEOUT, fut).await.ok()?.ok()
}

/// Poll every station once.
///
/// First, a station whose process exited on its own goes dry. A station
/// that never listens does not answer a poll, so without this it would
/// stay starting.
pub async fn poll_once(state: &AppState) {
    poll_stations(state, true).await;
}

async fn poll_stations(state: &AppState, with_coverage: bool) {
    let Ok(console) = console(state) else {
        return;
    };
    for exited in console.supervisor.reap_exited().await {
        if let Some(station) = exited.station {
            let now = now_ms();
            console
                .gauges
                .update(&station, |s| s.apply(StationEvent::Killed, now));
        }
    }
    let plan = console.plan().clone();
    let mut tasks = tokio::task::JoinSet::new();
    for member in plan.stations().cloned() {
        let state = state.clone();
        let plan = plan.clone();
        // After a takeover the standby serves the station (Act 3).
        let serving = member
            .slug()
            .and_then(|slug| plan.member(&console.supervisor.served_by(slug)))
            .cloned()
            .unwrap_or_else(|| member.clone());
        tasks.spawn(async move {
            let gauge = within(gauges::read_gauge(client(&state, &plan, &serving))).await;
            let membership = within(gauges::read_membership(client(&state, &plan, &serving))).await;
            (member, gauge, membership)
        });
    }
    if let Some(standby) = plan.member("standby").cloned() {
        let view = within(gauges::read_membership(client(state, &plan, &standby))).await;
        console
            .standby
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .observe(view, Instant::now());
    }
    if with_coverage {
        crate::drought::poll_coverage(state).await;
    }
    let now = now_ms();
    while let Some(Ok((member, gauge, membership))) = tasks.join_next().await {
        let Ok(slug) = StationSlug::new(member.name) else {
            continue;
        };
        console.gauges.update(&slug, |status| {
            status.observe(gauge.map(|g| (g, membership)), now);
        });
    }
}

/// Poll until the process stops, at the rate set by the basin plan.
pub async fn poll_forever(state: AppState) {
    let Ok(console) = console(&state) else {
        return;
    };
    match console.plan().pacing() {
        Pacing::Local => poll_at(&state, POLL_EVERY, poll_once).await,
        Pacing::SharedCpu => {
            // Keep the gauge and standby checks independent of coverage I/O.
            tokio::join!(
                poll_at(&state, FLY_GAUGE_POLL, async |state| {
                    poll_stations(state, false).await;
                }),
                poll_at(&state, FLY_COVERAGE_POLL, crate::drought::poll_coverage),
            );
        }
    }
}

async fn poll_at(state: &AppState, every: Duration, poll: impl AsyncFn(&AppState)) {
    let mut tick = tokio::time::interval(every);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        poll(state).await;
    }
}

fn clock(ms: u64) -> String {
    let secs = ms / 1000;
    format!(
        "{:02}:{:02}:{:02}",
        (secs / 3600) % 24,
        (secs / 60) % 60,
        secs % 60
    )
}

/// The map as the console shows it now.
fn map_view(state: &AppState, console: &Console) -> MapView {
    let mut map = MapView::of_river(&console.river, StationState::Starting);
    let statuses = console.gauges.snapshot();
    for station in &mut map.stations {
        if let Some(status) = statuses.get(&station.slug) {
            station.state = status.state;
            station.discharge_lps = status.gauge.as_ref().map_or(0, |g| g.discharge_lps);
            station.since = status.since_ms.map(clock);
        }
    }
    if let Some(cluster) = state.extension::<ClusterHandle>() {
        map.total = cluster.counter(BASIN_TOTAL).get();
        map.members = format!("{} members in the cluster", cluster.members().len());
    }
    if console.plan().member("standby").is_some() {
        map.standby = Some(standby_view(console));
    }
    map
}

/// The standby as the console shows it: what it sees, and what it serves.
fn standby_view(console: &Console) -> StandbyView {
    let health = console
        .standby
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .health(Instant::now(), console.plan().pacing());
    let serving = console
        .river
        .topo_order()
        .iter()
        .find(|slug| console.supervisor.served_by(slug) == "standby")
        .cloned();
    StandbyView { health, serving }
}

fn page(title: &str, body: Markup) -> Markup {
    watershed_ui::shell(title, body).render(&autumn_ui::Unhashed)
}

/// The console page.
///
/// # Errors
///
/// 503 before the console is installed.
#[get("/console")]
#[public]
pub async fn console_index(State(state): State<AppState>) -> AutumnResult<Markup> {
    let console = console(&state)?;
    // The coverage panel polls itself (Act 3).
    let body = PreEscaped(format!(
        "{}{}",
        console_page(&map_view(&state, &console)).into_string(),
        crate::drought::panel(&state).into_string()
    ));
    Ok(page("Watershed console", body))
}

/// The map fragment that the console polls.
///
/// # Errors
///
/// 503 before the console is installed.
#[get("/console/map")]
#[public]
pub async fn console_map(State(state): State<AppState>) -> AutumnResult<Markup> {
    let console = console(&state)?;
    Ok(river_map(&map_view(&state, &console)))
}

fn station_slug(console: &Console, slug: &str) -> AutumnResult<StationSlug> {
    StationSlug::new(slug)
        .ok()
        .filter(|s| console.river.spec(s).is_some())
        .ok_or_else(|| AutumnError::not_found_msg(format!("no station named {slug}")))
}

fn refused(err: impl std::fmt::Display) -> AutumnError {
    AutumnError::conflict_msg(err.to_string())
}

/// Kill, freeze, thaw or restart one station.
///
/// The action and its gauge event run in their own task. When the client
/// goes away, the server drops the handler, but not the task: a station
/// that thaws never stays frozen on the map.
///
/// # Errors
///
/// 403 from another origin; 404 for an unknown station or action; 409 if
/// the process refuses.
#[post("/console/stations/{slug}/{action}")]
#[public]
pub async fn console_action(
    _from: OwnOrigin,
    State(state): State<AppState>,
    Path((slug, action)): Path<(String, String)>,
) -> AutumnResult<Markup> {
    let console = console(&state)?;
    let station = station_slug(&console, &slug)?;
    if !matches!(action.as_str(), "kill" | "freeze" | "thaw" | "restart") {
        return Err(AutumnError::not_found_msg(format!(
            "no action named {action}"
        )));
    }
    let task = {
        let console = Arc::clone(&console);
        tokio::spawn(async move {
            let sup = &console.supervisor;
            let name = station.as_str();
            let event = match action.as_str() {
                "kill" => sup.kill(name).await.map(|()| StationEvent::Killed),
                "freeze" => sup.freeze(name).await.map(|()| StationEvent::Freeze),
                "thaw" => sup.thaw(name).await.map(|()| StationEvent::Thaw),
                _ => sup.start(name).await.map(|()| StationEvent::RestoreStarted),
            }
            .map_err(refused)?;
            let now = now_ms();
            console.gauges.update(&station, |s| s.apply(event, now));
            Ok::<(), AutumnError>(())
        })
    };
    task.await.map_err(|err| {
        AutumnError::internal_server_error_msg(format!("the station action failed: {err}"))
    })??;
    Ok(river_map(&map_view(&state, &console)))
}

/// Start the stranger: a process that no member lists.
///
/// # Errors
///
/// 403 from another origin; 409 if the process does not start.
#[post("/console/stranger")]
#[public]
pub async fn console_stranger(
    _from: OwnOrigin,
    State(state): State<AppState>,
) -> AutumnResult<Markup> {
    let console = console(&state)?;
    console
        .supervisor
        .start("stranger")
        .await
        .map_err(refused)?;
    Ok(river_map(&map_view(&state, &console)))
}

/// Put [`RAIN_MM`] of rain on every headwater.
///
/// # Errors
///
/// 403 from another origin; 503 before the console is installed.
#[post("/console/rain")]
#[public]
pub async fn console_rain(
    _from: OwnOrigin,
    State(state): State<AppState>,
) -> AutumnResult<(HeaderMap, Markup)> {
    let console = console(&state)?;
    let headers = rain_headwaters(&state, &console, 1).await;
    Ok((headers, river_map(&map_view(&state, &console))))
}

/// Send rain to each headwater. Report unconfirmed writes in a response
/// header. The fragment still shows the basin after partial success.
pub(crate) async fn rain_headwaters(state: &AppState, console: &Console, bursts: u32) -> HeaderMap {
    let plan = console.plan().clone();
    let mut confirmed = false;
    let mut missed = false;
    for _ in 0..bursts {
        for slug in console.river.headwaters() {
            if let Some(member) = plan.member(&console.supervisor.served_by(slug))
                && within(gauges::send_rain(client(state, &plan, member), RAIN_MM))
                    .await
                    .is_some()
            {
                confirmed = true;
            } else {
                missed = true;
                tracing::warn!(
                    station = slug.as_str(),
                    "console: station did not confirm rain"
                );
            }
        }
    }
    let mut headers = HeaderMap::new();
    if missed {
        let warning = if confirmed {
            "Some headwaters did not confirm the readings."
        } else {
            "No headwater confirmed the readings."
        };
        headers.insert(
            "x-watershed-action-warning",
            HeaderValue::from_static(warning),
        );
    }
    headers
}

/// What the drill reads.
#[derive(Debug, Serialize)]
pub struct BasinReport {
    /// The basin total the confluence sees.
    pub total: u64,
    /// Members the confluence sees, as `node status`.
    pub members: Vec<String>,
    /// Each station.
    pub stations: BTreeMap<String, StationStatus>,
    /// The standby's cluster view.
    pub standby: Option<Membership>,
    /// Whether the stranger runs.
    pub stranger_running: bool,
    /// Allow-list refusals of the stranger, per member log.
    pub refusals: BTreeMap<String, usize>,
}

/// Count each member's allow-list refusals of the stranger.
///
/// Autumn has no metric for this. The refusal is a debug log line with the
/// peer id, so the console counts the lines.
#[must_use]
pub fn count_refusals(plan: &Plan) -> BTreeMap<String, usize> {
    RefusalLogs::default().count(plan)
}

#[derive(Debug, Default)]
struct RefusalLogs(BTreeMap<PathBuf, RefusalLog>);

#[derive(Debug)]
struct RefusalLog {
    file_stamp: (u64, SystemTime),
    count: usize,
}

impl RefusalLogs {
    fn count(&mut self, plan: &Plan) -> BTreeMap<String, usize> {
        let stranger = &plan.stranger().id;
        plan.members()
            .iter()
            .filter_map(|member| {
                let count = self.count_file(&plan.log_path(member), stranger)?;
                Some((member.name.clone(), count))
            })
            .collect()
    }

    fn count_file(&mut self, path: &std::path::Path, stranger: &str) -> Option<usize> {
        let Ok(metadata) = path.metadata() else {
            self.0.remove(path);
            return None;
        };
        let file_stamp = metadata.modified().ok().map(|time| (metadata.len(), time));
        if let Some(cached) = self.0.get(path)
            && Some(cached.file_stamp) == file_stamp
        {
            return Some(cached.count);
        }
        let log = std::fs::read_to_string(path).ok()?;
        let count = log
            .lines()
            .filter(|line| line.contains(REFUSAL_TEXT) && line.contains(stranger))
            .count();
        if let Some(file_stamp) = file_stamp {
            self.0
                .insert(path.to_owned(), RefusalLog { file_stamp, count });
        }
        Some(count)
    }
}

#[cfg(test)]
mod refusal_log_tests {
    use super::*;
    use std::io::Write as _;

    #[test]
    fn recounts_a_log_after_append_and_truncation() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("alder.log");
        let mut logs = RefusalLogs::default();
        assert_eq!(logs.count_file(&path, "stranger"), None);
        std::fs::write(&path, "stranger is not on the allow-list\n")?;
        assert_eq!(logs.count_file(&path, "stranger"), Some(1));
        assert_eq!(logs.count_file(&path, "stranger"), Some(1));
        writeln!(
            std::fs::OpenOptions::new().append(true).open(&path)?,
            "stranger is not on the allow-list\nanother peer is not on the allow-list"
        )?;
        assert_eq!(logs.count_file(&path, "stranger"), Some(2));
        std::fs::write(&path, "new log\n")?;
        assert_eq!(logs.count_file(&path, "stranger"), Some(0));
        Ok(())
    }
}

/// The basin as JSON.
///
/// # Errors
///
/// 503 before the console is installed.
#[get("/api/basin")]
#[public]
pub async fn api_basin(State(state): State<AppState>) -> AutumnResult<Json<BasinReport>> {
    let console = console(&state)?;
    let (total, members) = state
        .extension::<ClusterHandle>()
        .map(|c| {
            (
                c.counter(BASIN_TOTAL).get(),
                c.members()
                    .iter()
                    .map(|m| format!("{} {}", m.id, m.status))
                    .collect(),
            )
        })
        .unwrap_or_default();
    let standby = console
        .standby
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .latest
        .clone();
    let refusal_console = Arc::clone(&console);
    let refusals = tokio::task::spawn_blocking(move || {
        refusal_console
            .refusals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .count(refusal_console.plan())
    })
    .await
    .map_err(AutumnError::internal_server_error)?;
    Ok(Json(BasinReport {
        total,
        members,
        stations: console
            .gauges
            .snapshot()
            .into_iter()
            .map(|(k, v)| (k.as_str().to_owned(), v))
            .collect(),
        standby,
        stranger_running: console.supervisor.is_running("stranger").await,
        refusals,
    }))
}

/// A drill request: station `from` calls member `to`.
#[derive(Debug, Deserialize)]
pub struct DialRequest {
    /// The calling station.
    pub from: String,
    /// The member to call, by name.
    pub to: String,
}

/// Ask one station to call another member (I-3).
///
/// # Errors
///
/// 403 from another origin; 404 for an unknown name; 502 if the station
/// does not answer.
#[post("/api/dial")]
#[public]
pub async fn api_dial(
    _from: OwnOrigin,
    State(state): State<AppState>,
    Json(req): Json<DialRequest>,
) -> AutumnResult<Json<DialResult>> {
    let console = console(&state)?;
    let plan = console.plan().clone();
    let from = station_slug(&console, &req.from)?;
    let from = plan
        .member(from.as_str())
        .ok_or_else(|| AutumnError::not_found_msg("no such station"))?;
    let to = plan
        .member(&req.to)
        .ok_or_else(|| AutumnError::not_found_msg(format!("no member named {}", req.to)))?;
    let result = gauges::ask_dial(client(&state, &plan, from), plan.iroh_url(to)).await?;
    Ok(Json(result))
}

/// One process of the plan, as the drill sees it. No secrets.
#[derive(Debug, Serialize)]
pub struct PlanEntry {
    /// Name.
    pub name: String,
    /// Endpoint id.
    pub id: String,
    /// `id@127.0.0.1:port`.
    pub dial: String,
    /// The key file.
    pub key_path: String,
    /// The Unix socket, for processes that have one.
    pub socket: Option<String>,
    /// The log file.
    pub log: String,
}

/// Every process of the plan: names, ids and paths.
///
/// # Errors
///
/// 503 before the console is installed.
#[get("/api/plan")]
#[public]
pub async fn api_plan(State(state): State<AppState>) -> AutumnResult<Json<Vec<PlanEntry>>> {
    let console = console(&state)?;
    let plan = console.plan();
    let entries = plan
        .members()
        .iter()
        .chain([plan.stranger(), plan.operator()])
        .map(|m| PlanEntry {
            name: m.name.clone(),
            id: m.id.clone(),
            dial: Plan::dial_addr(m),
            key_path: m.key_path.display().to_string(),
            socket: matches!(
                m.kind,
                crate::plan::MemberKind::Station(_)
                    | crate::plan::MemberKind::Standby
                    | crate::plan::MemberKind::Stranger
            )
            .then(|| plan.socket_path(m).display().to_string()),
            log: plan.log_path(m).display().to_string(),
        })
        .collect();
    Ok(Json(entries))
}

/// The front page sends the viewer to the console.
#[get("/")]
#[public]
pub async fn index() -> Redirect {
    Redirect::to("/console")
}
