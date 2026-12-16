//! The supervisor: starts each station process and kills, freezes or thaws
//! it when the console asks.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use autumn_web::AppState;
use autumn_web::http::Client;
use autumn_web::wire::WireError;
use basin::ids::StationSlug;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use thiserror::Error;
use tokio::process::{Child, Command};
use tokio::sync::Mutex;
use watershed_station::api::{Downstream, rewire_endpoint};

use crate::plan::{Member, MemberKind, Plan};

/// The name of the standby process.
pub const STANDBY: &str = "standby";

/// How long a graceful stop may take before SIGKILL.
pub const GRACEFUL_STOP: Duration = Duration::from_secs(30);

/// How long the supervisor tries to move one station's downstream.
pub const REWIRE_DEADLINE: Duration = Duration::from_secs(8);
/// How long one rewire call may take.
const REWIRE_CALL: Duration = Duration::from_secs(2);
/// The pause between two rewire calls to one station.
const REWIRE_POLL: Duration = Duration::from_millis(250);

autumn_web::wire_client! {
    name = WiringClient,
    endpoints = [rewire_endpoint]
}

/// Point one station at a new downstream. Every field read here is checked
/// at build time.
///
/// # Errors
///
/// Returns the wire error of a failed call.
#[autumn_web::contract_checked(client = WiringClient)]
pub async fn send_rewire(station: WiringClient, url: String) -> Result<String, WireError> {
    let wiring = station.rewire(Downstream { url }).await?;
    Ok(wiring.url)
}

/// The app state that the supervisor's iroh calls go through.
#[derive(Default)]
struct Link(std::sync::OnceLock<AppState>);

impl std::fmt::Debug for Link {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Link")
            .field("linked", &self.0.get().is_some())
            .finish()
    }
}

/// A supervisor error.
#[derive(Debug, Error)]
pub enum SupervisorError {
    /// The name is not a process in the plan.
    #[error("{0} is not a process in this basin")]
    Unknown(String),
    /// The confluence does not supervise itself.
    #[error("the confluence does not start itself")]
    Confluence,
    /// The process is not running.
    #[error("{0} is not running")]
    NotRunning(String),
    /// The process could not be started or signalled.
    #[error("{name}: {source}")]
    Io {
        /// The process.
        name: String,
        /// The cause.
        source: std::io::Error,
    },
    /// The name is not a station.
    #[error("{0} is not a station")]
    NotAStation(String),
    /// The standby serves another station already.
    #[error("the standby serves {0} already")]
    StandbyBusy(String),
    /// The standby does not serve this station.
    #[error("the standby does not serve {0}")]
    NotTakenOver(String),
    /// A signal could not be sent.
    #[error("{name}: signal failed: {source}")]
    Signal {
        /// The process.
        name: String,
        /// The cause.
        source: nix::Error,
    },
}

/// Starts and stops the processes of one basin.
#[derive(Debug)]
pub struct Supervisor {
    plan: Plan,
    station_bin: PathBuf,
    children: Mutex<BTreeMap<String, Child>>,
    /// Stations a standby took over: station slug to process name.
    serving: std::sync::Mutex<BTreeMap<String, String>>,
    /// Held for the whole of a start, a takeover or a giveback. Each one
    /// checks `serving`, then acts; no other one may act in between.
    ops: Mutex<()>,
    /// The confluence's app state, once it runs. Without it the supervisor
    /// cannot call a station, so it moves no downstream.
    link: Link,
}

impl Supervisor {
    /// A supervisor for `plan` that runs `station_bin` for each process.
    #[must_use]
    pub fn new(plan: Plan, station_bin: PathBuf) -> Self {
        Self {
            plan,
            station_bin,
            children: Mutex::new(BTreeMap::new()),
            serving: std::sync::Mutex::new(BTreeMap::new()),
            ops: Mutex::new(()),
            link: Link::default(),
        }
    }

    /// Give the supervisor the confluence's app state. Its iroh endpoint
    /// carries each rewire call. A second call changes nothing.
    pub fn link(&self, state: AppState) {
        let _first = self.link.0.set(state);
    }

    /// The plan.
    #[must_use]
    pub const fn plan(&self) -> &Plan {
        &self.plan
    }

    /// Start every station and the standby.
    ///
    /// # Errors
    ///
    /// Returns the first process that does not start.
    pub async fn start_basin(&self) -> Result<(), SupervisorError> {
        let names: Vec<String> = self
            .plan
            .members()
            .iter()
            .filter(|m| m.kind != MemberKind::Confluence)
            .map(|m| m.name.clone())
            .collect();
        for name in names {
            self.start(&name).await?;
        }
        Ok(())
    }

    /// Start one process. A process that runs already is left alone. A
    /// start waits for a takeover or a giveback that runs.
    ///
    /// # Errors
    ///
    /// Returns a [`SupervisorError`] for an unknown name, a station that
    /// the standby serves, or a failed spawn.
    pub async fn start(&self, name: &str) -> Result<(), SupervisorError> {
        let _op = self.ops.lock().await;
        self.start_locked(name).await
    }

    /// [`Self::start`], for a caller that holds `ops`.
    async fn start_locked(&self, name: &str) -> Result<(), SupervisorError> {
        let member = self
            .plan
            .member(name)
            .ok_or_else(|| SupervisorError::Unknown(name.to_owned()))?;
        if member.kind == MemberKind::Confluence {
            return Err(SupervisorError::Confluence);
        }
        let mut vars = self.plan.env_for(member);
        if let MemberKind::Station(slug) = &member.kind {
            if let Some(by) = self.successor_of(slug) {
                return Err(SupervisorError::StandbyBusy(format!("{slug} (as {by})")));
            }
            // If the standby serves the station below, send flow to it.
            if let Some(url) = self.downstream_url(slug) {
                vars.retain(|(k, _)| k != watershed_station::settings::DOWNSTREAM_VAR);
                vars.push((watershed_station::settings::DOWNSTREAM_VAR.to_owned(), url));
            }
        }
        self.spawn(name, vars).await
    }

    /// Start process `name` with `vars`. A process that runs is left alone.
    async fn spawn(&self, name: &str, vars: Vec<(String, String)>) -> Result<(), SupervisorError> {
        let member = self
            .plan
            .member(name)
            .ok_or_else(|| SupervisorError::Unknown(name.to_owned()))?;
        let mut children = self.children.lock().await;
        if let Some(child) = children.get_mut(name)
            && matches!(child.try_wait(), Ok(None))
        {
            return Ok(());
        }
        let io = |source| SupervisorError::Io {
            name: name.to_owned(),
            source,
        };
        // A stale socket file stops the bind.
        let socket = self.plan.socket_path(member);
        if socket.exists() {
            std::fs::remove_file(&socket).map_err(io)?;
        }
        let log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.plan.log_path(member))
            .map_err(io)?;
        let err_log = log.try_clone().map_err(io)?;
        let mut cmd = Command::new(&self.station_bin);
        // The confluence's own AUTUMN_* variables are not for a station.
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("AUTUMN_") {
                cmd.env_remove(key);
            }
        }
        cmd.envs(vars)
            .env(
                watershed_station::settings::PARENT_VAR,
                std::process::id().to_string(),
            )
            .current_dir(self.plan.run_dir())
            .stdin(Stdio::null())
            .stdout(log)
            .stderr(err_log)
            .kill_on_drop(true);
        let child = cmd.spawn().map_err(io)?;
        tracing::info!(process = name, pid = child.id(), "supervisor: started");
        children.insert(name.to_owned(), child);
        drop(children);
        Ok(())
    }

    async fn pid(&self, name: &str) -> Result<Pid, SupervisorError> {
        if self.plan.member(name).is_none() {
            return Err(SupervisorError::Unknown(name.to_owned()));
        }
        let mut children = self.children.lock().await;
        let child = children
            .get_mut(name)
            .ok_or_else(|| SupervisorError::NotRunning(name.to_owned()))?;
        if !matches!(child.try_wait(), Ok(None)) {
            return Err(SupervisorError::NotRunning(name.to_owned()));
        }
        let raw = child.id().and_then(|id| i32::try_from(id).ok());
        drop(children);
        raw.map(Pid::from_raw)
            .ok_or_else(|| SupervisorError::NotRunning(name.to_owned()))
    }

    async fn signal(&self, name: &str, signal: Signal) -> Result<(), SupervisorError> {
        let pid = self.pid(name).await?;
        kill(pid, signal).map_err(|source| SupervisorError::Signal {
            name: name.to_owned(),
            source,
        })?;
        tracing::info!(process = name, ?signal, "supervisor: signalled");
        Ok(())
    }

    /// `kill -9` the process and wait for it to go.
    ///
    /// # Errors
    ///
    /// Returns a [`SupervisorError`] if the process is not running.
    pub async fn kill(&self, name: &str) -> Result<(), SupervisorError> {
        // A frozen process still dies on SIGKILL.
        self.signal(name, Signal::SIGKILL).await?;
        let child = self.children.lock().await.remove(name);
        if let Some(mut child) = child {
            let _status = child.wait().await;
        }
        Ok(())
    }

    /// Stop the process (SIGSTOP). It keeps its memory and sockets.
    ///
    /// # Errors
    ///
    /// Returns a [`SupervisorError`] if the process is not running.
    pub async fn freeze(&self, name: &str) -> Result<(), SupervisorError> {
        self.signal(name, Signal::SIGSTOP).await
    }

    /// Continue a frozen process (SIGCONT).
    ///
    /// # Errors
    ///
    /// Returns a [`SupervisorError`] if the process is not running.
    pub async fn thaw(&self, name: &str) -> Result<(), SupervisorError> {
        self.signal(name, Signal::SIGCONT).await?;
        // A frozen station misses the rewire calls of a takeover or a
        // giveback. Give each station this process serves its downstream.
        let served: Vec<StationSlug> = self
            .plan
            .stations()
            .filter_map(Member::slug)
            .filter(|slug| self.served_by(slug) == name)
            .cloned()
            .collect();
        for slug in served {
            self.rewire(&slug).await;
        }
        Ok(())
    }

    /// SIGTERM the process and wait up to `deadline` for it to go, then
    /// SIGKILL it. A graceful stop ships the last frames and releases the
    /// slots.
    ///
    /// # Errors
    ///
    /// Returns a [`SupervisorError`] if the process is not running.
    pub async fn stop(&self, name: &str, deadline: Duration) -> Result<(), SupervisorError> {
        // A frozen process cannot handle SIGTERM until it continues.
        self.signal(name, Signal::SIGCONT).await?;
        self.signal(name, Signal::SIGTERM).await?;
        let child = self.children.lock().await.remove(name);
        if let Some(mut child) = child
            && tokio::time::timeout(deadline, child.wait()).await.is_err()
        {
            tracing::warn!(process = name, "supervisor: no exit after SIGTERM; killing");
            let _killed = child.start_kill();
            let _status = child.wait().await;
        }
        Ok(())
    }

    /// The process that serves station `slug` now: the standby after a
    /// takeover, else the station's own process.
    #[must_use]
    pub fn served_by(&self, slug: &StationSlug) -> String {
        self.successor_of(slug)
            .unwrap_or_else(|| slug.as_str().to_owned())
    }

    fn successor_of(&self, slug: &StationSlug) -> Option<String> {
        self.serving
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(slug.as_str())
            .cloned()
    }

    /// The `iroh://` URL that station `slug` must send its flow to now: the
    /// process that serves the station below it. `None` at the mouth.
    #[must_use]
    pub fn downstream_url(&self, slug: &StationSlug) -> Option<String> {
        let down = self.plan.downstream_of(slug)?;
        let member = self.plan.member(&self.served_by(down))?;
        Some(self.plan.iroh_url(member))
    }

    /// Point each station upstream of `slug` at the process that serves
    /// `slug` now. Each call is tried until [`REWIRE_DEADLINE`]. A station
    /// that does not answer (dead or frozen) is logged and left; a station
    /// that starts later gets the right URL from [`Self::start`].
    /// Point `slug`'s process at the process that serves its downstream
    /// now. Tried until [`REWIRE_DEADLINE`]; a failure is logged.
    async fn rewire(&self, slug: &StationSlug) {
        let Some(state) = self.link.0.get() else {
            return;
        };
        let (Some(member), Some(url)) = (
            self.plan.member(&self.served_by(slug)),
            self.downstream_url(slug),
        ) else {
            return;
        };
        let client = WiringClient::new(self.plan.iroh_url(member), Client::from_state(state));
        if rewire_until(client, url.clone()).await {
            tracing::info!(station = slug.as_str(), downstream = %url, "supervisor: rewired");
        } else {
            tracing::warn!(
                station = slug.as_str(),
                downstream = %url,
                "supervisor: the station did not take its new downstream"
            );
        }
    }

    async fn rewire_upstream(&self, slug: &StationSlug) {
        let Some(state) = self.link.0.get() else {
            tracing::warn!(
                station = slug.as_str(),
                "supervisor: no app state; the upstream stations keep their downstream"
            );
            return;
        };
        let mut calls = tokio::task::JoinSet::new();
        for up in self.plan.upstream_of(slug) {
            let (Some(member), Some(url)) = (
                self.plan.member(&self.served_by(&up)),
                self.downstream_url(&up),
            ) else {
                continue;
            };
            let client = WiringClient::new(self.plan.iroh_url(member), Client::from_state(state));
            calls.spawn(async move {
                let moved = rewire_until(client, url.clone()).await;
                (up, url, moved)
            });
        }
        while let Some(Ok((up, url, moved))) = calls.join_next().await {
            if moved {
                tracing::info!(station = up.as_str(), downstream = %url, "supervisor: rewired");
            } else {
                tracing::warn!(
                    station = up.as_str(),
                    downstream = %url,
                    "supervisor: the station did not take its new downstream"
                );
            }
        }
    }

    fn wipe(&self, name: &str) -> Result<(), SupervisorError> {
        let dir = self.plan.volume_dir(name);
        match std::fs::remove_dir_all(&dir) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(source) => Err(SupervisorError::Io {
                name: name.to_owned(),
                source,
            }),
        }
    }

    /// Kill station `slug` and let the standby take it over.
    ///
    /// All checks run before the kill, so a refused takeover kills
    /// nothing. The waiting standby stops. It starts again as the station,
    /// on an empty volume: both fleets restore from the replica on the
    /// first open, once the station's slot lease lapses and the standby
    /// claims the slots under a new epoch.
    ///
    /// Then each station upstream sends its flow to the standby.
    ///
    /// # Errors
    ///
    /// Returns a [`SupervisorError`] for a name that is not a station or a
    /// standby that serves another station.
    pub async fn takeover(&self, slug: &StationSlug) -> Result<(), SupervisorError> {
        let _op = self.ops.lock().await;
        let vars = self
            .plan
            .successor_env(slug)
            .ok_or_else(|| SupervisorError::NotAStation(slug.as_str().to_owned()))?;
        let busy = self
            .serving
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .keys()
            .next()
            .cloned();
        if let Some(other) = busy {
            return Err(SupervisorError::StandbyBusy(other));
        }
        if self.is_running(slug.as_str()).await {
            self.kill(slug.as_str()).await?;
        }
        if self.is_running(STANDBY).await {
            self.kill(STANDBY).await?;
        }
        self.wipe(STANDBY)?;
        self.spawn(STANDBY, vars).await?;
        self.serving
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(slug.as_str().to_owned(), STANDBY.to_owned());
        tracing::info!(
            station = slug.as_str(),
            "supervisor: the standby takes over"
        );
        self.rewire_upstream(slug).await;
        Ok(())
    }

    /// The standby gives station `slug` back to its own process.
    ///
    /// The standby stops gracefully, so its last frames and log records
    /// ship and it releases the slots. The station starts on an empty
    /// volume and restores both fleets. The standby waits again. Each
    /// station upstream sends its flow to the station's own process again.
    ///
    /// # Errors
    ///
    /// Returns [`SupervisorError::NotTakenOver`] when the standby does not
    /// serve the station, or the error of a stop or a start.
    pub async fn giveback(&self, slug: &StationSlug) -> Result<(), SupervisorError> {
        let _op = self.ops.lock().await;
        if self.successor_of(slug).is_none() {
            return Err(SupervisorError::NotTakenOver(slug.as_str().to_owned()));
        }
        if self.is_running(STANDBY).await {
            self.stop(STANDBY, GRACEFUL_STOP).await?;
        }
        self.serving
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(slug.as_str());
        self.wipe(slug.as_str())?;
        self.wipe(STANDBY)?;
        self.start_locked(slug.as_str()).await?;
        self.start_locked(STANDBY).await?;
        tracing::info!(station = slug.as_str(), "supervisor: the station is back");
        self.rewire_upstream(slug).await;
        Ok(())
    }

    /// Whether the process runs (a frozen process runs).
    pub async fn is_running(&self, name: &str) -> bool {
        self.children
            .lock()
            .await
            .get_mut(name)
            .is_some_and(|c| matches!(c.try_wait(), Ok(None)))
    }

    /// Kill every process. Thaw first, so a frozen one can be reaped.
    pub async fn stop_all(&self) {
        let mut children = self.children.lock().await;
        for (name, child) in children.iter_mut() {
            if let Some(raw) = child.id().and_then(|id| i32::try_from(id).ok()) {
                let pid = Pid::from_raw(raw);
                let _cont = kill(pid, Signal::SIGCONT);
            }
            let _killed = child.start_kill();
            let _status = child.wait().await;
            tracing::info!(process = name.as_str(), "supervisor: stopped");
        }
        children.clear();
    }
}

/// Call `rewire` on one station until it answers or [`REWIRE_DEADLINE`]
/// passes. True when the station took the URL.
async fn rewire_until(client: WiringClient, url: String) -> bool {
    let end = tokio::time::Instant::now() + REWIRE_DEADLINE;
    loop {
        let sent =
            tokio::time::timeout(REWIRE_CALL, send_rewire(client.clone(), url.clone())).await;
        if matches!(sent, Ok(Ok(ref took)) if *took == url) {
            return true;
        }
        if tokio::time::Instant::now() + REWIRE_POLL >= end {
            return false;
        }
        tokio::time::sleep(REWIRE_POLL).await;
    }
}
