//! Helpers for in-process fleet tests: volumes, a shared replica, a clock.

#![allow(dead_code, clippy::expect_used, reason = "test helpers")]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use autumn_web::config::{DatabaseConfig, DatabaseFleetConfig, FleetMaxOpenPolicy};
use autumn_web::db::fleet::{DatabaseFleet, FleetEngine};
use autumn_web::db::fleet_replication::FleetReplication;
use autumn_web::fleet_layout::FleetMode;
use autumn_web::replication::{FileDestination, ReplicaDestination, ReplicationSettings};
use autumn_web::time::{ClockSource, SystemClock};

/// The replication root every volume in a test shares.
pub const ROOT: &str = "alder/dev";

/// A tenant fleet config on `root`.
pub fn config(root: &Path, restore_missing: bool) -> DatabaseFleetConfig {
    DatabaseFleetConfig {
        mode: FleetMode::Tenant,
        root: root.display().to_string(),
        path: None,
        max_open: 4,
        max_resident_bytes: 0,
        min_residency: Duration::ZERO,
        max_open_policy: FleetMaxOpenPolicy::Soft,
        pool_size: 1,
        create_on_demand: Some(true),
        idle_close_secs: 0,
        restore_missing,
        ownership: None,
        replica_retention_after_delete: Duration::ZERO,
        restore_check_sample: 0,
        replication_workers: 1,
        replica_key: None,
        mmap_size: 0,
        cache_size_kib: 0,
    }
}

/// A replication to `dir/replicas` under [`ROOT`] on `clock`.
pub fn replication(
    dir: &Path,
    restore_missing: bool,
    clock: Arc<dyn ClockSource>,
) -> FleetReplication {
    replication_at(dir, ROOT, restore_missing, clock)
}

/// A replication to `dir/replicas` under `root` on `clock`.
pub fn replication_at(
    dir: &Path,
    root: &str,
    restore_missing: bool,
    clock: Arc<dyn ClockSource>,
) -> FleetReplication {
    let destination: Arc<dyn ReplicaDestination> =
        Arc::new(FileDestination::new(dir.join("replicas")).expect("replica dir"));
    FleetReplication::new(
        destination,
        ReplicationSettings {
            database_path: PathBuf::new(),
            root: root.to_owned(),
            sync_interval: Duration::from_secs(1),
            snapshot_interval: Duration::from_hours(1),
            max_wal_bytes: 4 * 1024 * 1024,
            retention: Duration::from_hours(1),
            verify_interval: None,
        },
        Duration::from_secs(30),
        restore_missing,
        clock,
    )
}

/// The system clock as a clock source.
pub fn system_clock() -> Arc<dyn ClockSource> {
    Arc::new(SystemClock)
}

/// Install `replication` on `fleet` and return both.
pub fn replicated<E: FleetEngine>(
    fleet: DatabaseFleet<E>,
    replication: FleetReplication,
) -> (DatabaseFleet<E>, Arc<FleetReplication>) {
    let replication = Arc::new(replication);
    assert!(
        fleet.install_replication(Arc::clone(&replication)).is_ok(),
        "the replication installs"
    );
    (fleet, replication)
}

/// Run one replication pass off the async threads.
pub async fn tick(replication: &Arc<FleetReplication>) {
    let replication = Arc::clone(replication);
    tokio::task::spawn_blocking(move || replication.tick_all())
        .await
        .expect("the tick thread");
}

/// A control database pool at `dir/control.db`.
pub fn control_pool(
    dir: &Path,
) -> autumn_web::reexports::diesel_async::pooled_connection::deadpool::Pool<
    autumn_web::RuntimeConnection,
> {
    autumn_web::db::create_pool(&DatabaseConfig {
        url: Some(format!("sqlite://{}", dir.join("control.db").display())),
        ..Default::default()
    })
    .expect("control pool builds")
    .expect("a url is set")
}
