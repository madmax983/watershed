//! The supervisor plan: who is in the basin, and the config each process gets.
//!
//! The plan writes one iroh key file per process and lists every member by
//! endpoint id. The relay and address lookup stay off. Nothing in the plan
//! names a third-party host.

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

/// A plan error.
#[derive(Debug, Error)]
pub enum PlanError {
    /// A directory or a port could not be made.
    #[error("plan I/O: {0}")]
    Io(#[from] std::io::Error),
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
    secret: String,
    members: Vec<Member>,
    stranger: Member,
    operator: Member,
    downstream: Vec<(String, String)>,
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

impl Plan {
    /// Make the plan in `run_dir`. Keys that exist are kept, so the
    /// identities stay the same from run to run. Ports are new each time.
    ///
    /// # Errors
    ///
    /// Returns a [`PlanError`] if a directory, key or port cannot be made.
    pub fn create(run_dir: &Path, river: &River) -> Result<Self, PlanError> {
        let keys = run_dir.join("keys");
        std::fs::create_dir_all(&keys)?;
        std::fs::create_dir_all(run_dir.join("sock"))?;
        std::fs::create_dir_all(run_dir.join("logs"))?;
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
            .filter_map(|s| {
                s.downstream
                    .as_ref()
                    .map(|d| (s.slug.as_str().to_owned(), d.as_str().to_owned()))
            })
            .collect();
        Ok(Self {
            secret: cluster_secret(&keys.join("cluster.secret"))?,
            run_dir: run_dir.to_owned(),
            members,
            stranger,
            operator,
            downstream,
        })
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
        self.run_dir
            .join("sock")
            .join(format!("{}.sock", member.name))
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
            ("AUTUMN_LOG__LEVEL", LOG_LEVEL.to_owned()),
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
            (
                "AUTUMN_CLUSTER__PUSH_INTERVAL_MS",
                PUSH_INTERVAL_MS.to_string(),
            ),
            (
                "AUTUMN_CLUSTER__SUSPICION_TIMEOUT_MS",
                SUSPICION_TIMEOUT_MS.to_string(),
            ),
        ];
        if listed {
            vars.push(("AUTUMN_IROH__ALLOWED_PEERS", allowed.join(",")));
        }
        let serve_app = matches!(member.kind, MemberKind::Station(_) | MemberKind::Standby);
        vars.push(("AUTUMN_IROH__SERVE_APP", serve_app.to_string()));
        match &member.kind {
            MemberKind::Station(slug) => {
                vars.push(("WATERSHED_ROLE", "station".to_owned()));
                vars.push(("WATERSHED_SLUG", slug.as_str().to_owned()));
                if let Some(down) = self
                    .downstream
                    .iter()
                    .find(|(from, _)| from == slug.as_str())
                    .and_then(|(_, to)| self.member(to))
                {
                    vars.push(("WATERSHED_DOWNSTREAM", self.iroh_url(down)));
                }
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
