//! Boot wiring of the station's two fleets (entries 27, 57 to 60).
//!
//! Autumn builds the default `SQLite` fleet from `[database.fleet]`, joins
//! it to the slot ownership and connects it to `[replication]`. The startup
//! hook here adds the hydro fleet: it joins the same ownership, installs
//! replication from the same source, and goes in the app state by name.
//! A second fleet on the default fleet's root stops the boot with
//! `FleetRootShared`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use autumn_web::AppState;
use autumn_web::db::fleet::{DatabaseFleet, FleetError, SqliteEngine};
use autumn_web::fleet::{self, InstallReplicationError, ReplicationInstall};
use autumn_web::time::SystemClock;
use thiserror::Error;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::core::{Role, StationCore};
use crate::hydro::{HydroEngine, hydro_config, hydro_name};
use crate::store::{ReadingStore, StoreError, unix_ns};

/// How often the station tries again to open its databases.
pub const PREPARE_RETRY: Duration = Duration::from_millis(250);

/// A boot error of the fleets.
#[derive(Debug, Error)]
pub enum BootError {
    /// `[database.fleet]` is set, but Autumn built no `SQLite` fleet.
    #[error("[database.fleet] is set, but the app has no SQLite fleet")]
    NoDefaultFleet,
    /// The hydro fleet could not be built or join the ownership.
    #[error("hydro fleet: {0}")]
    Fleet(#[from] FleetError),
    /// The hydro fleet could not be connected to `[replication]`.
    #[error("hydro fleet replication: {0} ({0:?})")]
    Install(#[from] InstallReplicationError),
    /// The store could not be made.
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// The reading store of a station, once it opened its databases.
#[derive(Debug, Default)]
pub struct Storage {
    store: OnceLock<Arc<ReadingStore>>,
    wanted: AtomicBool,
    last_error: Mutex<Option<String>>,
}

impl Storage {
    /// The store, once its databases are open.
    #[must_use]
    pub fn store(&self) -> Option<Arc<ReadingStore>> {
        self.store.get().cloned()
    }

    /// Whether this station keeps its readings in fleets.
    #[must_use]
    pub fn wanted(&self) -> bool {
        self.wanted.load(Ordering::Acquire)
    }

    /// The last error of an open, while the store is not ready.
    #[must_use]
    pub fn last_error(&self) -> Option<String> {
        self.last_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn note(&self, error: Option<String>) {
        *self
            .last_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = error;
    }
}

/// The hydro fleet's loops, stopped at shutdown.
#[derive(Debug)]
struct Running {
    hydro: DatabaseFleet<HydroEngine>,
    stop: CancellationToken,
    maintenance: JoinHandle<()>,
    ownership: Option<JoinHandle<()>>,
}

/// Where the startup hook leaves the hydro loops for the shutdown hook.
#[derive(Debug, Clone, Default)]
pub struct HydroLoops(Arc<Mutex<Option<Running>>>);

impl HydroLoops {
    /// Stop the loops: close every hydro database (the last log ships),
    /// then release this fleet's vote on the shared slot ownership.
    pub async fn stop(&self) {
        let running = self.0.lock().unwrap_or_else(PoisonError::into_inner).take();
        let Some(running) = running else {
            return;
        };
        running.stop.cancel();
        let _closed = running.maintenance.await;
        if let Some(ownership) = running.ownership {
            let _stopped = ownership.await;
            running.hydro.release_ownership().await;
        }
        tracing::info!("station: the hydro fleet stopped");
    }
}

/// The hydro root: `hydro_root`, else `hydro` beside the default root.
#[must_use]
pub fn hydro_root_for(default_root: &Path, hydro_root: Option<&Path>) -> PathBuf {
    hydro_root.map_or_else(
        || default_root.parent().unwrap_or(default_root).join("hydro"),
        Path::to_path_buf,
    )
}

/// Start the fleets of a station. A no-op without `[database.fleet]` or
/// for a process that is not a station.
///
/// # Errors
///
/// A [`BootError`] stops the boot: the station must not serve readings it
/// cannot keep.
pub async fn start(
    state: &AppState,
    role: &Role,
    hydro_root: Option<&Path>,
    loops: &HydroLoops,
) -> Result<(), BootError> {
    let Some(slug) = role.slug().cloned() else {
        return Ok(());
    };
    let Some(config) = state.config().database.fleet else {
        return Ok(());
    };
    let readings = fleet::fleet_of::<SqliteEngine>(state).ok_or(BootError::NoDefaultFleet)?;
    let root = hydro_root_for(readings.root(), hydro_root);
    let hydro_section = hydro_config(&config, &root);
    let name = hydro_name().map_err(FleetError::from)?;
    let hydro = DatabaseFleet::with_engine(&hydro_section, HydroEngine::default())?.named(name)?;
    let stop = CancellationToken::new();
    let ownership = match &config.ownership {
        Some(ownership) => {
            let joined = fleet::join_ownership(state, &hydro, ownership).await?;
            tracing::info!(
                built = joined.built,
                "station: hydro joined the slot ownership"
            );
            Some(hydro.spawn_ownership(stop.clone()))
        }
        None => None,
    };
    let installed = fleet::install_replication(state, &hydro, &hydro_section)?;
    if installed == ReplicationInstall::NoReplication {
        tracing::warn!("station: [replication] is off; the hydro fleet does not ship");
    }
    fleet::insert_fleet(state, hydro.clone())?;
    let maintenance = hydro.spawn_maintenance(stop.clone());
    *loops.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(Running {
        hydro: hydro.clone(),
        stop,
        maintenance,
        ownership,
    });
    let boot = format!(
        "{:x}",
        unix_ns(state.clock().now()).map_or(0, i64::unsigned_abs)
    );
    let store = Arc::new(ReadingStore::new(
        slug,
        readings,
        hydro,
        Arc::new(SystemClock),
        &boot,
    )?);
    if let Some(storage) = state.extension::<Storage>() {
        storage.wanted.store(true, Ordering::Release);
        tokio::spawn(prepare(
            Arc::clone(&storage),
            store,
            state.extension::<StationCore>(),
        ));
    }
    Ok(())
}

/// Open both databases, then publish the store. A standby waits here for
/// the slots and restores the databases from the replica.
async fn prepare(storage: Arc<Storage>, store: Arc<ReadingStore>, core: Option<Arc<StationCore>>) {
    let mut tick = tokio::time::interval(PREPARE_RETRY);
    let mut tries: u64 = 0;
    loop {
        tick.tick().await;
        tries += 1;
        match prepared(&store).await {
            Ok((count, at_ms)) => {
                if let Some(core) = core {
                    core.resume(count, at_ms);
                }
                storage.note(None);
                let _set = storage.store.set(Arc::clone(&store));
                tracing::info!(
                    readings = count,
                    tries,
                    "station: the reading store is ready"
                );
                return;
            }
            Err(error) => {
                if tries % 20 == 1 {
                    tracing::warn!(%error, tries, "station: the reading store is not ready");
                }
                storage.note(Some(error.to_string()));
            }
        }
    }
}

async fn prepared(store: &ReadingStore) -> Result<(u64, u64), StoreError> {
    store.prepare().await?;
    let rows = store.readings().await?;
    let count = u64::try_from(rows.len()).unwrap_or(u64::MAX);
    Ok((count, rows.last().map_or(0, |r| r.at_ms)))
}
