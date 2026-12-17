//! The supervisor: starts each station process and kills, freezes or thaws
//! it when the console asks.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::path::PathBuf;
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::time::Duration;

use autumn_web::AppState;
use autumn_web::http::Client;
use autumn_web::wire::WireError;
use basin::ids::StationSlug;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use thiserror::Error;
use tokio::process::{Child, Command};
use tokio::sync::{Mutex, OwnedMutexGuard};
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

/// A process that exited when the supervisor did not stop it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exited {
    /// The process name.
    pub name: String,
    /// The station that the process served, if any. A waiting standby
    /// serves none.
    pub station: Option<StationSlug>,
    /// How the process ended.
    pub status: ExitStatus,
}

/// Starts and stops the processes of one basin.
#[derive(Debug)]
pub struct Supervisor {
    plan: Plan,
    station_bin: PathBuf,
    children: Mutex<BTreeMap<String, Child>>,
    /// Stations a standby took over: station slug to process name.
    serving: std::sync::Mutex<BTreeMap<String, String>>,
    /// Held for the whole of a start, a takeover, a giveback or the rewire
    /// after a thaw. Each one checks `serving`, then acts; no other one
    /// may act in between. A takeover or a giveback hands its guard to
    /// the task that moves the upstream stations.
    ops: Arc<Mutex<()>>,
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
            ops: Arc::new(Mutex::new(())),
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
        if let Some(child) = children.get_mut(name) {
            match child.try_wait() {
                Ok(None) => return Ok(()),
                Ok(Some(status)) => log_exit(name, status),
                Err(_) => {}
            }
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

    /// Take process `name` out of the table, if it runs. With the child
    /// out of the table, [`Self::reap_exited`] cannot report the exit that
    /// the caller causes.
    async fn take_running(&self, name: &str) -> Result<Child, SupervisorError> {
        if self.plan.member(name).is_none() {
            return Err(SupervisorError::Unknown(name.to_owned()));
        }
        let mut children = self.children.lock().await;
        let mut child = children
            .remove(name)
            .ok_or_else(|| SupervisorError::NotRunning(name.to_owned()))?;
        drop(children);
        match child.try_wait() {
            Ok(None) => Ok(child),
            Ok(Some(status)) => {
                log_exit(name, status);
                Err(SupervisorError::NotRunning(name.to_owned()))
            }
            Err(source) => Err(SupervisorError::Io {
                name: name.to_owned(),
                source,
            }),
        }
    }

    /// Remove each process that exited on its own, log its status, and
    /// give it to the caller. A process that the supervisor kills or stops
    /// is not in the result. Each exit is given once.
    pub async fn reap_exited(&self) -> Vec<Exited> {
        let mut children = self.children.lock().await;
        let gone: Vec<(String, ExitStatus)> = children
            .iter_mut()
            .filter_map(|(name, child)| match child.try_wait() {
                Ok(Some(status)) => Some((name.clone(), status)),
                Ok(None) | Err(_) => None,
            })
            .collect();
        for (name, _) in &gone {
            children.remove(name);
        }
        drop(children);
        gone.into_iter()
            .map(|(name, status)| {
                log_exit(&name, status);
                Exited {
                    station: self.served_station(&name),
                    name,
                    status,
                }
            })
            .collect()
    }

    /// The station that process `name` serves now: its own slug for a
    /// station that the standby does not serve, the taken-over station
    /// for the standby.
    fn served_station(&self, name: &str) -> Option<StationSlug> {
        self.plan
            .stations()
            .filter_map(Member::slug)
            .find(|slug| self.served_by(slug) == name)
            .cloned()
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
        let mut child = self.take_running(name).await?;
        // A frozen process still dies on SIGKILL.
        let killed = child.start_kill();
        let _status = child.wait().await;
        killed.map_err(|source| SupervisorError::Io {
            name: name.to_owned(),
            source,
        })?;
        tracing::info!(process = name, "supervisor: killed");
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
    /// A frozen station misses the rewire calls of a takeover or a
    /// giveback. So a task then gives each station that this process
    /// serves its downstream. The task waits for `ops`: it reads `serving`
    /// only between two takeovers or givebacks, never during one.
    ///
    /// # Errors
    ///
    /// Returns a [`SupervisorError`] if the process is not running.
    pub async fn thaw(self: &Arc<Self>, name: &str) -> Result<(), SupervisorError> {
        self.signal(name, Signal::SIGCONT).await?;
        let me = Arc::clone(self);
        let name = name.to_owned();
        tokio::spawn(async move {
            let _op = me.ops.lock().await;
            let served: Vec<StationSlug> = me
                .plan
                .stations()
                .filter_map(Member::slug)
                .filter(|slug| me.served_by(slug) == name)
                .cloned()
                .collect();
            for slug in served {
                me.rewire(&slug).await;
            }
        });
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
        let mut child = self.take_running(name).await?;
        let pid = child
            .id()
            .and_then(|id| i32::try_from(id).ok())
            .map(Pid::from_raw);
        // A frozen process cannot handle SIGTERM until it continues.
        let asked = pid.is_some_and(|pid| {
            kill(pid, Signal::SIGCONT).is_ok() && kill(pid, Signal::SIGTERM).is_ok()
        });
        if !asked || tokio::time::timeout(deadline, child.wait()).await.is_err() {
            tracing::warn!(process = name, "supervisor: no exit after SIGTERM; killing");
            let _killed = child.start_kill();
            let _status = child.wait().await;
        }
        tracing::info!(process = name, "supervisor: stopped");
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

    /// Point each station upstream of `slug` at the process that serves
    /// `slug` now. Each call is tried until [`REWIRE_DEADLINE`]. A station
    /// that does not answer (dead or frozen) is logged and left; a station
    /// that starts later gets the right URL from [`Self::start`], and a
    /// frozen one from [`Self::thaw`].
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
    /// The call returns once the standby serves the station. Then a task
    /// points each station upstream at the standby. The task holds `ops`
    /// until it ends, so the next takeover or giveback waits for it.
    ///
    /// # Errors
    ///
    /// Returns a [`SupervisorError`] for a name that is not a station or a
    /// standby that serves another station.
    #[allow(
        clippy::significant_drop_tightening,
        reason = "the guard goes to the rewire task at the end"
    )]
    pub async fn takeover(self: &Arc<Self>, slug: &StationSlug) -> Result<(), SupervisorError> {
        let op = Arc::clone(&self.ops).lock_owned().await;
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
        self.rewire_upstream_later(slug, op);
        Ok(())
    }

    /// Run [`Self::rewire_upstream`] in a task that holds `op` until it
    /// ends. A dropped request cannot stop it.
    fn rewire_upstream_later(self: &Arc<Self>, slug: &StationSlug, op: OwnedMutexGuard<()>) {
        let me = Arc::clone(self);
        let slug = slug.clone();
        tokio::spawn(async move {
            me.rewire_upstream(&slug).await;
            drop(op);
        });
    }

    /// The standby gives station `slug` back to its own process.
    ///
    /// The standby stops gracefully, so its last frames and log records
    /// ship and it releases the slots. The station starts on an empty
    /// volume and restores both fleets. The standby waits again. Then a
    /// task points each station upstream at the station's own process
    /// again, as after [`Self::takeover`].
    ///
    /// # Errors
    ///
    /// Returns [`SupervisorError::NotTakenOver`] when the standby does not
    /// serve the station, or the error of a stop, a wipe or a start. After
    /// the standby stops, the rewire task runs also on an error.
    #[allow(
        clippy::significant_drop_tightening,
        reason = "the guard goes to the rewire task at the end"
    )]
    pub async fn giveback(self: &Arc<Self>, slug: &StationSlug) -> Result<(), SupervisorError> {
        let op = Arc::clone(&self.ops).lock_owned().await;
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
        // From here the station serves itself, so the upstream stations
        // must point at it, also when a step below fails.
        let restored = async {
            self.wipe(slug.as_str())?;
            self.wipe(STANDBY)?;
            self.start_locked(slug.as_str()).await?;
            self.start_locked(STANDBY).await
        }
        .await;
        if restored.is_ok() {
            tracing::info!(station = slug.as_str(), "supervisor: the station is back");
        }
        self.rewire_upstream_later(slug, op);
        restored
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

/// Log how process `name` ended, when the supervisor did not end it.
fn log_exit(name: &str, status: ExitStatus) {
    tracing::warn!(process = name, %status, "supervisor: the process exited");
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
