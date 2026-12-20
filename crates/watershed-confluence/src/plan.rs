//! The supervisor plan: who is in the basin, and the config each process gets.
//!
//! The plan writes one iroh key file per process and lists every member by
//! endpoint id. The relay and address lookup stay off. Nothing in the plan
//! names a third-party host.

use std::collections::BTreeMap;
use std::net::UdpSocket;
use std::path::{Path, PathBuf};

use autumn_web::iroh::load_or_create_secret_key;
use basin::ids::StationSlug;
use basin::river::River;
use thiserror::Error;

/// The loopback address every process binds.
pub const LOOPBACK: &str = "127.0.0.1";
/// Cluster push interval, in milliseconds.
pub const PUSH_INTERVAL_MS: u64 = 250;
/// Cluster suspicion timeout, in milliseconds. At least three pushes.
pub const SUSPICION_TIMEOUT_MS: u64 = 1_500;
/// Log filter for every process. `autumn_web::iroh=debug` shows refusals.
pub const LOG_LEVEL: &str = "info,autumn_web::iroh=debug";
/// The slot lease, in seconds. A standby serves a dead station's slots
/// at most `LEASE_SECS * 4 / 3` after its last renew.
pub const LEASE_SECS: u64 = 3;
/// The replication RPO, in seconds. The ship interval is half of it.
pub const RPO_SECS: u64 = 2;
/// The longest Unix socket path a process can bind, in bytes. `sun_path`
/// holds 108 bytes, and the last one is the NUL.
pub const MAX_SOCKET_PATH: usize = 107;
/// The shutdown budget, in seconds. The dev profile gives one second,
/// too short for the hydro fleet's shutdown hook.
pub const SHUTDOWN_TIMEOUT_SECS: u64 = 10;

/// Timing for the same basin on different CPU budgets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pacing {
    /// Local demo and drill timing.
    Local,
    /// Slower background traffic on a shared Fly CPU.
    SharedCpu,
}

impl Pacing {
    const fn cluster_ms(self) -> (u64, u64) {
        match self {
            Self::Local => (PUSH_INTERVAL_MS, SUSPICION_TIMEOUT_MS),
            Self::SharedCpu => (3_000, 18_000),
        }
    }

    const fn log_level(self) -> &'static str {
        match self {
            Self::Local => LOG_LEVEL,
            Self::SharedCpu => "warn,autumn_web::iroh=debug",
        }
    }
}

/// What one process is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemberKind {
    /// A gauging station.
    Station(StationSlug),
    /// The spare process.
    Standby,
    /// The origin, console and supervisor.
    Confluence,
    /// The process that no member lists.
    Stranger,
    /// The `autumn` CLI. Every member lists it; it is not a member.
    Operator,
}

/// One process in the plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// Name: the station slug, `standby`, `confluence` or `stranger`.
    pub name: String,
    /// What the process is.
    pub kind: MemberKind,
    /// The iroh key file. Only this process reads it.
    pub key_path: PathBuf,
    /// The iroh endpoint id, 64 hex characters.
    pub id: String,
    /// The UDP port of the iroh endpoint.
    pub udp_port: u16,
}

impl Member {
    /// The station slug, if this process is a station.
    #[must_use]
    pub const fn slug(&self) -> Option<&StationSlug> {
        match &self.kind {
            MemberKind::Station(slug) => Some(slug),
            _ => None,
        }
    }
}

/// A plan error.
#[derive(Debug, Error)]
pub enum PlanError {
    /// A directory or a port could not be made.
    #[error("plan I/O: {0}")]
    Io(#[from] std::io::Error),
    /// A Unix socket path in the run directory is too long to bind.
    #[error(
        "the socket path {path} has {len} bytes; the limit is {MAX_SOCKET_PATH}. Use a shorter run directory"
    )]
    SocketPath {
        /// The socket path.
        path: PathBuf,
        /// Its length, in bytes.
        len: usize,
    },
    /// A key file could not be made or read.
    #[error("iroh key {path}: {message}")]
    Key {
        /// The key file.
        path: PathBuf,
        /// What went wrong.
        message: String,
    },
}

/// Every process in one basin run, and the config each one gets.
#[derive(Debug, Clone)]
pub struct Plan {
    run_dir: PathBuf,
    pacing: Pacing,
    secret: String,
    members: Vec<Member>,
    stranger: Member,
    operator: Member,
    /// Each station and the station it sends its flow to.
    downstream: Vec<(StationSlug, StationSlug)>,
}

fn key_id(path: &Path) -> Result<String, PlanError> {
    load_or_create_secret_key(path)
        .map(|key| key.public().to_string())
        .map_err(|err| PlanError::Key {
            path: path.to_owned(),
            message: err.to_string(),
        })
}

fn cluster_secret(path: &Path) -> Result<String, PlanError> {
    // The framework writes 32 random bytes as hex, mode 0600. That is a
    // good cluster secret, so the plan uses the same writer.
    key_id(path)?;
    Ok(std::fs::read_to_string(path)?.trim().to_owned())
}

/// The Unix socket of process `name` in `run_dir`.
fn socket_in(run_dir: &Path, name: &str) -> PathBuf {
    run_dir.join("sock").join(format!("{name}.sock"))
}

/// Refuse a socket path that `bind` cannot take. Without this check the
/// process exits at start and never listens.
fn check_socket(path: PathBuf) -> Result<(), PlanError> {
    let len = path.as_os_str().len();
    if len > MAX_SOCKET_PATH {
        return Err(PlanError::SocketPath { path, len });
    }
    Ok(())
}

impl Plan {
    /// Make the plan in `run_dir`. Keys that exist are kept, so the
    /// identities stay the same from run to run. Ports are new each time.
    ///
    /// # Errors
    ///
    /// Returns [`PlanError::SocketPath`] if a socket path would be longer
    /// than [`MAX_SOCKET_PATH`]; the plan then makes nothing. Returns
    /// another [`PlanError`] if a directory, key or port cannot be made.
    pub fn create(run_dir: &Path, river: &River) -> Result<Self, PlanError> {
        Self::create_with_pacing(run_dir, river, Pacing::Local)
    }

    /// Make the plan with the selected background timing.
    ///
    /// # Errors
    /// Returns the same errors as [`Self::create`].
    pub fn create_with_pacing(
        run_dir: &Path,
        river: &River,
        pacing: Pacing,
    ) -> Result<Self, PlanError> {
        // Every process but the confluence binds a socket.
        for name in river
            .topo_order()
            .iter()
            .map(StationSlug::as_str)
            .chain(["standby", "operator", "stranger"])
        {
            check_socket(socket_in(run_dir, name))?;
        }
        let keys = run_dir.join("keys");
        std::fs::create_dir_all(&keys)?;
        std::fs::create_dir_all(run_dir.join("sock"))?;
        std::fs::create_dir_all(run_dir.join("logs"))?;
        // SQLite does not make the directory of a control database.
        for slug in river.topo_order() {
            std::fs::create_dir_all(run_dir.join("data").join(slug.as_str()))?;
        }
        let mut kinds: Vec<(String, MemberKind)> = river
            .topo_order()
            .iter()
            .map(|s| (s.as_str().to_owned(), MemberKind::Station(s.clone())))
            .collect();
        kinds.push(("standby".to_owned(), MemberKind::Standby));
        kinds.push(("confluence".to_owned(), MemberKind::Confluence));
        kinds.push(("operator".to_owned(), MemberKind::Operator));
        kinds.push(("stranger".to_owned(), MemberKind::Stranger));
        // Hold every socket until all ports are picked, so no two match.
        let sockets = kinds
            .iter()
            .map(|_| UdpSocket::bind((LOOPBACK, 0)))
            .collect::<Result<Vec<_>, _>>()?;
        let mut members = Vec::with_capacity(kinds.len());
        for ((name, kind), socket) in kinds.into_iter().zip(&sockets) {
            let key_path = keys.join(format!("{name}.key"));
            members.push(Member {
                id: key_id(&key_path)?,
                udp_port: socket.local_addr()?.port(),
                name,
                kind,
                key_path,
            });
        }
        drop(sockets);
        let lost = || std::io::Error::other("the plan lost a process; this is a bug");
        let stranger = members.pop().ok_or_else(lost)?;
        let operator = members.pop().ok_or_else(lost)?;
        let downstream = river
            .stations()
            .iter()
            .filter_map(|s| s.downstream.as_ref().map(|d| (s.slug.clone(), d.clone())))
            .collect();
        Ok(Self {
            secret: cluster_secret(&keys.join("cluster.secret"))?,
            run_dir: run_dir.to_owned(),
            pacing,
            members,
            stranger,
            operator,
            downstream,
        })
    }

    /// The background timing for this basin.
    #[must_use]
    pub const fn pacing(&self) -> Pacing {
        self.pacing
    }

    /// The eight cluster members.
    #[must_use]
    pub fn members(&self) -> &[Member] {
        &self.members
    }

    /// The process that no member lists.
    #[must_use]
    pub const fn stranger(&self) -> &Member {
        &self.stranger
    }

    /// The identity of the `autumn` CLI.
    #[must_use]
    pub const fn operator(&self) -> &Member {
        &self.operator
    }

    /// A member by name, or the stranger, or the operator.
    #[must_use]
    pub fn member(&self, name: &str) -> Option<&Member> {
        self.members
            .iter()
            .chain([&self.stranger, &self.operator])
            .find(|m| m.name == name)
    }

    /// The run directory.
    #[must_use]
    pub fn run_dir(&self) -> &Path {
        &self.run_dir
    }

    /// Where the stations keep their data: control databases, volumes and
    /// the replica.
    #[must_use]
    pub fn data_dir(&self) -> PathBuf {
        self.run_dir.join("data")
    }

    /// The volume of one process: its two fleet roots.
    #[must_use]
    pub fn volume_dir(&self, name: &str) -> PathBuf {
        self.data_dir().join("volumes").join(name)
    }

    /// The `[replication] path`: one local replica for the whole basin.
    #[must_use]
    pub fn replica_dir(&self) -> PathBuf {
        self.data_dir().join("replicas")
    }

    /// The control database of a station. It holds the slot ownership, so
    /// the station and its successor share it.
    #[must_use]
    pub fn control_url(&self, slug: &StationSlug) -> String {
        format!(
            "sqlite://{}",
            self.data_dir()
                .join(slug.as_str())
                .join("control.db")
                .display()
        )
    }

    /// The fleet and replication variables of station `slug`, served from
    /// the volume of process `owner`.
    fn fleet_vars(&self, slug: &StationSlug, owner: &str) -> Vec<(&'static str, String)> {
        let volume = self.volume_dir(owner);
        let mut vars = vec![
            ("AUTUMN_DATABASE__URL", self.control_url(slug)),
            ("AUTUMN_DATABASE__FLEET__MODE", "tenant".to_owned()),
            (
                "AUTUMN_DATABASE__FLEET__ROOT",
                volume.join("fleet").display().to_string(),
            ),
            (
                "AUTUMN_DATABASE__FLEET__CREATE_ON_DEMAND",
                "true".to_owned(),
            ),
            // A volume that lost its file restores it from the replica.
            ("AUTUMN_DATABASE__FLEET__RESTORE_MISSING", "true".to_owned()),
            ("AUTUMN_DATABASE__FLEET__OWNERSHIP__OWNER", owner.to_owned()),
            (
                "AUTUMN_DATABASE__FLEET__OWNERSHIP__LEASE_SECS",
                LEASE_SECS.to_string(),
            ),
            ("AUTUMN_REPLICATION__ENABLED", "true".to_owned()),
            (
                "AUTUMN_REPLICATION__PATH",
                self.replica_dir().display().to_string(),
            ),
            ("AUTUMN_REPLICATION__RPO_SECS", RPO_SECS.to_string()),
            ("AUTUMN_REPLICATION__PREFIX", slug.as_str().to_owned()),
            (
                "AUTUMN_SERVER__SHUTDOWN_TIMEOUT_SECS",
                SHUTDOWN_TIMEOUT_SECS.to_string(),
            ),
            (
                watershed_station::settings::HYDRO_ROOT_VAR,
                volume.join("hydro").display().to_string(),
            ),
        ];
        if self.pacing == Pacing::SharedCpu {
            // On Fly, the SQLite WAL history shares the 1 GB basin volume.
            // Start a fresh generation within five minutes of the retention cutoff.
            vars.extend([
                ("AUTUMN_REPLICATION__RETENTION_HOURS", "1".to_owned()),
                (
                    "AUTUMN_REPLICATION__SNAPSHOT_INTERVAL_SECS",
                    "300".to_owned(),
                ),
            ]);
        }
        vars
    }

    /// The variables of the standby when it takes over station `slug`.
    ///
    /// The standby keeps its own identity and volume. It takes the
    /// station's name, downstream, control database and replica prefix.
    /// `None` when `slug` is not a station.
    #[must_use]
    pub fn successor_env(&self, slug: &StationSlug) -> Option<Vec<(String, String)>> {
        let station = self.stations().find(|m| m.slug() == Some(slug))?.clone();
        let standby = self.member("standby")?;
        let own = self.env_for(&station);
        let mut vars: Vec<(String, String)> = self
            .env_for(standby)
            .into_iter()
            .filter(|(k, _)| k != "WATERSHED_ROLE")
            .collect();
        vars.push(("WATERSHED_ROLE".to_owned(), "station".to_owned()));
        vars.push(("WATERSHED_SLUG".to_owned(), slug.as_str().to_owned()));
        if let Some((k, v)) = own.iter().find(|(k, _)| k == "WATERSHED_DOWNSTREAM") {
            vars.push((k.clone(), v.clone()));
        }
        vars.extend(
            self.fleet_vars(slug, &standby.name)
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v)),
        );
        Some(vars)
    }

    /// The stations that send their flow to station `slug`, in flow order.
    /// Empty for a headwater.
    #[must_use]
    pub fn upstream_of(&self, slug: &StationSlug) -> Vec<StationSlug> {
        self.stations()
            .filter_map(Member::slug)
            .filter(|up| {
                self.downstream
                    .iter()
                    .any(|(from, to)| from == *up && to == slug)
            })
            .cloned()
            .collect()
    }

    /// The station that station `slug` sends its flow to. `None` at the
    /// mouth and for a name that is not a station.
    #[must_use]
    pub fn downstream_of(&self, slug: &StationSlug) -> Option<&StationSlug> {
        self.downstream
            .iter()
            .find(|(from, _)| from == slug)
            .map(|(_, to)| to)
    }

    /// The confluence's `[http.client.base_urls]`: for each process that
    /// serves the app (the stations and the standby), its name and its
    /// `iroh://` URL. A named client (`Client::named`) calls it by name.
    #[must_use]
    pub fn base_urls(&self) -> BTreeMap<String, String> {
        self.members
            .iter()
            .filter(|m| matches!(m.kind, MemberKind::Station(_) | MemberKind::Standby))
            .map(|m| (m.name.clone(), self.iroh_url(m)))
            .collect()
    }

    /// The log file of a process.
    #[must_use]
    pub fn log_path(&self, member: &Member) -> PathBuf {
        self.run_dir
            .join("logs")
            .join(format!("{}.log", member.name))
    }

    /// The Unix socket that replaces a station's TCP listener.
    #[must_use]
    pub fn socket_path(&self, member: &Member) -> PathBuf {
        socket_in(&self.run_dir, &member.name)
    }

    /// `id@127.0.0.1:port`, the cluster seed form.
    #[must_use]
    pub fn dial_addr(member: &Member) -> String {
        format!("{}@{LOOPBACK}:{}", member.id, member.udp_port)
    }

    /// `iroh://id@127.0.0.1:port`, the HTTP client form.
    #[must_use]
    pub fn iroh_url(&self, member: &Member) -> String {
        format!("iroh://{}", Self::dial_addr(member))
    }

    /// The stations, in flow order.
    pub fn stations(&self) -> impl Iterator<Item = &Member> {
        self.members
            .iter()
            .filter(|m| matches!(m.kind, MemberKind::Station(_)))
    }

    /// Write each process's variables to `env/<name>.env`, mode 0600.
    ///
    /// The drill reads these to run `autumn doctor` with a station's
    /// config. They hold the cluster secret, so only the owner reads them.
    ///
    /// # Errors
    ///
    /// Returns an I/O error if a file cannot be written.
    pub fn write_env_files(&self) -> std::io::Result<()> {
        let dir = self.run_dir.join("env");
        std::fs::create_dir_all(&dir)?;
        for member in self.members.iter().chain([&self.stranger]) {
            let body = self
                .env_for(member)
                .iter()
                .fold(String::new(), |mut out, (k, v)| {
                    use std::fmt::Write as _;
                    let _ = writeln!(out, "{k}={v}");
                    out
                });
            let path = dir.join(format!("{}.env", member.name));
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            std::io::Write::write_all(&mut options.open(&path)?, body.as_bytes())?;
        }
        Ok(())
    }

    /// The `AUTUMN_*` and `WATERSHED_*` variables for one process.
    #[must_use]
    pub fn env_for(&self, member: &Member) -> Vec<(String, String)> {
        let (push_ms, suspicion_ms) = self.pacing.cluster_ms();
        let listed = !matches!(member.kind, MemberKind::Stranger | MemberKind::Operator);
        let allowed: Vec<&str> = self
            .members
            .iter()
            .chain([&self.operator])
            .map(|m| m.id.as_str())
            .collect();
        let seeds: Vec<String> = self
            .members
            .iter()
            .filter(|m| m.id != member.id)
            .map(Self::dial_addr)
            .collect();
        let mut vars = vec![
            ("AUTUMN_LOG__LEVEL", self.pacing.log_level().to_owned()),
            ("AUTUMN_LOG__FORMAT", "Json".to_owned()),
            ("AUTUMN_HEALTH__DETAILED", "true".to_owned()),
            ("AUTUMN_IROH__ENABLED", "true".to_owned()),
            (
                "AUTUMN_IROH__SECRET_KEY_PATH",
                member.key_path.display().to_string(),
            ),
            (
                "AUTUMN_IROH__BIND_ADDR",
                format!("{LOOPBACK}:{}", member.udp_port),
            ),
            ("AUTUMN_IROH__RELAY", "disabled".to_owned()),
            ("AUTUMN_IROH__ADDRESS_LOOKUP", "static".to_owned()),
            ("AUTUMN_CLUSTER__ENABLED", "true".to_owned()),
            ("AUTUMN_CLUSTER__SECRET", self.secret.clone()),
            ("AUTUMN_CLUSTER__TRANSPORT", "iroh".to_owned()),
            ("AUTUMN_CLUSTER__CLUSTER_NAME", "watershed".to_owned()),
            ("AUTUMN_CLUSTER__NODE_ID", member.name.clone()),
            ("AUTUMN_CLUSTER__SEED_PEERS", seeds.join(",")),
            ("AUTUMN_CLUSTER__PUSH_INTERVAL_MS", push_ms.to_string()),
            (
                "AUTUMN_CLUSTER__SUSPICION_TIMEOUT_MS",
                suspicion_ms.to_string(),
            ),
        ];
        if listed {
            vars.push(("AUTUMN_IROH__ALLOWED_PEERS", allowed.join(",")));
        }
        let serve_app = matches!(member.kind, MemberKind::Station(_) | MemberKind::Standby);
        vars.push(("AUTUMN_IROH__SERVE_APP", serve_app.to_string()));
        if serve_app && let Some(confluence) = self.member("confluence") {
            vars.push(("WATERSHED_CONFLUENCE", confluence.id.clone()));
        }
        match &member.kind {
            MemberKind::Station(slug) => {
                vars.push(("WATERSHED_ROLE", "station".to_owned()));
                vars.push(("WATERSHED_SLUG", slug.as_str().to_owned()));
                if let Some(down) = self
                    .downstream_of(slug)
                    .and_then(|to| self.member(to.as_str()))
                {
                    vars.push(("WATERSHED_DOWNSTREAM", self.iroh_url(down)));
                }
                vars.extend(self.fleet_vars(slug, &member.name));
            }
            MemberKind::Standby => vars.push(("WATERSHED_ROLE", "standby".to_owned())),
            MemberKind::Stranger => vars.push(("WATERSHED_ROLE", "stranger".to_owned())),
            MemberKind::Confluence | MemberKind::Operator => {}
        }
        if member.kind != MemberKind::Confluence {
            vars.push((
                "AUTUMN_SERVER__UNIX_SOCKET",
                self.socket_path(member).display().to_string(),
            ));
        }
        vars.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
    }
}
