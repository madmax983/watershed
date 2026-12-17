//! The hydro fleet: a log-mode plugin engine (entries 29, 30, 56).
//!
//! Every test uses real fleets on temporary volumes and a file replica.

#![allow(clippy::expect_used, reason = "tests")]

mod common;

use std::sync::Arc;

use autumn_web::db::fleet::{DatabaseFleet, FleetEngine, LogPosition, LogRead};
use autumn_web::db::fleet_lake::{LakeError, LakeFormat, LakeMember, LakeSink};
use autumn_web::db::fleet_tombstones::FleetTombstones;
use autumn_web::fleet_layout::{FleetMode, ReplicaKeyTemplate};
use watershed_station::hydro::{
    self, HYDRO_REPLICA_KEY, HydroEngine, HydroHandle, HydroLake, hydro_config, hydro_name,
};
use watershed_station::reading::{ReadingId, Sample};

fn sample(n: u32) -> Sample {
    Sample {
        id: ReadingId::new(format!("b1-{n}")).expect("valid id"),
        stage_cm: 40 + n,
        discharge_lps: 100 * n,
        at_ms: 1_700_000_000_000 + u64::from(n),
    }
}

fn fleet(dir: &std::path::Path, vol: &str, restore_missing: bool) -> DatabaseFleet<HydroEngine> {
    let config = common::config(&dir.join(vol), restore_missing);
    let fleet = DatabaseFleet::with_engine(&config, HydroEngine::default())
        .expect("the fleet builds")
        .named(hydro_name().expect("hydro is a fleet name"))
        .expect("a fresh fleet takes a name");
    let replication = common::replication(dir, restore_missing, common::system_clock())
        .with_replica_key(
            ReplicaKeyTemplate::parse(HYDRO_REPLICA_KEY, FleetMode::Tenant).expect("template"),
        )
        .expect("the template fits the base");
    common::replicated(fleet, replication).0
}

#[test]
fn a_sample_line_round_trips() {
    let s = sample(3);
    assert_eq!(Sample::parse_line(&s.to_line()), Ok(s));
}

#[test]
fn a_bad_line_is_refused() {
    assert!(Sample::parse_line("").is_err());
    assert!(
        Sample::parse_line("b1-1\t40\t100").is_err(),
        "a field is missing"
    );
    assert!(Sample::parse_line("b1-1\tforty\t100\t1").is_err());
    assert!(Sample::parse_line("B 1\t40\t100\t1").is_err(), "a bad id");
}

#[test]
fn a_reading_id_has_a_strict_form() {
    assert!(ReadingId::new("b1-0").is_ok());
    assert!(ReadingId::new("").is_err());
    assert!(ReadingId::new("a\tb").is_err());
    assert!(ReadingId::new("x".repeat(65)).is_err());
}

/// Entry 29: write, ship, new volume, `restore_latest`, rows equal.
#[tokio::test]
async fn log_mode_restores_every_shipped_row_on_a_new_volume() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let a = fleet(tmp.path(), "vol-a", false);
    let key = a.key_for("alder").expect("key");
    let db = a.open(&key).await.expect("open");
    hydro::append(db.handle(), &sample(1)).expect("append");
    let base = a.ship_now(&key).await.expect("ship the base");
    assert!(base.generation.is_some(), "the first ship is a base");
    hydro::append(db.handle(), &sample(2)).expect("append");
    let record = a.ship_now(&key).await.expect("ship a record");
    assert_eq!(
        (record.generation, record.shipped),
        (None, 1),
        "a log record"
    );
    let written = hydro::samples(db.handle()).expect("read");
    drop(db);
    a.close_all().await;

    let b = fleet(tmp.path(), "vol-b", false);
    b.restore_latest(&key)
        .await
        .expect("restore the base and the log");
    let restored = b.open(&key).await.expect("open the restore");
    assert_eq!(hydro::samples(restored.handle()).expect("read"), written);
    assert_eq!(written, [sample(1), sample(2)]);
    drop(restored);
    b.close_all().await;
}

/// Boundary: a standby with `restore_missing` restores on the first open.
#[tokio::test]
async fn restore_missing_restores_on_open() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let a = fleet(tmp.path(), "vol-a", false);
    let key = a.key_for("alder").expect("key");
    let db = a.open(&key).await.expect("open");
    for n in 1..=3 {
        hydro::append(db.handle(), &sample(n)).expect("append");
        a.ship_now(&key).await.expect("ship");
    }
    drop(db);
    a.close_all().await;
    let b = fleet(tmp.path(), "vol-b", true);
    let db = b.open(&key).await.expect("open restores");
    assert_eq!(
        hydro::samples(db.handle()).expect("read"),
        [sample(1), sample(2), sample(3)]
    );
    drop(db);
    b.close_all().await;
}

/// Boundary: nothing shipped gives `NotFound`, not an empty database.
#[tokio::test]
async fn restore_of_a_key_never_shipped_is_refused() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let b = fleet(tmp.path(), "vol-b", false);
    let key = b.key_for("ghost").expect("key");
    assert!(b.restore_latest(&key).await.is_err());
}

#[tokio::test]
async fn the_engine_reports_a_gap_and_an_empty_log() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let engine = HydroEngine::default();
    let a = fleet(tmp.path(), "vol-a", false);
    let key = a.key_for("alder").expect("key");
    let path = tmp.path().join("db");
    let handle: HydroHandle = engine.open(&key, &path, None).await.expect("open");
    hydro::append(&handle, &sample(1)).expect("append");
    let out = tmp.path().join("out");
    let gap = engine
        .read_log(&handle, &path, LogPosition::new(5), &out)
        .await
        .expect("read");
    assert!(matches!(gap, LogRead::Gap));
    let empty = engine
        .read_log(&handle, &path, LogPosition::new(1), &out)
        .await
        .expect("read");
    assert!(matches!(empty, LogRead::Empty));
    let other = a.key_for("birch").expect("key");
    assert!(
        engine.open(&other, &path, None).await.is_err(),
        "a database of another key is refused"
    );
}

/// Entry 56: the template puts each station under `stations/`.
#[test]
fn the_replica_key_template_names_the_station() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let replication = common::replication(tmp.path(), false, common::system_clock())
        .with_replica_key(
            ReplicaKeyTemplate::parse(HYDRO_REPLICA_KEY, FleetMode::Tenant).expect("template"),
        )
        .expect("fits");
    let config = common::config(&tmp.path().join("vol"), false);
    let fleet = DatabaseFleet::with_engine(&config, HydroEngine::default()).expect("fleet");
    let key = fleet.key_for("alder").expect("key");
    let root = replication.replica_root_of(&key);
    assert!(root.ends_with("/stations/alder"), "{root}");
    assert!(root.starts_with(common::ROOT), "{root}");
    assert!(
        ReplicaKeyTemplate::parse("stations/{base}/{tenant}", FleetMode::Tenant).is_err(),
        "{{base}} only as the first segment"
    );
    assert!(
        ReplicaKeyTemplate::parse("{base}/{tenant}", FleetMode::Tenant).is_err(),
        "a literal segment before the placeholder"
    );
}

#[test]
fn the_hydro_config_moves_the_root_and_sets_the_template() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = common::config(&tmp.path().join("fleet"), true);
    let hydro_root = tmp.path().join("hydro");
    let config = hydro_config(&base, &hydro_root);
    assert_eq!(config.root, hydro_root.display().to_string());
    assert_eq!(config.replica_key.as_deref(), Some(HYDRO_REPLICA_KEY));
    assert!(config.restore_missing, "the standby setting carries over");
    assert_eq!(
        hydro_name().expect("hydro is a fleet name").as_str(),
        "hydro"
    );
}

/// A sink that does not know the hydro files.
struct Blind;

impl LakeSink for Blind {
    type Lake = ();

    fn add(&mut self, _: LakeMember<'_>) -> Result<(), LakeError> {
        Ok(())
    }

    fn finish(self) -> Result<(), LakeError> {
        Ok(())
    }
}

/// Entry 30: a log member comes as `LakeFormat::Generations`; the hydro
/// sink checks its identity; the default `check_identity` refuses it.
#[tokio::test]
async fn the_lake_gives_generations_members_and_the_default_check_refuses() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let config = common::config(&tmp.path().join("vol-a"), false);
    let fleet = DatabaseFleet::with_engine(&config, HydroEngine::default())
        .expect("fleet")
        .named(hydro_name().expect("hydro is a fleet name"))
        .expect("name");
    let replication = common::replication(tmp.path(), false, common::system_clock())
        .with_replica_key(
            ReplicaKeyTemplate::parse(HYDRO_REPLICA_KEY, FleetMode::Tenant).expect("template"),
        )
        .expect("fits")
        .with_tombstones(Arc::new(
            FleetTombstones::new(common::control_pool(tmp.path()), common::system_clock())
                .for_fleet(Some(hydro_name().expect("hydro is a fleet name"))),
        ));
    let (fleet, replication) = common::replicated(fleet, replication);
    for station in ["alder", "birch"] {
        let key = fleet.key_for(station).expect("key");
        let db = fleet.open(&key).await.expect("open");
        hydro::append(db.handle(), &sample(1)).expect("append");
        fleet.ship_now(&key).await.expect("base");
        hydro::append(db.handle(), &sample(2)).expect("append");
        fleet.ship_now(&key).await.expect("record");
    }
    fleet.close_all().await;

    let load = replication
        .lake()
        .load(HydroLake::default())
        .await
        .expect("the hydro sink loads");
    let lake = load.lake;
    assert_eq!(
        lake.formats,
        [LakeFormat::Generations, LakeFormat::Generations]
    );
    assert_eq!(lake.rows.get("alder").map(Vec::len), Some(2));
    assert_eq!(lake.rows.get("birch").map(Vec::len), Some(2));

    let refused = replication.lake().load(Blind).await;
    assert!(
        matches!(refused, Err(LakeError::Ingest { .. })),
        "the default check_identity refuses: {refused:?}"
    );
}
