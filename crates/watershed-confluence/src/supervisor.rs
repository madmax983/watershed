//! The supervisor: starts each station process and kills, freezes or thaws
//! it when the console asks.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::path::PathBuf;
use std::process::Stdio;

use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use thiserror::Error;
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

use crate::plan::{MemberKind, Plan};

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
}

impl Supervisor {
    /// A supervisor for `plan` that runs `station_bin` for each process.
    #[must_use]
    pub fn new(plan: Plan, station_bin: PathBuf) -> Self {
        Self {
            plan,
            station_bin,
            children: Mutex::new(BTreeMap::new()),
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

    /// Start one process. A process that runs already is left alone.
    ///
    /// # Errors
    ///
    /// Returns a [`SupervisorError`] for an unknown name or a failed spawn.
    pub async fn start(&self, name: &str) -> Result<(), SupervisorError> {
        let member = self
            .plan
            .member(name)
            .ok_or_else(|| SupervisorError::Unknown(name.to_owned()))?;
        if member.kind == MemberKind::Confluence {
            return Err(SupervisorError::Confluence);
        }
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
        cmd.envs(self.plan.env_for(member))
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
