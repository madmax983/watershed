//! The supervisor: starts each station process and kills, freezes or thaws
//! it when the console asks.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use thiserror::Error;
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

use crate::plan::{MemberKind, Plan};

/// The name of the standby process.
pub const STANDBY: &str = "standby";

/// How long a graceful stop may take before SIGKILL.
pub const GRACEFUL_STOP: Duration = Duration::from_secs(30);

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
    /// Other stations send their flow to this station's own endpoint.
    #[error(
        "only a headwater can be taken over: {} send flow to {station}'s own endpoint",
        upstream.join(" and ")
    )]
    NotAHeadwater {
        /// The station.
        station: String,
        /// The stations upstream of it.
        upstream: Vec<String>,
    },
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
        }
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
        if let MemberKind::Station(slug) = &member.kind
            && let Some(by) = self.successor_of(slug.as_str())
        {
            return Err(SupervisorError::StandbyBusy(format!("{slug} (as {by})")));
        }
        self.spawn(name, self.plan.env_for(member)).await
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
        self.signal(name, Signal::SIGCONT).await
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
    pub fn served_by(&self, slug: &str) -> String {
        self.successor_of(slug).unwrap_or_else(|| slug.to_owned())
    }

    fn successor_of(&self, slug: &str) -> Option<String> {
        self.serving
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(slug)
            .cloned()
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
    /// Only a headwater can be taken over. Each upstream station sends its
    /// flow to the endpoint that it got at boot, so a successor of a mid
    /// station would get no inflow.
    ///
    /// # Errors
    ///
    /// Returns a [`SupervisorError`] for a name that is not a station, a
    /// station that is not a headwater, or a standby that serves another
    /// station.
    pub async fn takeover(&self, slug: &str) -> Result<(), SupervisorError> {
        let _op = self.ops.lock().await;
        let vars = self
            .plan
            .successor_env(slug)
            .ok_or_else(|| SupervisorError::NotAStation(slug.to_owned()))?;
        let upstream = self.plan.upstream_of(slug);
        if !upstream.is_empty() {
            return Err(SupervisorError::NotAHeadwater {
                station: slug.to_owned(),
                upstream,
            });
        }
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
        if self.is_running(slug).await {
            self.kill(slug).await?;
        }
        if self.is_running(STANDBY).await {
            self.kill(STANDBY).await?;
        }
        self.wipe(STANDBY)?;
        self.spawn(STANDBY, vars).await?;
        self.serving
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(slug.to_owned(), STANDBY.to_owned());
        tracing::info!(station = slug, "supervisor: the standby takes over");
        Ok(())
    }

    /// The standby gives station `slug` back to its own process.
    ///
    /// The standby stops gracefully, so its last frames and log records
    /// ship and it releases the slots. The station starts on an empty
    /// volume and restores both fleets. The standby waits again.
    ///
    /// # Errors
    ///
    /// Returns [`SupervisorError::NotTakenOver`] when the standby does not
    /// serve the station, or the error of a stop or a start.
    pub async fn giveback(&self, slug: &str) -> Result<(), SupervisorError> {
        let _op = self.ops.lock().await;
        if self.successor_of(slug).is_none() {
            return Err(SupervisorError::NotTakenOver(slug.to_owned()));
        }
        if self.is_running(STANDBY).await {
            self.stop(STANDBY, GRACEFUL_STOP).await?;
        }
        self.serving
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(slug);
        self.wipe(slug)?;
        self.wipe(STANDBY)?;
        self.start_locked(slug).await?;
        self.start_locked(STANDBY).await?;
        tracing::info!(station = slug, "supervisor: the station is back");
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
