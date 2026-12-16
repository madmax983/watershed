//! Two fleets in one app: lookup by name, one slot ownership, and the boot
//! installer without `[replication]` (entries 27, 57, 58, 59).

#![allow(clippy::expect_used, reason = "tests")]

mod common;

use autumn_web::AppState;
use autumn_web::config::FleetOwnershipConfig;
use autumn_web::db::fleet::{DatabaseFleet, FleetError, SqliteEngine};
use autumn_web::fleet::{self, ReplicationInstall};
use autumn_web::fleet_layout::FleetName;
use watershed_station::hydro::{HydroEngine, hydro_config, hydro_name};

fn ownership(owner: &str) -> FleetOwnershipConfig {
    FleetOwnershipConfig {
        owner: owner.to_owned(),
        slots: Vec::new(),
        lease_secs: 30,
    }
}

struct Two {
    state: AppState,
    readings: DatabaseFleet,
    hydro: DatabaseFleet<HydroEngine>,
    _tmp: tempfile::TempDir,
}

fn two_fleets() -> Two {
    let tmp = tempfile::tempdir().expect("tempdir");
    let state = AppState::detached().with_pool(common::control_pool(tmp.path()));
    let config = common::config(&tmp.path().join("vol/fleet"), false);
    let readings = DatabaseFleet::builder(config.clone())
        .build()
        .expect("the SQLite fleet builds");
    let hydro = DatabaseFleet::with_engine(
        &hydro_config(&config, &tmp.path().join("vol/hydro")),
        HydroEngine::default(),
    )
    .expect("the hydro fleet builds")
    .named(hydro_name().expect("hydro is a fleet name"))
    .expect("name");
    Two {
        state,
        readings,
        hydro,
        _tmp: tmp,
    }
}

/// Entry 59: each fleet is found by engine and by name.
#[tokio::test]
async fn named_fleets_are_found_by_name() {
    let t = two_fleets();
    fleet::insert_fleet(&t.state, t.readings.clone()).expect("insert the default fleet");
    fleet::insert_fleet(&t.state, t.hydro.clone()).expect("insert the hydro fleet");
    assert_eq!(
        fleet::fleet_names::<HydroEngine>(&t.state),
        [hydro_name().expect("hydro is a fleet name")]
    );
    assert!(
        fleet::fleet_names::<SqliteEngine>(&t.state).is_empty(),
        "the default has no name"
    );
    assert!(
        fleet::fleet_named::<HydroEngine>(&t.state, &hydro_name().expect("hydro is a fleet name"))
            .is_some()
    );
    assert!(fleet::fleet_of::<SqliteEngine>(&t.state).is_some());
    let lease = fleet::resolve_key_named::<HydroEngine>(
        &t.state,
        &hydro_name().expect("hydro is a fleet name"),
        "alder",
    )
    .await
    .expect("a lease on the hydro database of alder");
    assert_eq!(lease.key().name(), "tenant:alder");
    drop(lease);
    t.hydro.close_all().await;
}

/// Boundary: a second fleet of one name, and an unknown name, are refused.
#[tokio::test]
async fn a_duplicate_or_unknown_name_is_refused() {
    let t = two_fleets();
    fleet::insert_fleet(&t.state, t.hydro.clone()).expect("insert");
    assert!(matches!(
        fleet::insert_fleet(&t.state, t.hydro.clone()),
        Err(FleetError::Io { .. })
    ));
    let other = FleetName::parse("tide").expect("name");
    assert!(fleet::fleet_named::<HydroEngine>(&t.state, &other).is_none());
    assert!(matches!(
        fleet::resolve_key_named::<HydroEngine>(&t.state, &other, "alder").await,
        Err(FleetError::NoFleet { .. })
    ));
}

/// Entry 58: both fleets serve under one ownership: one owner, one epoch.
#[tokio::test]
async fn both_fleets_join_one_ownership_and_one_epoch() {
    let t = two_fleets();
    let first = fleet::join_ownership(&t.state, &t.readings, &ownership("alder"))
        .await
        .expect("the first join builds the ownership");
    assert!(first.built);
    let second = fleet::join_ownership(&t.state, &t.hydro, &ownership("alder"))
        .await
        .expect("the second join joins it");
    assert!(!second.built);
    assert!(std::sync::Arc::ptr_eq(&first.ownership, &second.ownership));
    assert_eq!(first.ownership.members(), 2);

    let key = t.readings.key_for("alder").expect("key");
    let a = t.readings.open(&key).await.expect("open readings");
    let b = t
        .hydro
        .open(&t.hydro.key_for("alder").expect("key"))
        .await
        .expect("open hydro");
    assert!(a.epoch().is_some(), "ownership gives an epoch");
    assert_eq!(a.epoch(), b.epoch(), "one epoch for both engines");
    assert_eq!(first.ownership.epoch_for(key.routing_slot()), a.epoch());
    drop((a, b));
    t.readings.close_all().await;
    t.hydro.close_all().await;
}

/// Boundary: a fleet that names another owner cannot join.
#[tokio::test]
async fn a_fleet_with_another_owner_cannot_join() {
    let t = two_fleets();
    fleet::join_ownership(&t.state, &t.readings, &ownership("alder"))
        .await
        .expect("join");
    let refused = fleet::join_ownership(&t.state, &t.hydro, &ownership("standby")).await;
    assert!(matches!(refused, Err(FleetError::Io { .. })), "{refused:?}");
}

/// Boundary: ownership with no store is refused.
#[tokio::test]
async fn ownership_needs_a_store() {
    let t = two_fleets();
    let bare = AppState::detached();
    assert!(
        fleet::join_ownership(&bare, &t.hydro, &ownership("alder"))
            .await
            .is_err()
    );
}

/// Entry 27, boundary: with no `[replication]` the boot installer installs
/// nothing. Real boots are in the confluence's real-process tests.
#[test]
fn install_replication_without_replication_installs_nothing() {
    let t = two_fleets();
    let config = common::config(std::path::Path::new("/unused"), false);
    let outcome = fleet::install_replication(&t.state, &t.hydro, &config).expect("no error");
    assert_eq!(outcome, ReplicationInstall::NoReplication);
    assert!(t.hydro.replication().is_none());
}
