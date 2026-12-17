//! The hydro fleet: the time series of each station, in log mode.
//!
//! Autumn 0.12.0 ships no second fleet engine, so Watershed has its own.
//! One database is a directory with two files: `identity` (key and epoch)
//! and `journal` (one [`Sample`] per line, only ever appended). The log
//! position is the number of journal lines. Core ships a base copy, then
//! the new lines as log records ([`ShipMode::Log`]).

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use autumn_web::config::DatabaseFleetConfig;
use autumn_web::db::fleet::{
    FleetEngine, FleetError, LogBase, LogPosition, LogRead, LogRecord, ShipMode,
};
use autumn_web::db::fleet_lake::{LakeError, LakeFormat, LakeMember, LakeSink};
use autumn_web::fleet_layout::{FleetDbKey, FleetLayoutError, FleetName};
use autumn_web::lock::FencingToken;

use crate::reading::{ReadingError, Sample};

/// The name of the hydro fleet.
pub const HYDRO: &str = "hydro";

/// The replica key template of the hydro fleet (entry 56).
pub const HYDRO_REPLICA_KEY: &str = "{base}/stations/{tenant}";

/// How often core ships the journal by default.
pub const LOG_EVERY: Duration = Duration::from_secs(1);

/// How often core ships a new base by default.
pub const BASE_EVERY: Duration = Duration::from_mins(1);

/// The name `hydro` as a fleet name.
///
/// # Errors
///
/// A [`FleetLayoutError`] if Autumn refuses the name. A test pins that
/// 0.12.0 accepts it; the boot stops with an error, not a panic, if a
/// later rule refuses it.
pub fn hydro_name() -> Result<FleetName, FleetLayoutError> {
    FleetName::parse(HYDRO)
}

/// The hydro fleet config: the default fleet's section with its own root
/// and the [`HYDRO_REPLICA_KEY`] template.
#[must_use]
pub fn hydro_config(default: &DatabaseFleetConfig, root: &Path) -> DatabaseFleetConfig {
    let mut config = default.clone();
    config.root = root.display().to_string();
    config.path = None;
    config.replica_key = Some(HYDRO_REPLICA_KEY.to_owned());
    config
}

/// A hydro journal error.
#[derive(Debug, thiserror::Error)]
pub enum HydroError {
    /// The journal could not be read or written.
    #[error("hydro journal: {0}")]
    Io(#[from] std::io::Error),
    /// A journal line is not valid.
    #[error("hydro journal: {0}")]
    Line(#[from] ReadingError),
}

/// The log-mode engine of the hydro fleet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HydroEngine {
    every: Duration,
    base_every: Duration,
}

impl Default for HydroEngine {
    fn default() -> Self {
        Self::new(LOG_EVERY, BASE_EVERY)
    }
}

impl HydroEngine {
    /// An engine that ships its log every `every` and a base every
    /// `base_every`.
    #[must_use]
    pub const fn new(every: Duration, base_every: Duration) -> Self {
        Self { every, base_every }
    }
}

/// One open hydro database: its directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HydroHandle(PathBuf);

impl HydroHandle {
    /// The directory of the database.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.0
    }
}

fn io(op: &'static str) -> impl FnOnce(std::io::Error) -> FleetError {
    move |e| FleetError::Io {
        op,
        detail: e.to_string(),
    }
}

fn identity(path: &Path) -> Result<(String, u64), FleetError> {
    let text = std::fs::read_to_string(path.join("identity")).map_err(io("read identity"))?;
    let mut lines = text.lines();
    let name = lines.next().unwrap_or_default().to_owned();
    Ok((name, lines.next().unwrap_or("0").parse().unwrap_or(0)))
}

fn journal(path: &Path) -> Result<Vec<String>, FleetError> {
    Ok(std::fs::read_to_string(path.join("journal"))
        .map_err(io("read journal"))?
        .lines()
        .map(str::to_owned)
        .collect())
}

fn position(lines: usize) -> LogPosition {
    LogPosition::new(u64::try_from(lines).unwrap_or(u64::MAX))
}

fn body(lines: &[String]) -> String {
    let mut body = lines.join("\n");
    if !lines.is_empty() {
        body.push('\n');
    }
    body
}

impl FleetEngine for HydroEngine {
    type Handle = HydroHandle;

    async fn open(
        &self,
        key: &FleetDbKey,
        path: &Path,
        epoch: Option<FencingToken>,
    ) -> Result<HydroHandle, FleetError> {
        let name = key.name();
        let epoch = epoch.map_or(0, FencingToken::get);
        if path.is_dir() {
            let (found, stamp) = identity(path)?;
            if found != name {
                return Err(FleetError::Misplaced { name, found });
            }
            if epoch > 0 && stamp > epoch {
                return Err(FleetError::NewerEpoch {
                    name,
                    epoch,
                    found: stamp,
                });
            }
            if epoch > stamp {
                std::fs::write(path.join("identity"), format!("{name}\n{epoch}\n"))
                    .map_err(io("stamp"))?;
            }
        } else {
            // Build the directory aside, then rename: the create is atomic.
            let parent = path.parent().ok_or_else(|| FleetError::Io {
                op: "create",
                detail: "the path has no parent".to_owned(),
            })?;
            std::fs::create_dir_all(parent).map_err(io("create"))?;
            let staging = tempdir_in(parent)?;
            std::fs::write(staging.join("identity"), format!("{name}\n{epoch}\n"))
                .map_err(io("create"))?;
            std::fs::write(staging.join("journal"), "").map_err(io("create"))?;
            if let Err(e) = std::fs::rename(&staging, path) {
                let _ = std::fs::remove_dir_all(&staging);
                if !path.is_dir() {
                    return Err(io("create")(e));
                }
            }
        }
        Ok(HydroHandle(path.to_path_buf()))
    }

    fn close(&self, _: &HydroHandle) {}

    fn in_use(&self, _: &HydroHandle) -> bool {
        false
    }

    async fn snapshot(
        &self,
        handle: &HydroHandle,
        path: &Path,
        dir: &Path,
    ) -> Result<Vec<PathBuf>, FleetError> {
        Ok(self.log_base(handle, path, dir).await?.files)
    }

    fn remove(&self, _: &FleetDbKey, path: &Path) -> Result<bool, FleetError> {
        match std::fs::remove_dir_all(path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(io("remove")(e)),
        }
    }

    fn resident_bytes(&self, handle: &HydroHandle) -> u64 {
        std::fs::metadata(handle.0.join("journal")).map_or(1, |m| m.len().max(1))
    }

    fn ship_mode(&self) -> ShipMode {
        ShipMode::Log {
            every: self.every,
            base_every: self.base_every,
        }
    }

    fn exists(&self, path: &Path) -> bool {
        path.is_dir()
    }

    fn epoch_stamp(&self, _: &FleetDbKey, path: &Path) -> Result<Option<u64>, FleetError> {
        identity(path).map(|(_, epoch)| Some(epoch))
    }

    async fn log_base(
        &self,
        _: &HydroHandle,
        path: &Path,
        dir: &Path,
    ) -> Result<LogBase, FleetError> {
        let copy = dir.join(path.file_name().ok_or_else(|| FleetError::Io {
            op: "snapshot",
            detail: "the path has no file name".to_owned(),
        })?);
        std::fs::create_dir_all(&copy).map_err(io("snapshot"))?;
        // One read of the journal: the copy and the position agree.
        let lines = journal(path)?;
        std::fs::copy(path.join("identity"), copy.join("identity")).map_err(io("snapshot"))?;
        std::fs::write(copy.join("journal"), body(&lines)).map_err(io("snapshot"))?;
        Ok(LogBase::new(
            vec![copy.join("identity"), copy.join("journal")],
            position(lines.len()),
        ))
    }

    async fn read_log(
        &self,
        _: &HydroHandle,
        path: &Path,
        from: LogPosition,
        out: &Path,
    ) -> Result<LogRead, FleetError> {
        let lines = journal(path)?;
        let start = usize::try_from(from.get()).unwrap_or(usize::MAX);
        let Some(new) = lines.get(start..) else {
            return Ok(LogRead::Gap);
        };
        if new.is_empty() {
            return Ok(LogRead::Empty);
        }
        std::fs::write(out, body(new)).map_err(io("read log"))?;
        Ok(LogRead::Written {
            through: position(lines.len()),
        })
    }

    fn replay_log(
        &self,
        key: &FleetDbKey,
        path: &Path,
        records: &[LogRecord],
    ) -> Result<(), FleetError> {
        let mut out = std::fs::OpenOptions::new()
            .append(true)
            .open(path.join("journal"))
            .map_err(io("replay"))?;
        let mut have = journal(path)?.len();
        for record in records {
            if position(have) != record.from {
                return Err(FleetError::Restore {
                    name: key.name(),
                    detail: format!("a record at {} on {have} line(s)", record.from),
                });
            }
            let text = std::fs::read_to_string(&record.file).map_err(io("replay"))?;
            out.write_all(text.as_bytes()).map_err(io("replay"))?;
            have += text.lines().count();
        }
        Ok(())
    }
}

fn tempdir_in(parent: &Path) -> Result<PathBuf, FleetError> {
    let unique = format!(
        ".hydro-new-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    )
    .replace(
        |c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '.',
        "",
    );
    let staging = parent.join(unique);
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(io("create"))?;
    Ok(staging)
}

/// Append one sample to an open hydro database.
///
/// # Errors
///
/// [`HydroError::Io`] when the journal cannot be written.
pub fn append(handle: &HydroHandle, sample: &Sample) -> Result<(), HydroError> {
    let mut out = std::fs::OpenOptions::new()
        .append(true)
        .open(handle.0.join("journal"))?;
    writeln!(out, "{}", sample.to_line())?;
    out.sync_data()?;
    Ok(())
}

fn parse_all(text: &str) -> Result<Vec<Sample>, HydroError> {
    text.lines()
        .filter(|l| !l.is_empty())
        .map(|l| Sample::parse_line(l).map_err(HydroError::from))
        .collect()
}

/// Every sample in an open hydro database, oldest first.
///
/// # Errors
///
/// A [`HydroError`] when the journal cannot be read or a line is bad.
pub fn samples(handle: &HydroHandle) -> Result<Vec<Sample>, HydroError> {
    parse_all(&std::fs::read_to_string(handle.0.join("journal"))?)
}

/// What [`HydroLake`] gives: the samples of each station, and the format
/// core gave each member.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct HydroLakeData {
    /// The format of each member, in load order.
    pub formats: Vec<LakeFormat>,
    /// The samples of each station, by tenant id.
    pub rows: BTreeMap<String, Vec<Sample>>,
}

/// A lake sink that reads hydro databases (entry 30).
#[derive(Debug, Default)]
pub struct HydroLake {
    data: HydroLakeData,
}

fn tenant_of(key: &FleetDbKey) -> String {
    key.tenant().map_or_else(|| key.name(), ToString::to_string)
}

impl LakeSink for HydroLake {
    type Lake = HydroLakeData;

    fn check_identity(&self, member: LakeMember<'_>) -> Result<(), LakeError> {
        let (found, _) = identity(member.file).map_err(|e| LakeError::Ingest {
            tenant: tenant_of(member.key),
            detail: e.to_string(),
        })?;
        if found == member.key.name() {
            Ok(())
        } else {
            Err(LakeError::Misplaced {
                tenant: tenant_of(member.key),
                detail: format!("the identity names {found}"),
            })
        }
    }

    fn add(&mut self, member: LakeMember<'_>) -> Result<(), LakeError> {
        let tenant = tenant_of(member.key);
        let failed = |detail: String| LakeError::Ingest {
            tenant: tenant.clone(),
            detail,
        };
        let mut text = std::fs::read_to_string(member.file.join("journal"))
            .map_err(|e| failed(e.to_string()))?;
        // The sink replays the log records on the base.
        for record in member.log {
            text.push_str(
                &std::fs::read_to_string(&record.file).map_err(|e| failed(e.to_string()))?,
            );
        }
        let rows = parse_all(&text).map_err(|e| failed(e.to_string()))?;
        self.data.formats.push(member.format);
        self.data.rows.insert(tenant, rows);
        Ok(())
    }

    fn finish(self) -> Result<HydroLakeData, LakeError> {
        Ok(self.data)
    }
}
